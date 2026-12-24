//! Per-author signed event chains (§7). The envelope stays CCCS v1; replication
//! metadata travels in `data.sg`. Each author's events are numbered without gaps
//! and each names the hash of the author's previous event, so an altered,
//! dropped or reordered event breaks the chain on every replica.
use super::{Hlc, Roster, agent_owner, sha256_hex, user_principal, verify};
use crate::instance_identity::InstanceIdentity;
use cccc_contracts::Event;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SgMeta {
    /// Owner ledger only. The wire envelope already carries this ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_group: Option<String>,
    pub author: String,
    pub seq: u64,
    pub hlc: String,
    /// SHA-256 hex of the author's previous event; empty for seq 1.
    pub prev: String,
    #[serde(default)]
    pub sig: String,
}

impl SgMeta {
    #[must_use]
    pub fn of(event: &Event) -> Option<Self> {
        serde_json::from_value(event.data.get("sg")?.clone()).ok()
    }
}

/// The last accepted event of one author: what the next one must follow.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainHead {
    pub seq: u64,
    pub hash: String,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum EventChainError {
    #[error("the event has no shared-Group metadata")]
    Unsealed,
    #[error("the event belongs to another Group")]
    WrongGroup,
    #[error("{0} is not a member of this Group")]
    UnknownAuthor(String),
    #[error("{author} was removed; seq {seq} is after its last accepted event")]
    Removed { author: String, seq: u64 },
    #[error("seq {seq} of {author} is already held")]
    AlreadyHeld { author: String, seq: u64 },
    #[error("seq {seq} of {author} arrived before seq {expected}")]
    Gap {
        author: String,
        seq: u64,
        expected: u64,
    },
    #[error("seq {seq} of {author} does not follow the author's previous event")]
    BrokenChain { author: String, seq: u64 },
    #[error("the signature of {author} seq {seq} does not verify")]
    BadSignature { author: String, seq: u64 },
    #[error("conflicting signed events at seq {seq} of {author}; author paused")]
    Conflict { author: String, seq: u64 },
    #[error("this shared Group is dissolved")]
    Dissolved,
    #[error("the clock value is malformed or did not advance")]
    BadClock,
    #[error("{author} may not write {what}")]
    Unauthorized { author: String, what: String },
}

/// Signing material: the canonical event (sorted keys, compact) without `data.sg.sig`.
pub(super) fn material(event: &Event) -> Vec<u8> {
    let mut value = serde_json::to_value(event).expect("an event always serializes");
    if let Some(sg) = value.pointer_mut("/data/sg").and_then(Value::as_object_mut) {
        sg.remove("sig");
    }
    serde_json::to_vec(&value).expect("a JSON value always serializes")
}

/// SHA-256 hex of the complete canonical event, signature included.
#[must_use]
pub fn event_hash(event: &Event) -> String {
    sha256_hex(&serde_json::to_vec(event).expect("an event always serializes"))
}

/// Seal a locally authored event: attach `data.sg` and sign it. Returns the new head.
pub fn seal_event(
    identity: &InstanceIdentity,
    event: &mut Event,
    author: &str,
    head: &ChainHead,
    hlc: Hlc,
) -> io::Result<ChainHead> {
    let seq = head
        .seq
        .checked_add(1)
        .ok_or_else(|| io::Error::other("shared sequence exhausted"))?;
    event.data.insert(
        "sg".into(),
        json!({"author": author, "seq": seq, "hlc": hlc.to_string(), "prev": head.hash}),
    );
    let sig = identity.sign(&material(event))?;
    if let Some(Value::Object(sg)) = event.data.get_mut("sg") {
        sg.insert("sig".into(), Value::String(sig));
    }
    Ok(ChainHead {
        seq,
        hash: event_hash(event),
    })
}

/// Check an imported event against the roster and its author's current head (§7).
/// On success returns the event's metadata and the author's new head.
pub fn verify_event(
    roster: &Roster,
    event: &Event,
    head: &ChainHead,
) -> Result<(SgMeta, ChainHead), EventChainError> {
    let meta = authenticate(roster, event)?;
    let next = extend(&meta, event, head)?;
    Ok((meta, next))
}

pub(super) fn extend(
    meta: &SgMeta,
    event: &Event,
    head: &ChainHead,
) -> Result<ChainHead, EventChainError> {
    let (name, seq) = (meta.author.clone(), meta.seq);
    if seq <= head.seq {
        return Err(EventChainError::AlreadyHeld { author: name, seq });
    }
    if seq != head.seq + 1 {
        return Err(EventChainError::Gap {
            author: name,
            seq,
            expected: head.seq + 1,
        });
    }
    if meta.prev != head.hash {
        return Err(EventChainError::BrokenChain { author: name, seq });
    }
    Ok(ChainHead {
        seq,
        hash: event_hash(event),
    })
}

/// Verify everything independent of the predecessor before retaining an event.
pub(super) fn authenticate(roster: &Roster, event: &Event) -> Result<SgMeta, EventChainError> {
    if roster.dissolved {
        return Err(EventChainError::Dissolved);
    }
    let meta = SgMeta::of(event).ok_or(EventChainError::Unsealed)?;
    if event.data["sg"].get("wire_group").is_some() || event.group_id != roster.group_id {
        return Err(EventChainError::WrongGroup);
    }
    let author = roster
        .member(&meta.author)
        .ok_or_else(|| EventChainError::UnknownAuthor(meta.author.clone()))?;
    let (name, seq) = (meta.author.clone(), meta.seq);
    if author
        .removed
        .as_ref()
        .is_some_and(|removed| seq > removed.final_seq)
    {
        return Err(EventChainError::Removed { author: name, seq });
    }
    if seq == 0 {
        return Err(EventChainError::BrokenChain { author: name, seq });
    }
    if Hlc::parse(&meta.hlc).is_none() {
        return Err(EventChainError::BadClock);
    }
    if !verify(&author.key, &meta.sig, &material(event)) {
        return Err(EventChainError::BadSignature { author: name, seq });
    }
    // Older writers sealed inbound relays as part of the local author's chain.
    // They are history only. New writes still go through strict check_authority.
    if legacy_external_chat(event) {
        check_recipients(roster, event, &meta.author)?;
    } else {
        check_authority(roster, event, &meta.author)?;
    }
    Ok(meta)
}

/// Whether `author` may write this event (§9). The event's own principal must be
/// the author's person, one of the author's agents, or the author's daemon.
pub fn check_authority(
    roster: &Roster,
    event: &Event,
    author: &str,
) -> Result<(), EventChainError> {
    let deny = |what: String| EventChainError::Unauthorized {
        author: author.into(),
        what,
    };
    let is_owner = roster.owner().handle == author;
    let principal_ok = match event.by.as_str() {
        // Only the owner speaks as the system; a member's own system events stay
        // on its replica. Agent cards are signed by `system` from any member and
        // are checked by agent ownership below.
        "system" => is_owner || event.kind == super::append::AGENT_KIND,
        "" | "user" => false,
        by => match by.strip_prefix("user:") {
            Some(handle) => handle == author,
            None => valid_agent(by) && agent_owner(by, roster) == author,
        },
    };
    if !principal_ok {
        return Err(deny(format!("as {:?}", event.by)));
    }
    match event.kind.as_str() {
        "chat.message" => check_recipients(roster, event, author)?,
        "chat.reaction" | "chat.reply_request.cancelled" => {}
        super::append::AGENT_KIND => {
            let card = event
                .data
                .get("actor")
                .and_then(|value| {
                    serde_json::from_value::<super::agents::AgentCard>(value.clone()).ok()
                })
                .ok_or_else(|| deny("an invalid agent card".into()))?;
            if event.by != "system"
                || !valid_agent(&card.id)
                || agent_owner(&card.id, roster) != author
                || (!is_owner && card.foreman)
                || event.data.get("removed").is_some_and(|v| !v.is_boolean())
            {
                return Err(deny("an invalid agent card".into()));
            }
        }
        // A lifecycle event can be locally authorized without being a replicated card.
        "actor.add"
            if event
                .data
                .get("actor")
                .and_then(|actor| actor.get("id"))
                .and_then(Value::as_str)
                .is_some_and(|id| valid_agent(id) && agent_owner(id, roster) == author) => {}
        _ => return Err(deny(event.kind.clone())),
    }
    Ok(())
}

/// A qualified relay principal cannot also be a local actor or shared person.
pub(crate) fn legacy_external_chat(event: &Event) -> bool {
    event.kind == "chat.message"
        && (event.by.strip_prefix("connect:").is_some_and(|peer| {
            !peer.is_empty()
                && peer
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        }) || event.by.split_once("::").is_some_and(|(group, sender)| {
            crate::group::validate_group_id(group).is_ok()
                && (sender == "user" || valid_agent(sender))
        }))
}

fn valid_agent(id: &str) -> bool {
    id == id.trim() && crate::actors::validate_actor_id(id).is_ok()
}

fn check_recipients(roster: &Roster, event: &Event, author: &str) -> Result<(), EventChainError> {
    let invalid = || EventChainError::Unauthorized {
        author: author.into(),
        what: "invalid shared recipients".into(),
    };
    if event
        .data
        .get("message_mode")
        .is_some_and(|mode| !matches!(mode.as_str(), Some("send" | "mail" | "request_reply")))
    {
        return Err(invalid());
    }
    let recipients = event
        .data
        .get("to")
        .and_then(Value::as_array)
        .filter(|items| !items.is_empty())
        .ok_or_else(invalid)?;
    let mut human = false;
    let mut agent = false;
    for value in recipients {
        let token = value.as_str().ok_or_else(invalid)?;
        if let Some(handle) = token.strip_prefix("user:") {
            // A member may since have left. Their history still belongs in the chain.
            if roster.member(handle).is_none() {
                return Err(invalid());
            }
            human = true;
        } else if matches!(token, "@all" | "@peers" | "@foreman") || valid_agent(token) {
            agent = true;
        } else {
            return Err(invalid());
        }
    }
    if human
        && (agent
            || event
                .data
                .get("message_mode")
                .is_some_and(|mode| mode == "mail"))
    {
        return Err(invalid());
    }
    Ok(())
}

/// Rewrite a locally typed `user` principal as this member's person (§6).
#[must_use]
pub fn resolve_user(principal: &str, own_handle: &str) -> String {
    if principal == "user" {
        user_principal(own_handle)
    } else {
        principal.to_owned()
    }
}
