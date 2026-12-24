//! The owner-signed member list (§4). The owner is its only writer, so rosters
//! never conflict: replicas accept only a valid signature with a higher epoch.
use super::{MAX_MEMBER_INSTANCES, derive_handle, derive_handle_avoiding, validate_handle, verify};
use crate::instance_identity::InstanceIdentity;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Removed {
    pub epoch: u64,
    /// The author's last accepted seq; every replica rejects later ones (§15).
    pub final_seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RosterMember {
    pub handle: String,
    /// Raw base64 Ed25519 instance public key.
    pub key: String,
    /// Descriptive only, never authority.
    pub name: String,
    pub joined_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<Removed>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roster {
    pub v: u8,
    pub group_id: String,
    pub owner_key: String,
    pub epoch: u64,
    pub members: Vec<RosterMember>,
    pub settings_digest: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dissolved: bool,
    /// Reserved for delegated signing (§19.3); must be absent in v1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admins: Option<Vec<String>>,
    #[serde(default)]
    pub sig: String,
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RosterError {
    #[error("the roster signature does not verify against its owner key")]
    BadSignature,
    #[error("unsupported roster version {0}")]
    Version(u8),
    #[error("this roster delegates signing to admins; upgrade CCCC to use it")]
    UpgradeRequired,
    #[error("the roster is malformed: {0}")]
    Malformed(&'static str),
    #[error("the roster belongs to another Group or owner")]
    Mismatch,
    #[error("the roster epoch {next} is not newer than {current}")]
    Stale { current: u64, next: u64 },
    #[error("the roster rewrites or drops an earlier member")]
    Rewritten,
    #[error("the Group already has {MAX_MEMBER_INSTANCES} members")]
    Full,
    #[error("the Group was dissolved")]
    Dissolved,
    #[error("no member has the handle {0}")]
    UnknownHandle(String),
    #[error("the owner cannot be removed")]
    OwnerRemoval,
}

impl Roster {
    /// A new roster for a Group this instance shares (§18). Unsigned until `sign`.
    #[must_use]
    pub fn create(
        group_id: &str,
        owner_key: &str,
        owner_name: &str,
        settings_digest: &str,
    ) -> Self {
        Self {
            v: 1,
            group_id: group_id.into(),
            owner_key: owner_key.into(),
            epoch: 1,
            members: vec![RosterMember {
                handle: derive_handle(owner_name, &[]),
                key: owner_key.into(),
                name: owner_name.into(),
                joined_epoch: 1,
                removed: None,
            }],
            settings_digest: settings_digest.into(),
            dissolved: false,
            admins: None,
            sig: String::new(),
        }
    }

    /// The canonical signing material: compact JSON with sorted keys, without `sig`.
    #[must_use]
    pub fn material(&self) -> Vec<u8> {
        let mut value = serde_json::to_value(self).expect("a roster always serializes");
        if let Value::Object(map) = &mut value {
            map.remove("sig");
        }
        serde_json::to_vec(&value).expect("a JSON value always serializes")
    }

    pub fn sign(&mut self, identity: &InstanceIdentity) -> io::Result<()> {
        if identity.public_key_b64 != self.owner_key {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "only the owner instance signs the roster",
            ));
        }
        self.sig = identity.sign(&self.material())?;
        Ok(())
    }

    /// Structure and signature checks for a roster on its own.
    pub fn verify(&self) -> Result<(), RosterError> {
        if self.v != 1 {
            return Err(RosterError::Version(self.v));
        }
        if self
            .admins
            .as_ref()
            .is_some_and(|admins| !admins.is_empty())
        {
            return Err(RosterError::UpgradeRequired);
        }
        let mut handles = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for member in &self.members {
            validate_handle(&member.handle).map_err(|_| RosterError::Malformed("handle"))?;
            if !handles.insert(member.handle.as_str()) || !keys.insert(member.key.as_str()) {
                return Err(RosterError::Malformed("duplicate member"));
            }
            if member.joined_epoch == 0 || member.joined_epoch > self.epoch {
                return Err(RosterError::Malformed("joined_epoch"));
            }
        }
        self.members
            .first()
            .filter(|owner| owner.key == self.owner_key && owner.removed.is_none())
            .ok_or(RosterError::Malformed(
                "the owner must be the first, active member",
            ))?;
        if self.active().count() > MAX_MEMBER_INSTANCES {
            return Err(RosterError::Full);
        }
        if !verify(&self.owner_key, &self.sig, &self.material()) {
            return Err(RosterError::BadSignature);
        }
        Ok(())
    }

    /// Accept `next` as this roster's successor (§4): same Group and owner, a
    /// higher epoch, and every earlier member kept with its key; a removal is final.
    pub fn check_successor(&self, next: &Self) -> Result<(), RosterError> {
        next.verify()?;
        if next.group_id != self.group_id || next.owner_key != self.owner_key {
            return Err(RosterError::Mismatch);
        }
        if next.epoch <= self.epoch {
            return Err(RosterError::Stale {
                current: self.epoch,
                next: next.epoch,
            });
        }
        if self.dissolved && !next.dissolved {
            return Err(RosterError::Rewritten);
        }
        for before in &self.members {
            let kept = next.member(&before.handle).is_some_and(|after| {
                after.key == before.key
                    && after.joined_epoch == before.joined_epoch
                    && match (&before.removed, &after.removed) {
                        (Some(was), Some(now)) => was == now,
                        (Some(_), None) => false,
                        (None, _) => true,
                    }
            });
            if !kept {
                return Err(RosterError::Rewritten);
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn owner(&self) -> &RosterMember {
        &self.members[0]
    }

    #[must_use]
    pub fn member(&self, handle: &str) -> Option<&RosterMember> {
        self.members.iter().find(|member| member.handle == handle)
    }

    #[must_use]
    pub fn member_by_key(&self, key: &str) -> Option<&RosterMember> {
        self.members.iter().find(|member| member.key == key)
    }

    pub fn active(&self) -> impl Iterator<Item = &RosterMember> {
        self.members
            .iter()
            .filter(|member| member.removed.is_none())
    }

    /// Admit an instance (§5). Admitting a key that is already active returns its
    /// handle without a new epoch, so a retried join consumes nothing.
    pub fn admit(&mut self, key: &str, name: &str) -> Result<(String, bool), RosterError> {
        self.admit_avoiding(key, name, &[])
    }

    /// `admit`, with a handle that no existing agent ID starts with (§6).
    pub fn admit_avoiding(
        &mut self,
        key: &str,
        name: &str,
        agent_ids: &[String],
    ) -> Result<(String, bool), RosterError> {
        if self.dissolved {
            return Err(RosterError::Dissolved);
        }
        if let Some(member) = self.member_by_key(key) {
            return match member.removed {
                None => Ok((member.handle.clone(), false)),
                Some(_) => Err(RosterError::Rewritten),
            };
        }
        if self.active().count() >= MAX_MEMBER_INSTANCES {
            return Err(RosterError::Full);
        }
        let taken: Vec<&str> = self
            .members
            .iter()
            .map(|member| member.handle.as_str())
            .collect();
        let handle = derive_handle_avoiding(name, &taken, agent_ids);
        self.epoch += 1;
        self.members.push(RosterMember {
            handle: handle.clone(),
            key: key.into(),
            name: name.into(),
            joined_epoch: self.epoch,
            removed: None,
        });
        Ok((handle, true))
    }

    /// Remove a member (§15), keeping its entry so the handle is never reused.
    pub fn remove(&mut self, handle: &str, final_seq: u64) -> Result<(), RosterError> {
        if self.owner().handle == handle {
            return Err(RosterError::OwnerRemoval);
        }
        let epoch = self.epoch + 1;
        let member = self
            .members
            .iter_mut()
            .find(|member| member.handle == handle)
            .ok_or_else(|| RosterError::UnknownHandle(handle.into()))?;
        if member.removed.is_none() {
            member.removed = Some(Removed { epoch, final_seq });
            self.epoch = epoch;
        }
        Ok(())
    }

    pub fn dissolve(&mut self) {
        if !self.dissolved {
            self.dissolved = true;
            self.epoch += 1;
        }
    }
}
