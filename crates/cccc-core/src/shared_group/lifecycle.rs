//! A local Group outlives its invitations. The first share uses its existing ID.
//! Subsequent shares have independent wire IDs, signed rosters and chain heads.
//! Only the owner has a local-to-wire binding; members use the wire ID as usual.
use super::{Roster, SharedGroupStore};
use crate::fs::{read_json, with_exclusive_lock, write_secret_json};
use crate::instance_identity::InstanceIdentity;
use crate::{GroupStore, HomeLayout};
use std::io;

impl SharedGroupStore {
    pub fn wire_id(&self) -> &str {
        self.dir
            .file_name()
            .and_then(|id| id.to_str())
            .expect("validated Group ID")
    }

    pub fn local_id(&self) -> io::Result<String> {
        match read_json::<String>(&self.path("owner_group.json")) {
            Ok(id) => {
                crate::group::validate_group_id(&id)?;
                Ok(id)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(self.wire_id().to_owned()),
            Err(e) => Err(e),
        }
    }

    /// Resolve a local operation. Never redirect a network request via this lookup.
    pub fn for_local(home: &HomeLayout, local_id: &str) -> io::Result<Option<Self>> {
        let base = Self::new(home, local_id)?;
        if !base.is_shared() {
            return Ok(None);
        }
        match read_json::<Option<String>>(&base.path("current.json")) {
            Ok(None) => Ok(None),
            Ok(Some(id)) => {
                let current = Self::new(home, &id)?;
                if current.local_id()? != local_id || !current.is_shared() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "invalid sharing binding",
                    ));
                }
                Ok(Some(current))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Some(base)),
            Err(e) => Err(e),
        }
    }

    pub fn share(home: &HomeLayout, local_id: &str, name: &str) -> io::Result<()> {
        let base = Self::new(home, local_id)?;
        with_exclusive_lock(&base.path("lifecycle.lock"), || {
            if Self::for_local(home, local_id)?.is_some() {
                return Ok(());
            }
            let identity = InstanceIdentity::load_or_create(home)?;
            let current = if base.is_shared() {
                // The terminal roster remains at its original address for offline peers.
                let id = format!("g_{}", uuid::Uuid::new_v4().simple());
                let fresh = Self::new(home, &id)?;
                std::fs::create_dir(&fresh.dir)?;
                write_secret_json(&fresh.path("owner_group.json"), &local_id)?;
                fresh
            } else {
                base.clone()
            };
            let mut roster = Roster::create(current.wire_id(), &identity.public_key_b64, name, "");
            roster.sign(&identity)?;
            current.persist_roster(&roster)?;
            if current.dir != base.dir {
                write_secret_json(&base.path("current.json"), &roster.group_id)?;
            }
            current.refresh_mirror()
        })
    }

    /// End the current sharing session, retaining a signed terminal roster.
    /// A retry can complete an interrupted stop without rotating the Group.
    pub fn stop_sharing(home: &HomeLayout, local_id: &str) -> io::Result<()> {
        let base = Self::new(home, local_id)?;
        let groups = GroupStore::new(home.clone())?;
        with_exclusive_lock(&base.path("lifecycle.lock"), || {
            if let Some(current) = Self::for_local(home, local_id)? {
                let identity = InstanceIdentity::load(home)?;
                with_exclusive_lock(&current.path("import.lock"), || {
                    current.locked(|| {
                        let mut roster = current.roster()?;
                        if roster.owner_key != identity.public_key_b64 {
                            return Err(io::Error::new(
                                io::ErrorKind::PermissionDenied,
                                "only the owner can stop sharing",
                            ));
                        }
                        if !roster.dissolved {
                            roster.dissolve();
                            roster.sign(&identity)?;
                            current.persist_roster(&roster)?;
                        }
                        current.save_keys(&[])?;
                        write_secret_json(&base.path("current.json"), &Option::<String>::None)
                    })
                })?;
            }
            groups.mutate(local_id, |group| {
                group.extra.remove(super::store::SHARED_GROUP_KEY);
                Ok(())
            })
        })
    }

    pub fn purge_local(home: &HomeLayout, local_id: &str) -> io::Result<()> {
        let base = Self::new(home, local_id)?;
        if base.path("current.json").is_file() {
            for id in Self::list(home)? {
                let store = Self::new(home, &id)?;
                if id != local_id && store.local_id().is_ok_and(|id| id == local_id) {
                    store.purge()?;
                }
            }
        }
        base.purge()
    }
}
