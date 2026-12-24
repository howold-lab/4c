//! What a person or an agent can do about a conflict: look at both versions and settle it for
//! everyone.
use super::engine::SaveRequest;
use super::guard::SaveDecision;
use super::history;
use super::journal::collide;
use super::merge::{exceeds_text_merge_limit, is_text};
use super::store::WorkspaceStore;
use super::types::{ConflictRecord, FileEntry, Tree, WorkspaceError, validate_tree};
use crate::instance_identity::InstanceIdentity;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    /// The version that is in the folder now.
    Current,
    /// The version that was set aside.
    Other,
    /// Both, the one set aside under a new name.
    Both,
}

/// One conflict with the file as it is in the folder now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenConflict {
    pub record: ConflictRecord,
    pub now: Option<FileEntry>,
    can_swap: bool,
}

impl OpenConflict {
    /// Whether the version set aside can take the place of the current one. Never where
    /// other files would have to go for it.
    #[must_use]
    pub fn can_swap(&self) -> bool {
        self.can_swap && !self.is_same()
    }

    /// Whether one file can take the place of both versions. Not where a folder or another
    /// spelling of the name is involved: that would remove files the conflict is not about.
    #[must_use]
    pub fn can_merge(&self) -> bool {
        self.can_swap
    }

    /// Whether the current version already is the one that was set aside.
    #[must_use]
    pub fn is_same(&self) -> bool {
        self.can_swap && self.now == self.record.other.entry
    }

    /// Names the current version, so a choice can tell whether it still is the one that the
    /// person saw.
    #[must_use]
    pub fn seen(&self) -> Option<String> {
        history::seen(self.now.as_ref())
    }

    #[must_use]
    pub fn can_keep_both(&self) -> bool {
        let other = self.record.other.entry.as_ref();
        other.is_some_and(|other| {
            !self.can_swap || self.now.as_ref().is_some_and(|now| now.blob != other.blob)
        })
    }
}

/// Conflicts that nobody has settled yet.
pub fn open_conflicts(store: &mut WorkspaceStore) -> Result<Vec<OpenConflict>, WorkspaceError> {
    let main = store.engine_mut().head_state()?;
    Ok(main
        .conflicts
        .into_iter()
        .map(|record| {
            let path = &record.other.path;
            OpenConflict {
                now: main.tree.get(&record.chosen.path).cloned(),
                can_swap: *path == record.chosen.path
                    && !main.tree.keys().any(|k| k != path && collide(k, path)),
                record,
            }
        })
        .collect())
}

/// Conflicts that a person settles by hand by making the file what the other side had.
/// `base` is the version they had in front of them.
pub(super) fn settled_by_hand(
    store: &mut WorkspaceStore,
    base: &[String],
    expected: &Tree,
    disk: &Tree,
) -> Result<Vec<String>, WorkspaceError> {
    if store.engine().heads() != base {
        return Ok(Vec::new());
    }
    Ok(open_conflicts(store)?
        .into_iter()
        .filter(|c| {
            let path = &c.record.other.path;
            c.can_swap
                && disk.get(path) != expected.get(path)
                && disk.get(path) == c.record.other.entry.as_ref()
        })
        .map(|c| c.record.id)
        .collect())
}

fn find(store: &mut WorkspaceStore, id: &str) -> Result<OpenConflict, WorkspaceError> {
    open_conflicts(store)?
        .into_iter()
        .find(|c| c.record.id == id)
        .ok_or(WorkspaceError::Changed)
}

/// What going from one version to another changes. `None` if either is not text or too long
/// to compare.
pub(super) fn diff(
    store: &WorkspaceStore,
    from: Option<&FileEntry>,
    to: Option<&FileEntry>,
) -> Result<Option<String>, WorkspaceError> {
    let text = |entry: Option<&FileEntry>| -> Result<Option<String>, WorkspaceError> {
        let Some(entry) = entry else {
            return Ok(Some(String::new()));
        };
        let bytes = store
            .engine()
            .blobs()
            .load(&entry.blob)
            .ok_or_else(|| WorkspaceError::MissingBlob(entry.blob.clone()))?;
        let fits = is_text(&bytes) && !exceeds_text_merge_limit(&bytes);
        Ok(fits.then(|| String::from_utf8_lossy(&bytes).into_owned()))
    };
    Ok(text(from)?
        .zip(text(to)?)
        .map(|(from, to)| diffy::create_patch(&from, &to).to_string()))
}

/// What going from the current version to the other one changes.
pub fn compare(
    store: &mut WorkspaceStore,
    id: &str,
) -> Result<(OpenConflict, Option<String>), WorkspaceError> {
    let conflict = find(store, id)?;
    let diff = diff(
        store,
        conflict.now.as_ref(),
        conflict.record.other.entry.as_ref(),
    )?;
    Ok((conflict, diff))
}

/// Settle a conflict for everyone. `seen` is the version the person was looking at.
pub fn resolve(
    store: &mut WorkspaceStore,
    identity: &InstanceIdentity,
    author: &str,
    id: &str,
    seen: Option<&str>,
    keep: Keep,
) -> Result<(), WorkspaceError> {
    let conflict = find(store, id)?;
    if conflict.seen().as_deref() != seen {
        return Err(WorkspaceError::Changed);
    }
    // Signing over a gap in one's own history would look like a forgery.
    if !store.is_complete_for(author) {
        return Err(WorkspaceError::Incomplete);
    }
    let main = store.engine_mut().head_state()?;
    let mut tree = main.tree;
    let other = &conflict.record.other;
    match keep {
        Keep::Current => {}
        Keep::Other if conflict.can_swap() => {
            match &other.entry {
                Some(entry) => tree.insert(other.path.clone(), entry.clone()),
                None => tree.remove(&other.path),
            };
        }
        Keep::Both if conflict.can_keep_both() => {
            let entry = other.entry.clone().expect("checked");
            let path = free_name(&tree, &other.path, &other.origin.author, &entry);
            tree.insert(path, entry);
        }
        _ => {
            return Err(WorkspaceError::Malformed(
                "this conflict has no such choice",
            ));
        }
    }
    save(store, identity, author, "user", main.heads, tree, id)
}

/// What an agent made of both versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Merged {
    File(Vec<u8>),
    Deleted,
    Both,
    /// What everyone has now.
    Current,
}

/// Settle a conflict with the result of an agent that worked on the version at `heads`.
/// Everything saved since then merges with it.
pub fn merge(
    store: &mut WorkspaceStore,
    identity: &InstanceIdentity,
    author: &str,
    agent: &str,
    heads: &[String],
    id: &str,
    merged: Merged,
) -> Result<(), WorkspaceError> {
    let conflict = find(store, id)?;
    if !store.is_complete_for(author) {
        return Err(WorkspaceError::Incomplete);
    }
    let mut tree = store.engine_mut().tree_at_heads(heads)?;
    let (path, other) = (&conflict.record.chosen.path, &conflict.record.other);
    match merged {
        Merged::Current => {}
        Merged::File(data) if conflict.can_merge() => {
            // Nobody asked for another mode, so the file keeps the one it has.
            let entry = tree.get(path).or(other.entry.as_ref());
            let executable = entry.is_some_and(|entry| entry.executable);
            let blob = store.engine_mut().blobs_mut().put(data);
            tree.insert(path.clone(), FileEntry { blob, executable });
        }
        Merged::Deleted if conflict.can_merge() => {
            tree.remove(path);
        }
        Merged::Both if conflict.can_keep_both() => {
            let entry = other.entry.clone().expect("checked");
            let name = free_name(&tree, &other.path, &other.origin.author, &entry);
            tree.insert(name, entry);
        }
        _ => {
            return Err(WorkspaceError::Malformed(
                "this conflict has no such choice",
            ));
        }
    }
    save(store, identity, author, agent, heads.to_vec(), tree, id)
}

fn save(
    store: &mut WorkspaceStore,
    identity: &InstanceIdentity,
    author: &str,
    agent: &str,
    base_heads: Vec<String>,
    tree: Tree,
    id: &str,
) -> Result<(), WorkspaceError> {
    validate_tree(&tree)?;
    let decision = store.engine_mut().create_save(
        identity,
        SaveRequest {
            author: author.to_owned(),
            agent: agent.to_owned(),
            base_heads,
            tree,
            resolved_conflicts: vec![id.to_owned()],
            confirm_mass_delete: true,
        },
    )?;
    match decision {
        SaveDecision::Saved(_) => Ok(()),
        SaveDecision::NeedsConfirmation(_) => {
            Err(WorkspaceError::Malformed("confirmed save was held"))
        }
    }
}

/// `notes (bob).md` for `notes.md`. If a file is in the way of the folder, the folder gets
/// the new name.
fn free_name(tree: &Tree, path: &str, author: &str, entry: &FileEntry) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    for number in 1.. {
        let label = match number {
            1 => author.to_owned(),
            n => format!("{author} {n}"),
        };
        for at in (0..parts.len()).rev() {
            let (stem, extension) = match parts[at].rfind('.') {
                Some(dot) if at + 1 == parts.len() && dot > 0 => parts[at].split_at(dot),
                _ => (parts[at], ""),
            };
            let mut parts: Vec<String> = parts.iter().map(|p| (*p).to_owned()).collect();
            parts[at] = format!("{stem} ({label}){extension}");
            let name = parts.join("/");
            let taken = |other: &String| *other == name || collide(other, &name);
            // Two members may choose the same at once.
            if tree.get(&name) == Some(entry) || !tree.keys().any(taken) {
                return name;
            }
        }
    }
    unreachable!("some number is free")
}
