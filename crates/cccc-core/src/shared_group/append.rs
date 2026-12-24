//! The ledger-append side of a shared Group (§7). Every local append to a shared
//! Group's ledger passes through here under the ledger writer lock, so sequence
//! numbers are assigned in exactly the ledger's own order, whichever of the
//! many append call sites writes the event.
//!
//! Events are signed in their wire form, where each person is `user:<handle>`,
//! and stored in their local form, where this instance's person stays `user`, as
//! every other part of CCCC expects. `to_wire` and `to_local` convert exactly.
use super::chain::{ChainHead, SgMeta, event_hash, seal_event};
use super::store::SharedGroupStore;
use super::{Hlc, user_principal};
use crate::HomeLayout;
use crate::instance_identity::InstanceIdentity;
use cccc_contracts::Event;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// A member's agent as other members see it: no command, environment or path.
pub const AGENT_KIND: &str = "x.cccc.shared.agent";

/// Kinds replicated to other members in v1. Everything else stays local.
#[must_use]
pub fn replicated(kind: &str) -> bool {
    matches!(
        kind,
        "chat.message" | "chat.reaction" | "chat.reply_request.cancelled" | AGENT_KIND
    )
}

/// An append in progress: written to the replica state as pending before the
/// ledger write, and finished once the ledger write has succeeded or failed.
pub(crate) struct Sealing {
    store: SharedGroupStore,
    author: String,
    head: ChainHead,
    clock: Hlc,
}

/// Recorded before the ledger write. If the process stops before `finish`, the
/// next append checks whether the event reached the ledger.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSeal {
    pub event_id: String,
    pub head: ChainHead,
}

fn shared_store(ledger: &Path) -> io::Result<Option<(HomeLayout, SharedGroupStore)>> {
    let Some(group_dir) = ledger.parent() else {
        return Ok(None);
    };
    let Some(groups) = group_dir.parent() else {
        return Ok(None);
    };
    if groups.file_name().and_then(|s| s.to_str()) != Some("groups") {
        return Ok(None);
    }
    let (Some(root), Some(id)) = (
        groups.parent(),
        group_dir.file_name().and_then(|s| s.to_str()),
    ) else {
        return Ok(None);
    };
    let home = HomeLayout::from_path(root).map_err(io::Error::other)?;
    Ok(SharedGroupStore::for_local(&home, id)?.map(|store| (home, store)))
}

/// On re-share the owner keeps the same local ledger. Preserve the exact signed
/// Group ID so a later export cannot confuse two runs of the same author.
pub(super) fn localize(event: &mut Event, own: &str, local_id: &str) {
    to_local(event, own);
    if event.group_id != local_id {
        let wire = std::mem::replace(&mut event.group_id, local_id.to_owned());
        event.data.get_mut("sg").expect("sealed event")["wire_group"] = Value::String(wire);
    }
}

pub(super) fn belongs_to(event: &Event, wire_id: &str) -> bool {
    event.data.get("sg").is_some_and(|meta| {
        meta.get("wire_group")
            .and_then(Value::as_str)
            .unwrap_or(&event.group_id)
            == wire_id
    })
}

fn map_principals(event: &mut Event, map: impl Fn(&str) -> Option<String>) {
    if let Some(mapped) = map(&event.by) {
        event.by = mapped;
    }
    if let Some(Value::Array(to)) = event.data.get_mut("to") {
        for token in to.iter_mut() {
            if let Some(mapped) = token.as_str().and_then(&map) {
                *token = Value::String(mapped);
            }
        }
    }
}

/// This instance's person becomes `user:<handle>`.
pub fn to_wire(event: &mut Event, own: &str) {
    let principal = user_principal(own);
    map_principals(event, |token| (token == "user").then(|| principal.clone()));
}

/// `user:<handle>` of this instance becomes `user` again.
pub fn to_local(event: &mut Event, own: &str) {
    let principal = user_principal(own);
    map_principals(event, |token| {
        (token == principal).then(|| "user".to_owned())
    });
}

fn now_ms() -> u64 {
    u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0)
}

/// The id of the ledger's last complete line, read backwards in bounded chunks.
fn last_event_id(file: &mut File) -> io::Result<Option<String>> {
    const CHUNK: u64 = 64 * 1024;
    let len = file.metadata()?.len();
    let mut tail = Vec::new();
    let mut offset = len;
    while offset > 0 {
        let step = CHUNK.min(offset);
        offset -= step;
        file.seek(SeekFrom::Start(offset))?;
        let mut chunk = vec![0; usize::try_from(step).unwrap_or(0)];
        file.read_exact(&mut chunk)?;
        chunk.extend_from_slice(&tail);
        tail = chunk;
        let trimmed = tail.strip_suffix(b"\n").unwrap_or(&tail);
        if let Some(start) = trimmed.iter().rposition(|byte| *byte == b'\n') {
            return Ok(id_of(&trimmed[start + 1..]));
        }
    }
    let trimmed = tail.strip_suffix(b"\n").unwrap_or(&tail);
    Ok(id_of(trimmed))
}

fn id_of(line: &[u8]) -> Option<String> {
    serde_json::from_slice::<Value>(line)
        .ok()?
        .get("id")?
        .as_str()
        .map(str::to_owned)
}

/// Seal a local append to a shared Group. Returns the event to store, in local
/// form, or `None` when the ledger is not shared, the kind stays local, or the
/// event is an already sealed import. Call with the ledger writer lock held.
pub(crate) fn prepare(
    ledger: &Path,
    event: &Event,
    file: &mut File,
    endpoint_local: bool,
) -> io::Result<Option<(Event, Sealing)>> {
    if !replicated(&event.kind) || event.data.contains_key("sg") {
        return Ok(None);
    }
    let Some((home, store)) = shared_store(ledger)? else {
        return Ok(None);
    };
    if ledger.parent().and_then(Path::file_name) != Some(event.group_id.as_ref()) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "shared Group does not match ledger",
        ));
    }
    let identity = InstanceIdentity::load(&home)?;
    let roster = store.roster()?;
    let refuse = |reason: &str| {
        Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            reason.to_owned(),
        ))
    };
    let Some(own) = roster.member_by_key(&identity.public_key_b64) else {
        return refuse("this instance is not a member of the shared Group");
    };
    // A member's own system notices are for its replica only (§9).
    if event.by == "system" && event.kind != AGENT_KIND && own.key != roster.owner_key {
        return Ok(None);
    }
    if store.read_only(&roster, Some(own)) {
        return refuse("this shared Group is read-only on this instance");
    }
    if endpoint_local {
        return Ok(None);
    }
    let author = own.handle.clone();
    // The same check every other replica makes on import (§7, §9): an event they
    // would reject must not take a seq, or this author's chain stalls there.
    let mut wire = event.clone();
    // Direct ledger writers may omit the audience. An ordinary shared chat
    // reaches the people, never all agents. Only a chosen selector wakes them.
    if wire.kind == "chat.message" && wire.by == "user" && !wire.data.contains_key("to") {
        let people: Vec<_> = roster
            .active()
            .map(|member| user_principal(&member.handle))
            .collect();
        wire.data.insert("to".into(), serde_json::json!(people));
        wire.data.insert("group_chat".into(), Value::Bool(true));
    }
    wire.group_id.clone_from(&roster.group_id);
    to_wire(&mut wire, &author);
    if let Err(error) = super::chain::check_authority(&roster, &wire, &author) {
        return refuse(&error.to_string());
    }
    let landed = store
        .state()?
        .pending
        .map(|pending| -> io::Result<_> {
            Ok((
                last_event_id(file)?.as_deref() == Some(pending.event_id.as_str()),
                pending,
            ))
        })
        .transpose()?;
    let (mut local, head) = store.locked(|| {
        if store.roster()?.dissolved {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "sharing ended during append",
            ));
        }
        let mut state = store.state()?;
        if let Some((true, pending)) = &landed {
            state.heads.insert(author.clone(), pending.head.clone());
        }
        if state.conflicts.contains_key(&author) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "conflicting signed events for this author",
            ));
        }
        let head = state.head(&author);
        let clock = state.clock().tick(now_ms());
        let next = seal_event(&identity, &mut wire, &author, &head, clock)?;
        state.pending = Some(PendingSeal {
            event_id: event.id.clone(),
            head: next.clone(),
        });
        state.observe(clock);
        store.save_state(&state)?;
        Ok((wire, next))
    })?;
    let clock = SgMeta::of(&local)
        .and_then(|meta| Hlc::parse(&meta.hlc))
        .unwrap_or_default();
    localize(&mut local, &author, &event.group_id);
    Ok(Some((
        local,
        Sealing {
            store,
            author,
            head,
            clock,
        },
    )))
}

/// Settle a sealed append once the ledger write is known.
pub(crate) fn finish(sealing: Sealing, written: bool) -> io::Result<()> {
    sealing.store.locked(|| {
        let mut state = sealing.store.state()?;
        if written {
            state
                .heads
                .insert(sealing.author.clone(), sealing.head.clone());
            state.observe(sealing.clock);
        }
        state.pending = None;
        sealing.store.save_state(&state)
    })
}

/// The wire form of a stored event and its hash, as other replicas verify it.
#[must_use]
pub fn wire_form(stored: &Event, own: &str) -> (Event, String) {
    let mut wire = stored.clone();
    if let Some(Value::String(id)) = wire
        .data
        .get_mut("sg")
        .and_then(Value::as_object_mut)
        .and_then(|meta| meta.remove("wire_group"))
    {
        wire.group_id = id;
    }
    to_wire(&mut wire, own);
    let hash = event_hash(&wire);
    (wire, hash)
}

/// Compare a pre-append snapshot with its local ledger copy. Only the ledger's
/// own signed seal may differ. Check the historical wire ID even after re-share.
pub fn matches_local_projection(
    home: &HomeLayout,
    mut stored: Event,
    expected: &Event,
) -> io::Result<bool> {
    if expected.data.contains_key("sg") {
        return Ok(false);
    }
    let Some(meta) = SgMeta::of(&stored) else {
        return Ok(stored == *expected);
    };
    let (wire, _) = wire_form(&stored, &meta.author);
    stored.data.remove("sg");
    if stored != *expected || meta.seq == 0 || Hlc::parse(&meta.hlc).is_none() {
        return Ok(false);
    }
    let store = SharedGroupStore::new(home, &wire.group_id)?;
    if !store.is_shared() || store.local_id()? != expected.group_id {
        return Ok(false);
    }
    let roster = store.roster()?;
    let key = InstanceIdentity::load(home)?.public_key_b64;
    // Historical records may belong to a closed share. Verify provenance,
    // without admitting a new event or advancing the author's chain.
    Ok(roster.group_id == wire.group_id
        && roster.verify().is_ok()
        && roster
            .member(&meta.author)
            .is_some_and(|member| member.key == key)
        && super::verify(&key, &meta.sig, &super::chain::material(&wire)))
}

/// A cancellation may only concern an earlier request on the author's own chain.
/// Look it up outside the ledger write lock, as the index may need a snapshot.
pub(super) fn permitted_source(ledger: &Path, event: &Event, author: &str) -> io::Result<bool> {
    if event.kind != "chat.reply_request.cancelled" {
        return Ok(true);
    }
    let Some(id) = event.data.get("source_event_id").and_then(Value::as_str) else {
        return Ok(false);
    };
    let Some(source) = crate::ledger::find_event(ledger, id)? else {
        return Ok(false);
    };
    Ok(belongs_to(&source, &event.group_id)
        && source.kind == "chat.message"
        && source
            .data
            .get("message_mode")
            .is_some_and(|mode| mode == "request_reply")
        && SgMeta::of(&source).is_some_and(|meta| meta.author == author)
        && (source.by == event.by || event.by == user_principal(author) || event.by == "system"))
}

pub(crate) fn preflight(ledger: &Path, event: &Event) -> io::Result<()> {
    if !replicated(&event.kind)
        || event.kind == AGENT_KIND
        || (event.kind != "chat.reply_request.cancelled"
            && !event.data.contains_key("reply_to")
            && matches!(event.by.as_str(), "user" | "system"))
    {
        return Ok(());
    }
    let Some((home, store)) = shared_store(ledger)? else {
        return Ok(());
    };
    let roster = store.roster()?;
    let identity = InstanceIdentity::load(&home)?;
    let Some(own) = roster.member_by_key(&identity.public_key_b64) else {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "not a shared Group member",
        ));
    };
    if let Some(id) = event.data.get("reply_to").and_then(Value::as_str)
        && let Some(source) = crate::ledger::find_event(ledger, id)?
        && !belongs_to(&source, &roster.group_id)
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "this message predates the current share; send a new message instead",
        ));
    }
    if event.kind == "chat.reply_request.cancelled" {
        let mut wire = event.clone();
        wire.group_id.clone_from(&roster.group_id);
        to_wire(&mut wire, &own.handle);
        if !permitted_source(ledger, &wire, &own.handle)? {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "only the requester or its local user may cancel",
            ));
        }
    }
    // A new agent may speak before the next publication round. Its card must
    // precede its first message on the same author's chain.
    if own.key != roster.owner_key && !matches!(event.by.as_str(), "user" | "system") {
        if super::agent_owner(&event.by, &roster) != own.handle {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "agent belongs to another member",
            ));
        }
        if !store.published()?.contains_key(&event.by) {
            super::agents::publish(&home, &roster.group_id)?;
        }
        if !store.published()?.contains_key(&event.by) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "unpublished shared Group agent",
            ));
        }
    }
    Ok(())
}
