//! Importing other members' events into this replica, and serving this replica's
//! events to them (§7, §8). Imports are serialized per Group by their own lock,
//! taken before the ledger writer lock; the replica-state lock is only ever held
//! briefly and never while waiting for the ledger.
use super::append::{belongs_to, localize, wire_form};
use super::chain::{
    EventChainError, SgMeta, authenticate, event_hash, extend, legacy_external_chat, material,
};
use super::store::SharedGroupStore;
use super::{Hlc, VersionVector};
use crate::HomeLayout;
use crate::fs::{read_json, with_exclusive_lock, write_secret_json};
use crate::instance_identity::InstanceIdentity;
use cccc_contracts::Event;
use std::io;
use std::path::PathBuf;

/// The most events a replica keeps waiting for an earlier seq.
pub const MAX_WAITING: usize = 8192;
const MAX_WAITING_PER_AUTHOR: usize = 1024;
const MAX_WAITING_BYTES: u64 = 64 * 1024 * 1024;
const MAX_AUTHOR_BYTES: u64 = 16 * 1024 * 1024;

/// Imported relays are retained to verify the chain, never to re-run work.
#[must_use]
pub fn eligible_for_delivery(event: &Event, joined_ms: u64) -> bool {
    !legacy_external_chat(event) && (joined_ms == 0 || authored_after(event, joined_ms))
}

/// Use the same §11 boundary for immediate delivery, Inbox reads and catch-up.
/// Import order is not authorship order: an agent may exist before backfill ends.
#[must_use]
pub fn authored_after(event: &Event, joined_ms: u64) -> bool {
    event
        .data
        .get("sg")
        .and_then(|sg| sg.get("hlc"))
        .and_then(serde_json::Value::as_str)
        .and_then(Hlc::parse)
        .is_some_and(|clock| clock.ms >= joined_ms)
}

/// Evidence must contain two independently authenticated statements, never a peer's accusation.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct ConflictProof {
    pub first: Event,
    pub second: Event,
}

pub fn conflict_proof(store: &SharedGroupStore, author: &str) -> io::Result<ConflictProof> {
    super::validate_handle(author)?;
    read_json(&store.path(&format!("conflict-{author}.json")))
}

pub fn record_conflict(store: &SharedGroupStore, proof: &ConflictProof) -> io::Result<bool> {
    let roster = store.roster()?;
    let (Ok(first), Ok(second)) = (
        authenticate(&roster, &proof.first),
        authenticate(&roster, &proof.second),
    ) else {
        return Ok(false);
    };
    if first.author != second.author
        || first.seq != second.seq
        || material(&proof.first) == material(&proof.second)
    {
        return Ok(false);
    }
    store.locked(|| {
        let mut state = store.state()?;
        if let std::collections::btree_map::Entry::Vacant(entry) =
            state.conflicts.entry(first.author)
        {
            write_secret_json(
                &store.path(&format!("conflict-{}.json", entry.key())),
                proof,
            )?;
            entry.insert(first.seq);
            store.save_state(&state)?;
        }
        Ok(true)
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum ImportOutcome {
    /// Appended, together with this many waiting events it released.
    Appended {
        released: usize,
    },
    AlreadyHeld,
    /// Kept until the missing earlier events arrive.
    Waiting,
    Rejected(EventChainError),
}

fn ledger(home: &HomeLayout, group_id: &str) -> PathBuf {
    home.groups_dir().join(group_id).join("ledger.jsonl")
}

fn remove_waiting(path: &std::path::Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn waiting_dir(home: &HomeLayout, group_id: &str) -> PathBuf {
    home.root()
        .join("state")
        .join("shared_groups")
        .join(group_id)
        .join("pending")
}

fn waiting_path(home: &HomeLayout, group_id: &str, author: &str, seq: u64) -> PathBuf {
    waiting_dir(home, group_id).join(format!("{author}-{seq:020}.json"))
}

/// Import the events held here that are now due (§10): for each author, the
/// one waiting at its next `seq`, which time may have released while no member
/// was online to send it again. Each goes through the ordinary import, so the
/// roster, chain and clock are checked again; a rejected one is dropped. Calls
/// `appended` as `import_with` does, and returns how many were imported.
pub fn release_due(
    home: &HomeLayout,
    group_id: &str,
    appended: &mut dyn FnMut(&Event),
) -> io::Result<usize> {
    let store = SharedGroupStore::new(home, group_id)?;
    let authors: Vec<String> = store
        .roster()?
        .members
        .iter()
        .map(|member| member.handle.clone())
        .collect();
    let mut imported = 0;
    for author in authors {
        let Some(next) = store.state()?.head(&author).seq.checked_add(1) else {
            continue;
        };
        let path = waiting_path(home, group_id, &author, next);
        let Ok(event) = read_json::<Event>(&path) else {
            continue;
        };
        match import_with(home, group_id, &event, appended)? {
            ImportOutcome::Appended { released } => imported += 1 + released,
            ImportOutcome::Waiting => {}
            ImportOutcome::AlreadyHeld | ImportOutcome::Rejected(_) => {
                remove_waiting(&path)?;
            }
        }
    }
    Ok(imported)
}

/// Whether this replica already holds `author`'s event `seq`, waiting for an
/// earlier one or for the local clock (§10). Fetching it again changes nothing.
#[must_use]
pub fn is_waiting(home: &HomeLayout, group_id: &str, author: &str, seq: u64) -> bool {
    waiting_path(home, group_id, author, seq).is_file()
}

fn own_handle(home: &HomeLayout, store: &SharedGroupStore) -> io::Result<String> {
    let identity = InstanceIdentity::load(home)?;
    store
        .roster()?
        .member_by_key(&identity.public_key_b64)
        .map(|member| member.handle.clone())
        .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "not a member"))
}

/// Import one event in wire form.
pub fn import(home: &HomeLayout, group_id: &str, wire: &Event) -> io::Result<ImportOutcome> {
    import_with(home, group_id, wire, &mut |_| {})
}

/// `import`, calling `appended` with each event in the local form it was stored
/// in, the released waiting ones included.
pub fn import_with(
    home: &HomeLayout,
    group_id: &str,
    wire: &Event,
    appended: &mut dyn FnMut(&Event),
) -> io::Result<ImportOutcome> {
    let store = SharedGroupStore::new(home, group_id)?;
    let lock = home
        .root()
        .join("state")
        .join("shared_groups")
        .join(group_id)
        .join("import.lock");
    with_exclusive_lock(&lock, || {
        let own = own_handle(home, &store)?;
        let first = import_one(home, group_id, &store, &own, wire, appended)?;
        let ImportOutcome::Appended { .. } = first else {
            return Ok(first);
        };
        let (author, seq) = SgMeta::of(wire)
            .map(|meta| (meta.author, meta.seq))
            .unwrap_or_default();
        // The same event may also wait here from an earlier fetch, held for the
        // clock: it is in the ledger now, so the copy only took a waiting slot.
        let held = waiting_path(home, group_id, &author, seq);
        if held.is_file() {
            remove_waiting(&held)?;
        }
        let mut released = 0;
        loop {
            let Some(next) = store.state()?.head(&author).seq.checked_add(1) else {
                break;
            };
            let path = waiting_path(home, group_id, &author, next);
            let Ok(event) = read_json::<Event>(&path) else {
                break;
            };
            let outcome = import_one(home, group_id, &store, &own, &event, appended)?;
            if outcome == ImportOutcome::Waiting {
                break;
            }
            remove_waiting(&path)?;
            if !matches!(outcome, ImportOutcome::Appended { .. }) {
                break;
            }
            released += 1;
        }
        Ok(ImportOutcome::Appended { released })
    })
}

fn import_one(
    home: &HomeLayout,
    group_id: &str,
    store: &SharedGroupStore,
    own: &str,
    wire: &Event,
    appended: &mut dyn FnMut(&Event),
) -> io::Result<ImportOutcome> {
    let roster = store.roster()?;
    let state = store.state()?;
    let meta = match authenticate(&roster, wire) {
        Ok(meta) => meta,
        Err(reason) => return Ok(ImportOutcome::Rejected(reason)),
    };
    let author = meta.author.clone();
    let deny = |what: &str| {
        ImportOutcome::Rejected(EventChainError::Unauthorized {
            author: author.clone(),
            what: what.to_owned(),
        })
    };
    if !super::append::replicated(&wire.kind) {
        return Ok(deny("a local-only event"));
    }
    if let Some(&seq) = state.conflicts.get(&author) {
        return Ok(ImportOutcome::Rejected(EventChainError::Conflict {
            author,
            seq,
        }));
    }
    let previous = state.head(&author);
    // The signature is valid. A relay's damaged copy must never pause an author.
    let held = meta.seq <= previous.seq;
    let path = waiting_path(home, group_id, &author, meta.seq);
    let earlier = if held {
        if previous.seq == meta.seq && previous.hash == event_hash(wire) {
            return Ok(ImportOutcome::AlreadyHeld);
        }
        export(home, group_id, &author, meta.seq, 1)?
            .into_iter()
            .next()
    } else {
        read_json::<Event>(&path).ok()
    };
    if let Some(first) = earlier
        && first != *wire
        && record_conflict(
            store,
            &ConflictProof {
                first,
                second: wire.clone(),
            },
        )?
    {
        return Ok(ImportOutcome::Rejected(EventChainError::Conflict {
            author,
            seq: meta.seq,
        }));
    }
    let head = match extend(&meta, wire, &previous) {
        Ok(head) => head,
        Err(EventChainError::AlreadyHeld { .. }) => return Ok(ImportOutcome::AlreadyHeld),
        Err(EventChainError::Gap { seq, .. }) => return wait(home, group_id, &author, seq, wire),
        Err(reason) => return Ok(ImportOutcome::Rejected(reason)),
    };
    let clock = Hlc::parse(&meta.hlc).expect("verified clock");
    if state
        .author_clocks
        .get(&author)
        .and_then(|last| Hlc::parse(last))
        .is_some_and(|last| clock <= last)
    {
        return Ok(ImportOutcome::Rejected(EventChainError::BadClock));
    }
    let local_id = store.local_id()?;
    if !super::append::permitted_source(&ledger(home, &local_id), wire, &author)? {
        return Ok(deny("another principal's reply request"));
    }
    if author != roster.owner().handle
        && wire.by != "system"
        && !legacy_external_chat(wire)
        && wire.by != super::user_principal(&author)
        && store
            .remote_agents()?
            .agents
            .get(&wire.by)
            .is_none_or(|(owner, _)| owner != &author)
    {
        return Ok(deny("an unpublished agent"));
    }
    let now = u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0);
    if clock.too_far_ahead(now) {
        // Held until the local clock catches up (§10).
        return wait(home, group_id, &author, meta.seq, wire);
    }
    let mut local = wire.clone();
    localize(&mut local, own, &local_id);
    crate::ledger::append_imported(&ledger(home, &local_id), &local)?;
    store.locked(|| {
        let mut state = store.state()?;
        state.heads.insert(author.clone(), head);
        state.author_clocks.insert(author.clone(), meta.hlc);
        state.observe(clock);
        store.save_state(&state)
    })?;
    super::agents::apply(store, &author, wire)?;
    appended(&local);
    Ok(ImportOutcome::Appended { released: 0 })
}

fn wait(
    home: &HomeLayout,
    group_id: &str,
    author: &str,
    seq: u64,
    wire: &Event,
) -> io::Result<ImportOutcome> {
    let dir = waiting_dir(home, group_id);
    std::fs::create_dir_all(&dir)?;
    let path = waiting_path(home, group_id, author, seq);
    if read_json::<Event>(&path).is_ok_and(|held| held == *wire) {
        return Ok(ImportOutcome::Waiting);
    }
    // Serialized by import.lock. Count the actual file encoding, including its newline.
    let bytes = serde_json::to_vec_pretty(wire)
        .map_err(io::Error::other)?
        .len() as u64
        + 1;
    let (mut total, mut own) = (bytes, bytes);
    let (mut count, mut by_author) = (1usize, 1usize);
    let prefix = format!("{author}-");
    for entry in std::fs::read_dir(&dir)? {
        let entry = entry?;
        if entry.path() == path {
            continue;
        }
        let size = match entry.metadata() {
            Ok(info) => info.len(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        total = total.saturating_add(size);
        count += 1;
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            own = own.saturating_add(size);
            by_author += 1;
        }
    }
    if count > MAX_WAITING
        || by_author > MAX_WAITING_PER_AUTHOR
        || total > MAX_WAITING_BYTES
        || own > MAX_AUTHOR_BYTES
    {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "shared Group pending capacity reached",
        ));
    }
    write_secret_json(&path, wire)?;
    Ok(ImportOutcome::Waiting)
}

/// This replica's version vector.
pub fn version_vector(home: &HomeLayout, group_id: &str) -> io::Result<VersionVector> {
    Ok(SharedGroupStore::new(home, group_id)?
        .state()?
        .version_vector())
}

/// Events of `author` from `from_seq` on, in wire form and seq order, at most `limit`.
pub fn export(
    home: &HomeLayout,
    group_id: &str,
    author: &str,
    from_seq: u64,
    limit: usize,
) -> io::Result<Vec<Event>> {
    let store = SharedGroupStore::new(home, group_id)?;
    let own = own_handle(home, &store)?;
    let roster = store.roster()?;
    if roster.dissolved {
        return Ok(Vec::new());
    }
    // An author's committed events are contiguous in ledger order. Clone
    // only the requested window, including when comparing an older head.
    let batch = crate::ledger::inspect(&ledger(home, &store.local_id()?), |events, _| {
        events
            .iter()
            .filter(|event| {
                let Some(meta) = event.data.get("sg") else {
                    return false;
                };
                belongs_to(event, group_id)
                    && meta.get("author").and_then(serde_json::Value::as_str) == Some(author)
                    && meta
                        .get("seq")
                        .and_then(serde_json::Value::as_u64)
                        .is_some_and(|seq| {
                            seq >= from_seq && !super::store::revoked(&roster, author, seq)
                        })
            })
            .take(limit)
            .cloned()
            .collect::<Vec<_>>()
    })?;
    Ok(batch
        .into_iter()
        .enumerate()
        .map_while(|(index, event)| {
            // Never bridge a hole: the receiver verifies one contiguous prefix.
            let wire = wire_form(&event, &own).0;
            let meta = authenticate(&roster, &wire).ok()?;
            (super::append::replicated(&wire.kind)
                && meta.seq == from_seq.checked_add(index as u64)?)
            .then_some(wire)
        })
        .collect())
}
