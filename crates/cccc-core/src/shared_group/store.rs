//! Owner-only shared-Group state (§16), beside the ordinary Group ledger.
use super::chain::ChainHead;
use super::join_key::{JoinKey, OwnerAddr, expired};
use super::{Hlc, Roster, VersionVector, sha256_hex};
use crate::HomeLayout;
use crate::fs::{read_json, with_exclusive_lock, write_secret_json};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;

/// The Group document key that mirrors this replica's view of the roster.
pub const SHARED_GROUP_KEY: &str = "shared_group";

/// The first Inbox read on upgrade can precede the daemon's mirror refresh.
/// Only an old member mirror needs a disk lookup. Do not write on this read path.
pub(crate) fn restore_join_boundary(
    home: &HomeLayout,
    group_id: &str,
    group: &mut crate::GroupDoc,
) -> io::Result<()> {
    if let Some(shared) = group.extra.get_mut(SHARED_GROUP_KEY)
        && shared["owner"] == false
        && shared.get("joined_ms").is_none()
        && let Some(store) = SharedGroupStore::for_local(home, group_id)?
    {
        shared["joined_ms"] = store.state()?.joined_ms.into();
    }
    Ok(())
}

/// Replication progress: each author's chain head and the highest clock seen.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplicaState {
    #[serde(default)]
    pub heads: BTreeMap<String, ChainHead>,
    #[serde(default)]
    pub hlc: String,
    /// Verified conflicting sequence numbers. Only the affected author is paused.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub conflicts: BTreeMap<String, u64>,
    /// Last accepted signed timestamp per author, independent of local clock skew.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub author_clocks: BTreeMap<String, String>,
    /// When this replica joined, in Unix ms. Events authored earlier came with the
    /// join-time history and are never delivered to agents (§11). 0 for the owner.
    #[serde(default)]
    pub joined_ms: u64,
    /// A local seal whose ledger write has not been confirmed (see `append`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<super::append::PendingSeal>,
}

impl ReplicaState {
    #[must_use]
    pub fn version_vector(&self) -> VersionVector {
        self.heads
            .iter()
            .map(|(author, head)| (author.clone(), head.seq))
            .collect()
    }

    #[must_use]
    pub fn head(&self, author: &str) -> ChainHead {
        self.heads.get(author).cloned().unwrap_or_default()
    }

    #[must_use]
    pub fn clock(&self) -> Hlc {
        Hlc::parse(&self.hlc).unwrap_or_default()
    }

    /// Advance the clock past a value seen locally or on an imported event.
    pub fn observe(&mut self, seen: Hlc) {
        if seen > self.clock() {
            self.hlc = seen.to_string();
        }
    }
}

/// One join key as the owner keeps it: the secret only as a digest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyRecord {
    pub key_id: String,
    pub secret_digest: String,
    /// Original public endpoints for reproducible v1 invitations. Older
    /// randomly generated secrets have only a digest and cannot be recovered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) copy_addr_v1: Option<OwnerAddr>,
    pub expires_at: String,
    #[serde(default)]
    pub max_uses: Option<u32>,
    /// Instance keys admitted with this key; a retried join reuses its entry.
    #[serde(default)]
    pub used_by: Vec<String>,
    #[serde(default)]
    pub revoked: bool,
    pub created_at: String,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum JoinRefusal {
    #[error("this key is not valid for the Group")]
    UnknownKey,
    #[error("this key was revoked")]
    Revoked,
    #[error("this key has expired")]
    Expired,
    #[error("this key has been used the maximum number of times")]
    UsedUp,
}

impl KeyRecord {
    #[must_use]
    pub fn of(key: &JoinKey) -> Self {
        Self {
            key_id: key.key_id.clone(),
            secret_digest: key.secret_digest(),
            copy_addr_v1: None,
            expires_at: key.expires_at.clone(),
            max_uses: key.max_uses,
            used_by: Vec::new(),
            revoked: false,
            created_at: cccc_contracts::utc_now(),
        }
    }

    /// A retry from an already joined instance can still be idempotent
    /// after exhaustion, but a new invitee cannot use that key.
    pub fn copy_status(&self, now: chrono::DateTime<chrono::Utc>) -> &'static str {
        if self.revoked {
            "revoked"
        } else if expired(&self.expires_at, now) {
            "expired"
        } else if self
            .max_uses
            .is_some_and(|limit| self.used_by.len() >= limit as usize)
        {
            "exhausted"
        } else if self.copy_addr_v1.is_none() {
            "legacy"
        } else {
            "ready"
        }
    }

    /// Check a join and record its use (§5). Reusing the key from an instance it
    /// already admitted succeeds without consuming another use.
    pub fn admit(
        &mut self,
        secret: &str,
        instance_key: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<(), JoinRefusal> {
        if sha256_hex(secret.as_bytes()) != self.secret_digest {
            return Err(JoinRefusal::UnknownKey);
        }
        if self.revoked {
            return Err(JoinRefusal::Revoked);
        }
        if self.used_by.iter().any(|used| used == instance_key) {
            return Ok(());
        }
        if expired(&self.expires_at, now) {
            return Err(JoinRefusal::Expired);
        }
        if self
            .max_uses
            .is_some_and(|max| self.used_by.len() >= max as usize)
        {
            return Err(JoinRefusal::UsedUp);
        }
        self.used_by.push(instance_key.into());
        Ok(())
    }
}

/// Whether an author's event is revoked (§15): the owner removed that author
/// before holding it, so no replica shows, delivers or serves it.
#[must_use]
pub fn revoked(roster: &Roster, author: &str, seq: u64) -> bool {
    roster
        .member(author)
        .and_then(|member| member.removed.as_ref())
        .is_some_and(|removed| seq > removed.final_seq)
}

/// Whether a stored event is revoked (§15), judged from the Group document's
/// mirror alone, for readers that hold only the document.
#[must_use]
pub fn revoked_in(group: &crate::GroupDoc, event: &cccc_contracts::Event) -> bool {
    let Some(meta) = super::SgMeta::of(event) else {
        return false;
    };
    group
        .extra
        .get(SHARED_GROUP_KEY)
        .filter(|shared| {
            shared.get("wire_group").and_then(serde_json::Value::as_str)
                == meta.wire_group.as_deref()
        })
        .and_then(|shared| shared.get("revoked"))
        .and_then(|revoked| revoked.get(&meta.author))
        .and_then(serde_json::Value::as_u64)
        .is_some_and(|final_seq| meta.seq > final_seq)
}

/// Each removed member's `final_seq`, by handle, as the Web reads it.
fn revoked_after(roster: &Roster) -> serde_json::Value {
    roster
        .members
        .iter()
        .filter_map(|member| {
            let removed = member.removed.as_ref()?;
            Some((member.handle.clone(), serde_json::json!(removed.final_seq)))
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

#[derive(Clone, Debug)]
pub struct SharedGroupStore {
    pub(super) dir: PathBuf,
}

impl SharedGroupStore {
    pub fn new(home: &HomeLayout, group_id: &str) -> io::Result<Self> {
        let safe = !group_id.is_empty()
            && group_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-');
        if !safe {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid group_id",
            ));
        }
        Ok(Self {
            dir: Self::root(home).join(group_id),
        })
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Mirror the current roster and agents into the Group document again.
    pub fn refresh_mirror(&self) -> io::Result<()> {
        self.republish()
    }

    /// Mirror the current roster and agents into the Group document again.
    pub(crate) fn republish(&self) -> io::Result<()> {
        self.publish_people(&self.roster()?);
        Ok(())
    }

    fn root(home: &HomeLayout) -> PathBuf {
        home.root().join("state").join("shared_groups")
    }

    /// Group IDs this instance holds a shared-Group replica for.
    pub fn list(home: &HomeLayout) -> io::Result<Vec<String>> {
        let entries = match std::fs::read_dir(Self::root(home)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut ids: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().join("roster.json").is_file())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        ids.sort();
        Ok(ids)
    }

    /// Run `operation` under this Group's shared-state lock.
    pub fn locked<T>(&self, operation: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        with_exclusive_lock(&self.dir.join("lock"), operation)
    }

    #[must_use]
    pub fn is_shared(&self) -> bool {
        self.dir.join("roster.json").is_file()
    }

    pub fn roster(&self) -> io::Result<Roster> {
        read_json(&self.dir.join("roster.json"))
    }

    /// Save a verified roster: the first one, or a valid successor of the current one.
    pub fn save_roster(&self, next: &Roster) -> io::Result<()> {
        self.persist_roster(next)?;
        self.publish_people(next);
        Ok(())
    }

    pub(super) fn persist_roster(&self, next: &Roster) -> io::Result<()> {
        if self.dir.file_name() != Some(next.group_id.as_ref()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                super::RosterError::Mismatch,
            ));
        }
        let invalid = |error: super::RosterError| io::Error::new(io::ErrorKind::InvalidData, error);
        match self.roster() {
            Ok(current) => current.check_successor(next).map_err(invalid)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                next.verify().map_err(invalid)?;
            }
            Err(error) => return Err(error),
        }
        std::fs::create_dir_all(&self.dir)?;
        write_secret_json(&self.dir.join("roster.json"), next)?;
        self.drop_revoked_waiting(next);
        Ok(())
    }

    /// Events of a removed author past its `final_seq` that wait for an earlier
    /// one would only be rejected once released, so they go now (§15).
    fn drop_revoked_waiting(&self, roster: &Roster) {
        let Ok(entries) = std::fs::read_dir(self.dir.join("pending")) else {
            return;
        };
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name();
            let Some((author, seq)) = name
                .to_str()
                .and_then(|name| name.strip_suffix(".json"))
                .and_then(|name| name.rsplit_once('-'))
            else {
                continue;
            };
            let Ok(seq) = seq.parse::<u64>() else {
                continue;
            };
            if (roster.dissolved || revoked(roster, author, seq))
                && let Err(error) = std::fs::remove_file(entry.path())
            {
                tracing::debug!(%error, "could not drop a revoked waiting event");
            }
        }
    }

    /// Mirror the roster into the Group document, where recipient resolution and
    /// the Web read it: this replica's handle, the owner's and everyone else's.
    /// Best effort: the roster file stays the authority.
    fn publish_people(&self, roster: &Roster) {
        let Some(home) = self
            .dir
            .ancestors()
            .nth(3)
            .and_then(|root| HomeLayout::from_path(root).ok())
        else {
            return;
        };
        let own = crate::instance_identity::InstanceIdentity::load(&home)
            .ok()
            .and_then(|identity| roster.member_by_key(&identity.public_key_b64).cloned());
        let people: Vec<serde_json::Value> = roster
            .members
            .iter()
            .filter(|member| own.as_ref().is_none_or(|own| own.key != member.key))
            .map(|member| {
                serde_json::json!({
                    "handle": member.handle,
                    "name": member.name,
                    "owner": member.key == roster.owner_key,
                    "removed": member.removed.is_some(),
                })
            })
            .collect();
        let active = |handle: &str| {
            roster
                .member(handle)
                .is_some_and(|member| member.removed.is_none())
        };
        let over_limit = self.agent_limit().1;
        let agents: Vec<serde_json::Value> = self
            .remote_agents()
            .unwrap_or_default()
            .agents
            .into_values()
            .filter(|(handle, card)| {
                active(handle)
                    && own.as_ref().is_none_or(|own| &own.handle != handle)
                    && !over_limit.contains(&card.id)
            })
            .map(|(handle, card)| {
                serde_json::json!({
                    "id": card.id,
                    "title": card.title,
                    "runtime": card.runtime,
                    "enabled": card.enabled,
                    "foreman": card.foreman,
                    "handle": handle,
                })
            })
            .collect();
        let mut summary = serde_json::json!({
            "handle": own.as_ref().map(|own| own.handle.clone()),
            "owner": own.as_ref().is_some_and(|own| own.key == roster.owner_key),
            "read_only": self.read_only(roster, own.as_ref()),
            "leaving": self.is_leaving(),
            "people": people,
            "agents": agents,
            "over_limit": over_limit,
            "revoked": revoked_after(roster),
        });
        if summary["owner"] == false
            && let Ok(state) = self.state()
        {
            summary["joined_ms"] = state.joined_ms.into();
        }
        let Ok(local_id) = self.local_id() else {
            return;
        };
        if local_id != roster.group_id {
            summary["wire_group"] = serde_json::json!(roster.group_id);
        }
        let Ok(groups) = crate::GroupStore::new(home.clone()) else {
            return;
        };
        let result = groups.mutate(&local_id, |group| {
            // A delayed refresh of a retired share must not replace the local view.
            match Self::for_local(&home, &local_id)? {
                Some(active) if active.dir == self.dir => {
                    group.extra.insert(SHARED_GROUP_KEY.into(), summary);
                }
                None => {
                    group.extra.remove(SHARED_GROUP_KEY);
                }
                _ => {}
            }
            Ok(())
        });
        if let Err(error) = result
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::debug!(%error, "could not mirror a shared Group roster");
        }
    }

    /// Whether this replica can no longer write (§15): not a member, removed,
    /// leaving, or the Group was dissolved.
    #[must_use]
    pub fn read_only(&self, roster: &Roster, own: Option<&super::RosterMember>) -> bool {
        own.is_none_or(|own| own.removed.is_some()) || roster.dissolved || self.is_leaving()
    }

    /// This member asked the owner to remove it (§15). Until the owner applies it,
    /// the replica stops writing and stops pulling, and keeps its history.
    #[must_use]
    pub fn is_leaving(&self) -> bool {
        self.dir.join("leaving.json").is_file()
    }

    pub fn set_leaving(&self) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        write_secret_json(
            &self.dir.join("leaving.json"),
            &serde_json::json!({"at": cccc_contracts::utc_now()}),
        )?;
        self.publish_people(&self.roster()?);
        Ok(())
    }

    /// Forget this replica's shared state, once its Group is deleted locally.
    pub fn purge(&self) -> io::Result<()> {
        match std::fs::remove_dir_all(&self.dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    pub fn state(&self) -> io::Result<ReplicaState> {
        match read_json(&self.dir.join("state.json")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(ReplicaState::default()),
            other => other,
        }
    }

    pub fn save_state(&self, state: &ReplicaState) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        write_secret_json(&self.dir.join("state.json"), state)
    }

    pub fn keys(&self) -> io::Result<Vec<KeyRecord>> {
        match read_json(&self.dir.join("keys.json")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            other => other,
        }
    }

    pub fn save_keys(&self, keys: &[KeyRecord]) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        write_secret_json(&self.dir.join("keys.json"), &keys)
    }
}
