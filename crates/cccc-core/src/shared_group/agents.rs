//! Members' agents as the other members see them (§6, §11). Each replica
//! publishes a card for each of its own agents as a replicated `AGENT_KIND`
//! event: ID, title, runtime and whether it is enabled. It never publishes a
//! command, environment or path. The other replicas fold the cards into
//! `agents.json`, and the Group document mirrors them, so
//! recipient resolution can address another member's agents.
use super::append::AGENT_KIND;
use super::store::SharedGroupStore;
use super::{MAX_AGENTS, agent_owner};
use crate::fs::{read_json, write_secret_json};
use crate::{GroupStore, HomeLayout};
use cccc_contracts::Event;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io;

/// Filesystems may fold case. Keep the original storage keys for existing
/// checkouts and actor IDs of up to 32 ASCII bytes.
/// Preserve existing safe names, otherwise store the case bits separately.
pub fn draft_key(actor: &str) -> String {
    let capitals = actor.bytes().fold(0u32, |bits, byte| {
        (bits << 1) | u32::from(byte.is_ascii_uppercase())
    });
    if capitals == 0 && !actor.ends_with(['_', '-']) {
        format!("agent-{actor}")
    } else {
        format!("draft-{}.{capitals:x}", actor.to_ascii_lowercase())
    }
}

/// One agent as other members see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCard {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub runtime: String,
    #[serde(default)]
    pub enabled: bool,
    /// The owner's foreman, whom `@foreman` names on every replica (§6).
    #[serde(default)]
    pub foreman: bool,
}

/// Agents of other members, by ID, with the handle of the member hosting each.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAgents {
    #[serde(default)]
    pub agents: BTreeMap<String, (String, AgentCard)>,
}

fn card(group: &crate::GroupDoc, actor: &cccc_contracts::Actor) -> AgentCard {
    AgentCard {
        foreman: crate::actors::effective_role(group, &actor.id)
            == Some(cccc_contracts::ActorRole::Foreman),
        id: actor.id.clone(),
        title: actor.title.clone(),
        runtime: serde_json::to_value(actor.runtime)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default(),
        enabled: actor.enabled,
    }
}

impl SharedGroupStore {
    pub fn remote_agents(&self) -> io::Result<RemoteAgents> {
        match read_json(&self.path("agents.json")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(RemoteAgents::default()),
            other => other,
        }
    }

    /// When each agent's card first appeared, as `(hlc, author)` (§19.1).
    fn order(&self) -> io::Result<BTreeMap<String, (String, String)>> {
        match read_json(&self.path("agent_order.json")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            other => other,
        }
    }

    /// Note a card's first appearance, or forget a removed agent.
    fn note_order(&self, id: &str, card: Option<(&Event, &str)>) -> io::Result<()> {
        let mut order = self.order()?;
        match card {
            Some((event, author)) => {
                if order.contains_key(id) {
                    return Ok(());
                }
                let hlc = super::SgMeta::of(event)
                    .map(|meta| meta.hlc)
                    .unwrap_or_default();
                order.insert(id.to_owned(), (hlc, author.to_owned()));
            }
            None => {
                if order.remove(id).is_none() {
                    return Ok(());
                }
            }
        }
        write_secret_json(&self.path("agent_order.json"), &order)
    }

    /// The agents the Group counts (§19.1): the first `MAX_AGENTS` cards by when
    /// they first appeared, `(hlc, author)`. The same set on every replica.
    /// Returns the counted IDs and those past the limit.
    pub fn agent_limit(&self) -> (BTreeSet<String>, Vec<String>) {
        let roster = self.roster().ok();
        let active = |author: &str| {
            roster.as_ref().is_none_or(|roster| {
                roster
                    .member(author)
                    .is_some_and(|member| member.removed.is_none())
            })
        };
        // A removed member's agents no longer count, so they free their places.
        let mut cards: Vec<(super::Hlc, String, String)> = self
            .order()
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, (_, author))| active(author))
            .map(|(id, (hlc, author))| (super::Hlc::parse(&hlc).unwrap_or_default(), author, id))
            .collect();
        cards.sort();
        let over = cards
            .split_off(cards.len().min(MAX_AGENTS))
            .into_iter()
            .map(|(_, _, id)| id)
            .collect();
        (cards.into_iter().map(|(_, _, id)| id).collect(), over)
    }

    pub(super) fn published(&self) -> io::Result<BTreeMap<String, AgentCard>> {
        match read_json(&self.path("published_agents.json")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            other => other,
        }
    }
}

/// Publish this replica's agents: one event for each card that changed since the
/// last publication, and one for each agent that was removed.
pub fn publish(home: &HomeLayout, group_id: &str) -> io::Result<usize> {
    let store = SharedGroupStore::new(home, group_id)?;
    if !store.is_shared() {
        return Ok(0);
    }
    let roster = store.roster()?;
    let identity = crate::instance_identity::InstanceIdentity::load(home)?;
    let Some(own) = roster.member_by_key(&identity.public_key_b64) else {
        return Ok(0);
    };
    if store.read_only(&roster, Some(own)) {
        return Ok(0);
    }
    let groups = GroupStore::new(home.clone())?;
    let local_id = store.local_id()?;
    let group = groups.load(&local_id)?;
    let ledger = groups.ledger_path(&local_id)?;
    let current: BTreeMap<String, AgentCard> = crate::actors::visible(&group)
        .filter(|actor| agent_owner(&actor.id, &roster) == own.handle)
        .map(|actor| (actor.id.clone(), card(&group, actor)))
        .collect();
    let mut published = store.published()?;
    let mut sent = 0;
    let removed: Vec<String> = published
        .keys()
        .filter(|id| !current.contains_key(*id))
        .cloned()
        .collect();
    let changes = current
        .values()
        .filter(|card| published.get(&card.id) != Some(*card))
        .map(|card| (card.id.clone(), json!({"actor": card})))
        .chain(
            removed
                .iter()
                .map(|id| (id.clone(), json!({"actor": {"id": id}, "removed": true}))),
        )
        .collect::<Vec<_>>();
    for (id, data) in changes {
        let mut event = Event::new(AGENT_KIND, &local_id);
        event.by = "system".into();
        if let Value::Object(map) = data {
            event.data = map;
        }
        crate::ledger::append(&ledger, &event)?;
        let stored = crate::ledger::find_event(&ledger, &event.id)?;
        match current.get(&id) {
            Some(card) => {
                if let Some(stored) = &stored {
                    store.note_order(&id, Some((stored, &own.handle)))?;
                }
                published.insert(id, card.clone())
            }
            None => {
                store.note_order(&id, None)?;
                published.remove(&id)
            }
        };
        write_secret_json(&store.path("published_agents.json"), &published)?;
        sent += 1;
    }
    if sent > 0 {
        store.republish()?;
    }
    Ok(sent)
}

/// Fold an imported card into this replica's view of other members' agents.
pub(crate) fn apply(store: &SharedGroupStore, author: &str, event: &Event) -> io::Result<()> {
    if event.kind != AGENT_KIND {
        return Ok(());
    }
    let Some(id) = event
        .data
        .get("actor")
        .and_then(|actor| actor.get("id"))
        .and_then(Value::as_str)
    else {
        return Ok(());
    };
    let mut remote = store.remote_agents()?;
    if event.data.get("removed").and_then(Value::as_bool) == Some(true) {
        remote.agents.remove(id);
        store.note_order(id, None)?;
    } else if let Ok(mut card) = serde_json::from_value::<AgentCard>(event.data["actor"].clone()) {
        // Only the owner's foreman answers to @foreman (§6).
        let roster = store.roster()?;
        card.foreman &= roster.owner().handle == author;
        remote
            .agents
            .insert(id.to_owned(), (author.to_owned(), card));
        store.note_order(id, Some((event, author)))?;
    }
    write_secret_json(&store.path("agents.json"), &remote)?;
    store.republish()
}

/// How many agents the Group holds across every member, this replica's included.
#[must_use]
pub fn count(group: &crate::GroupDoc) -> usize {
    let remote = group
        .extra
        .get(super::store::SHARED_GROUP_KEY)
        .and_then(|shared| shared.get("agents"))
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    crate::actors::visible(group).count() + remote
}

/// Whether one more agent fits the v1 limit (§19.1).
#[must_use]
pub fn has_room(group: &crate::GroupDoc) -> bool {
    count(group) < MAX_AGENTS
}
