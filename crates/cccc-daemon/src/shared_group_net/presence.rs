//! What members' agents are doing now, exchanged between members in every round. Never part
//! of the history: whoever does not answer is simply unknown.
use super::*;
use crate::ops::working_state::{Readiness, readiness};
use cccc_core::{GroupDoc, GroupStore, actors};
use std::collections::BTreeSet;
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

/// Members ask every few seconds.
pub(super) const FRESH: Duration = Duration::from_secs(2);
/// After that an agent may do something else by now.
pub(super) const VALID: Duration = Duration::from_secs(30);
/// Members with version 0.4.85 or earlier do not know the question.
const AGAIN: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AgentState {
    Free,
    Working,
    /// Waiting for a person.
    Blocked,
    Stopped,
    /// Also what a later version may add.
    #[serde(other)]
    Unknown,
}

impl From<Readiness> for AgentState {
    fn from(state: Readiness) -> Self {
        match state {
            Readiness::Free { .. } => Self::Free,
            Readiness::Working => Self::Working,
            Readiness::Blocked => Self::Blocked,
            Readiness::Stopped => Self::Stopped,
            Readiness::Unknown => Self::Unknown,
        }
    }
}

/// What a member does about a conflict in the shared folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Stage {
    /// An agent there works on it.
    Taken,
    /// An agent there is free for it, but it is another member's turn.
    Ready,
    /// No agent there can do it.
    Passed,
    /// No agent there is free for it now.
    #[serde(other)]
    Waiting,
}

pub(super) type Stages = BTreeMap<String, Stage>;

/// Later versions may add to it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Presence {
    #[serde(default)]
    pub(super) agents: BTreeMap<String, AgentState>,
    #[serde(default)]
    pub(super) merges: Stages,
}

#[derive(Default)]
struct Known {
    agents: Option<(Instant, BTreeMap<String, AgentState>)>,
    merges: Stages,
    members: BTreeMap<String, (Instant, Presence)>,
    silent: BTreeMap<[u8; 32], Instant>,
}

type Key = (PathBuf, String);

fn known() -> MutexGuard<'static, BTreeMap<Key, Known>> {
    static KNOWN: OnceLock<Mutex<BTreeMap<Key, Known>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Default::default).lock();
    known.unwrap_or_else(|poison| poison.into_inner())
}

fn with<T>(home: &HomeLayout, group_id: &str, work: impl FnOnce(&mut Known) -> T) -> T {
    let key = (home.root().to_path_buf(), group_id.to_owned());
    work(known().entry(key).or_default())
}

pub(super) fn set_merges(home: &HomeLayout, group_id: &str, merges: Stages) {
    with(home, group_id, |known| known.merges = merges);
}

/// What the other members said within this time.
pub(super) fn members(
    home: &HomeLayout,
    group_id: &str,
    within: Duration,
) -> BTreeMap<String, Presence> {
    with(home, group_id, |known| {
        let members = known.members.iter();
        members
            .filter(|(_, (at, _))| at.elapsed() < within)
            .map(|(member, (_, presence))| (member.clone(), presence.clone()))
            .collect()
    })
}

pub(super) fn heard(
    home: &HomeLayout,
    group_id: &str,
    member: &str,
    at: Instant,
    presence: Presence,
) {
    with(home, group_id, |known| {
        known.members.insert(member.to_owned(), (at, presence));
    });
}

fn local(home: &HomeLayout, group: &GroupDoc) -> BTreeMap<String, AgentState> {
    crate::session_owner::read_scope(|| {
        actors::visible(group)
            .map(|actor| (actor.id.clone(), readiness(home, group, actor).into()))
            .collect()
    })
}

/// Every agent of the Group, also on other computers.
pub(crate) fn agents(home: &HomeLayout, group: &GroupDoc) -> BTreeMap<String, AgentState> {
    let mut agents = local(home, group);
    let Ok(Some(store)) = SharedGroupStore::for_local(home, &group.group_id) else {
        return agents;
    };
    let members = members(home, store.wire_id(), VALID);
    for (id, (member, card)) in store.remote_agents().unwrap_or_default().agents {
        let state = members.get(&member).and_then(|p| p.agents.get(&id));
        let state = match state {
            Some(state) => *state,
            None if card.enabled => AgentState::Unknown,
            None => AgentState::Stopped,
        };
        agents.entry(id).or_insert(state);
    }
    agents
}

pub(super) fn serve(home: &HomeLayout, peer: &str, group_id: &str) -> io::Result<Presence> {
    let store = SharedGroupStore::new(home, group_id)?;
    active_member(&store, peer).ok_or_else(|| io::Error::other("not a member"))?;
    let (cached, merges) = with(home, group_id, |known| {
        let cached = known.agents.clone();
        let cached = cached.filter(|(at, _)| at.elapsed() < FRESH);
        (cached.map(|(_, agents)| agents), known.merges.clone())
    });
    let agents = match cached {
        Some(agents) => agents,
        None => {
            let agents = local(
                home,
                &GroupStore::new(home.clone())?.load(&store.local_id()?)?,
            );
            let fresh = Some((Instant::now(), agents.clone()));
            with(home, group_id, |known| known.agents = fresh);
            agents
        }
    };
    Ok(Presence { agents, merges })
}

/// Ask a member that was just reached.
pub(super) async fn ask(home: &HomeLayout, group_id: &str, peer: [u8; 32], addresses: &[String]) {
    let waits = with(home, group_id, |known| {
        known.silent.get(&peer).is_some_and(|t| *t > Instant::now())
    });
    if waits {
        return;
    }
    let request = Request::Presence {
        group_id: group_id.to_owned(),
    };
    match call(home, peer, addresses, &request).await {
        Ok(Response::Presence { presence }) => {
            let (home, group_id) = (home.clone(), group_id.to_owned());
            let noted = blocking(move || {
                let store = SharedGroupStore::new(&home, &group_id)?;
                if let Some(member) = active_member(&store, &key_b64(peer)) {
                    let presence = owned(&store, &member, presence)?;
                    heard(&home, &group_id, &member, Instant::now(), presence);
                }
                Ok(())
            });
            if let Err(error) = noted.await {
                tracing::debug!(%error, "could not note what a member's agents do");
            }
        }
        _ => with(home, group_id, |known| {
            known.silent.insert(peer, Instant::now() + AGAIN);
        }),
    }
}

/// A member speaks for its own agents only.
fn owned(store: &SharedGroupStore, member: &str, mut presence: Presence) -> io::Result<Presence> {
    let cards = store.remote_agents()?.agents;
    let own: BTreeSet<String> = cards
        .into_iter()
        .filter(|(_, (host, _))| host == member)
        .map(|(id, _)| id)
        .collect();
    presence.agents.retain(|id, _| own.contains(id));
    Ok(presence)
}
