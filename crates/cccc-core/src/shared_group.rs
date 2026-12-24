//! Shared Groups (docs/standards/CCCC_SHARED_GROUP_V1.md): one Group replicated
//! across several people's instances. This module holds the pure, transport-free
//! parts: the owner-signed roster, join keys, per-author signed event chains,
//! hybrid logical clocks, version vectors and their owner-only storage.
use std::collections::BTreeMap;
use std::io;

pub mod agents;
pub mod append;
pub mod chain;
pub mod import;
pub mod join_key;
mod lifecycle;
pub mod roster;
pub mod store;
#[cfg(test)]
#[path = "shared_group/tests.rs"]
mod tests;

pub use chain::{EventChainError, SgMeta, event_hash, seal_event, verify_event};
pub use join_key::JoinKey;
pub use roster::{Removed, Roster, RosterError, RosterMember};
pub use store::SharedGroupStore;

/// QUIC ALPN for shared-Group traffic (§3).
pub const SHARED_GROUP_ALPN: &[u8] = b"cccc-shared-group/1";
/// v1 limits (§19.1).
pub const MAX_MEMBER_INSTANCES: usize = 64;
pub const MAX_AGENTS: usize = 256;
/// An event this far ahead of the receiver's clock is held (§10).
pub const MAX_CLOCK_LEAD_MS: u64 = 5 * 60 * 1000;

/// A handle is 2-12 lowercase ASCII letters or digits, starting with a letter (§2).
pub fn validate_handle(value: &str) -> io::Result<()> {
    let ok = (2..=12).contains(&value.len())
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    if ok {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a handle is 2-12 lowercase letters or digits, starting with a letter",
        ))
    }
}

/// Derive a free handle from a display name: its ASCII letters and digits,
/// lowercased, then a number when that handle was ever used in this Group.
#[must_use]
pub fn derive_handle(name: &str, taken: &[&str]) -> String {
    derive_handle_avoiding(name, taken, &[])
}

/// `derive_handle`, also skipping any handle that an existing agent ID already
/// starts with (`<handle>-`). Agent ownership follows the prefix (§6), so a new
/// member whose handle matched an earlier agent would take that agent's history.
#[must_use]
pub fn derive_handle_avoiding(name: &str, taken: &[&str], agent_ids: &[String]) -> String {
    let free = |candidate: &str| {
        !taken.contains(&candidate)
            && !agent_ids.iter().any(|id| {
                id.strip_prefix(candidate)
                    .is_some_and(|rest| rest.starts_with('-'))
            })
    };
    let mut base: String = name
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|ch| ch.to_ascii_lowercase())
        .skip_while(char::is_ascii_digit)
        .take(10)
        .collect();
    if base.len() < 2 {
        base = "member".into();
    }
    if free(&base) {
        return base;
    }
    (2..)
        .map(|number| format!("{base}{number}"))
        .find(|candidate| free(candidate))
        .expect("an unbounded range always yields a free handle")
}

/// Who may own an agent ID (§6): a member's agents are `<handle>-<name>`; any
/// other ID belongs to the owner.
#[must_use]
pub fn agent_owner<'a>(actor_id: &str, roster: &'a Roster) -> &'a str {
    roster
        .members
        .iter()
        .filter(|member| member.key != roster.owner_key)
        .find(|member| {
            actor_id
                .strip_prefix(member.handle.as_str())
                .is_some_and(|rest| rest.starts_with('-'))
        })
        .map_or_else(
            || roster.owner().handle.as_str(),
            |member| member.handle.as_str(),
        )
}

/// The principal a person has in a shared Group (§6).
#[must_use]
pub fn user_principal(handle: &str) -> String {
    format!("user:{handle}")
}

/// A hybrid logical clock value, `<unix_ms>-<counter>` (§10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Hlc {
    pub ms: u64,
    pub counter: u32,
}

impl Hlc {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let (ms, counter) = value.split_once('-')?;
        Some(Self {
            ms: ms.parse().ok()?,
            counter: counter.parse().ok()?,
        })
    }

    /// The next value for a local append: after both the wall clock and every
    /// value seen so far.
    #[must_use]
    pub fn tick(self, now_ms: u64) -> Self {
        if self.counter == u32::MAX {
            return Self {
                ms: now_ms.max(self.ms.saturating_add(1)),
                counter: 0,
            };
        }
        if now_ms > self.ms {
            Self {
                ms: now_ms,
                counter: 0,
            }
        } else {
            Self {
                ms: self.ms,
                counter: self.counter + 1,
            }
        }
    }

    /// Whether an incoming value runs too far ahead of the local clock (§10).
    #[must_use]
    pub fn too_far_ahead(self, now_ms: u64) -> bool {
        self.ms > now_ms.saturating_add(MAX_CLOCK_LEAD_MS)
    }
}

impl std::fmt::Display for Hlc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}-{}", self.ms, self.counter)
    }
}

/// The highest contiguous `seq` held per author handle (§7).
pub type VersionVector = BTreeMap<String, u64>;

/// What `have` lacks of `theirs`: per author, the first missing seq and the last.
#[must_use]
pub fn missing(have: &VersionVector, theirs: &VersionVector) -> Vec<(String, u64, u64)> {
    theirs
        .iter()
        .filter_map(|(author, &last)| {
            let held = have.get(author).copied().unwrap_or(0);
            (last > held).then(|| (author.clone(), held + 1, last))
        })
        .collect()
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    let digest = sha2::Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Verify an Ed25519 signature by a raw base64 instance public key.
pub(crate) fn verify(key_b64: &str, signature: &str, material: &[u8]) -> bool {
    crate::instance_identity::peer_id_from_public_key(key_b64).is_some_and(|peer_id| {
        crate::instance_identity::verify_signature(&peer_id, key_b64, signature, material)
    })
}

/// The instance keys this instance's relay admits for shared Groups (§12): the
/// active members of every shared Group in which this instance is itself an
/// active member. A removed member, or any member of a dissolved Group, is not
/// admitted.
#[must_use]
pub fn relay_members(home: &crate::HomeLayout) -> std::collections::BTreeSet<[u8; 32]> {
    use base64::Engine;
    let mut keys = std::collections::BTreeSet::new();
    let Ok(identity) = crate::instance_identity::InstanceIdentity::load(home) else {
        return keys;
    };
    let active = |roster: &Roster, key: &str| {
        !roster.dissolved
            && roster
                .member_by_key(key)
                .is_some_and(|member| member.removed.is_none())
    };
    for group_id in SharedGroupStore::list(home).unwrap_or_default() {
        let Ok(roster) = SharedGroupStore::new(home, &group_id).and_then(|store| store.roster())
        else {
            continue;
        };
        if !active(&roster, &identity.public_key_b64) {
            continue;
        }
        for member in roster.members.iter().filter(|m| active(&roster, &m.key)) {
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&member.key)
                && let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice())
            {
                keys.insert(key);
            }
        }
    }
    keys
}

/// The relay auth token a joiner presents to the owner's relay before it is in
/// any roster (§12): `cccc-shared-group:<group_id>:<key_id>:<secret>`.
pub const RELAY_JOIN_PREFIX: &str = "cccc-shared-group:";

#[must_use]
pub fn relay_join_token(group_id: &str, key_id: &str, secret: &str) -> String {
    format!("{RELAY_JOIN_PREFIX}{group_id}:{key_id}:{secret}")
}

/// Whether this instance's relay admits a joiner by its join key (§12): this
/// instance owns the Group, `instance_key` is not yet in that Group's roster,
/// and the key would admit it now. Once the joiner is in the roster, even as a
/// removed member, the key no longer admits it there: membership decides. The
/// check consumes no use; the owner records the use when it admits the join.
#[must_use]
pub fn relay_join_admits(home: &crate::HomeLayout, token: &str, instance_key: &[u8; 32]) -> bool {
    use base64::Engine;
    let Some(rest) = token.strip_prefix(RELAY_JOIN_PREFIX) else {
        return false;
    };
    let mut parts = rest.splitn(3, ':');
    let (Some(group_id), Some(key_id), Some(secret)) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let Ok(identity) = crate::instance_identity::InstanceIdentity::load(home) else {
        return false;
    };
    let Ok(store) = SharedGroupStore::new(home, group_id) else {
        return false;
    };
    let Ok(roster) = store.roster() else {
        return false;
    };
    if roster.dissolved || roster.owner_key != identity.public_key_b64 {
        return false;
    }
    let peer = base64::engine::general_purpose::STANDARD.encode(instance_key);
    if roster.member_by_key(&peer).is_some() {
        return false;
    }
    store.keys().is_ok_and(|keys| {
        keys.iter()
            .filter(|record| record.key_id == key_id)
            .any(|record| {
                record
                    .clone()
                    .admit(secret, &peer, chrono::Utc::now())
                    .is_ok()
            })
    })
}
