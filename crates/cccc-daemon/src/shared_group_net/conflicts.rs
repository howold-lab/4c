//! The owner compares signed histories even when two peers advertise the same
//! sequence. Only signed statements are evidence; a hash mismatch is a hint.
use super::{PeerId, Request, Response, blocking, call, export, key_b64};
use cccc_contracts::Event;
use cccc_core::HomeLayout;
use cccc_core::shared_group::chain::ChainHead;
use cccc_core::shared_group::import::{ConflictProof, conflict_proof, record_conflict};
use cccc_core::shared_group::{Roster, SgMeta, SharedGroupStore};
use std::collections::BTreeMap;
use std::io;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(super) type Heads = BTreeMap<String, ChainHead>;

pub(super) fn compare(
    home: &HomeLayout,
    group: &str,
    peer: &str,
    heads: &Heads,
) -> io::Result<Vec<Event>> {
    let store = SharedGroupStore::new(home, group)?;
    let roster = store.roster()?;
    if roster.dissolved || peer != roster.owner_key {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "only the owner can compare histories",
        ));
    }
    let state = store.state()?;
    for author in state.conflicts.keys() {
        if heads.contains_key(author) && roster.member(author).is_some_and(|m| m.removed.is_none())
        {
            let proof = conflict_proof(&store, author)?;
            return Ok(vec![proof.first, proof.second]);
        }
    }
    for member in roster.active() {
        let Some(theirs) = heads.get(&member.handle) else {
            continue;
        };
        let ours = state.head(&member.handle);
        if ours.seq > 0 && ours.seq == theirs.seq && ours.hash != theirs.hash {
            return export(home, group, &member.handle, ours.seq, 1);
        }
    }
    Ok(Vec::new())
}

// One best-effort check per active peer per interval. An older peer that does
// not understand this request continues to use the ordinary sync protocol.
pub(super) fn request(
    home: &HomeLayout,
    roster: &Roster,
    peer: [u8; 32],
    state: &cccc_core::shared_group::store::ReplicaState,
) -> Option<Request> {
    static CHECKED: OnceLock<Mutex<BTreeMap<PeerId, Instant>>> = OnceLock::new();
    let mut checked = CHECKED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    checked.retain(|_, time| time.elapsed() < Duration::from_secs(30));
    let id = (home.root().to_path_buf(), roster.group_id.clone(), peer);
    if checked.contains_key(&id) {
        return None;
    }
    checked.insert(id, Instant::now());
    let heads = roster
        .active()
        .filter(|m| !state.conflicts.contains_key(&m.handle))
        .map(|m| (m.handle.clone(), state.head(&m.handle)))
        .collect();
    Some(Request::Compare {
        group_id: roster.group_id.clone(),
        heads,
    })
}

pub(super) async fn check(
    home: &HomeLayout,
    group: &str,
    peer: [u8; 32],
    addresses: &[String],
    request: Request,
) {
    let Ok(Response::Events { mut events }) = call(home, peer, addresses, &request).await else {
        return;
    };
    if !(1..=2).contains(&events.len()) {
        return;
    }
    let home = home.clone();
    let group = group.to_owned();
    let _ = blocking(move || {
        let store = SharedGroupStore::new(&home, &group)?;
        if super::active_member(&store, &key_b64(peer)).is_none() {
            return Ok(false);
        }
        let second = events.pop().expect("nonempty response");
        let first = if let Some(first) = events.pop() {
            first
        } else {
            let Some(meta) = SgMeta::of(&second) else {
                return Ok(false);
            };
            let Request::Compare { heads, .. } = request else {
                return Ok(false);
            };
            if !heads
                .get(&meta.author)
                .is_some_and(|head| head.seq == meta.seq && head.seq > 0)
            {
                return Ok(false);
            }
            let Some(event) = export(&home, &group, &meta.author, meta.seq, 1)?.pop() else {
                return Ok(false);
            };
            event
        };
        record_conflict(&store, &ConflictProof { first, second })
    })
    .await;
}
