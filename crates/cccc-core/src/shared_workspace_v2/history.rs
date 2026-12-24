//! What members changed, newest first, and going back to an earlier version. Going back is a
//! new save like any other, so it reaches everyone and can itself be taken back.
use super::engine::SaveRequest;
use super::guard::SaveDecision;
use super::resolve::diff;
use super::store::WorkspaceStore;
use super::types::{ConflictRecord, FileEntry, SaveRecord, Tree, WorkspaceError, validate_tree};
use crate::instance_identity::InstanceIdentity;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Added,
    Changed,
    Deleted,
    /// Two versions were merged and the one in the folder stayed.
    Kept,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub path: String,
    pub kind: Kind,
    /// Whether the file still is as this change left it.
    pub latest: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub id: String,
    pub author: String,
    pub agent: String,
    /// When it arrived on this computer, in milliseconds. Saves carry no time of their own.
    pub received_at: Option<u64>,
    /// Whether it settled a conflict.
    pub merged: bool,
    pub files: Vec<File>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub changes: Vec<Change>,
    /// Continue after this change.
    pub next: Option<String>,
    /// Names the version that everyone has now.
    pub version: String,
}

/// The version that a merge did not take as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Other {
    pub author: String,
    pub agent: String,
    pub deleted: bool,
    /// From the result of the merge to this version.
    pub diff: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    pub file: File,
    /// `None` if a version is not text or too long to compare.
    pub diff: Option<String>,
    pub now: Option<String>,
    pub other: Option<Other>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    /// As it was before the change.
    Before,
    /// The version that the merge did not take.
    Other,
}

/// Names a version of one file, so a choice can tell whether it still is the one that the
/// person saw.
pub(super) fn seen(entry: Option<&FileEntry>) -> Option<String> {
    let entry = entry?;
    let mode = if entry.executable { ":x" } else { "" };
    Some(format!("{}{mode}", entry.blob))
}

/// Every save after all that build on it. Among the others the one that arrived last is first.
fn newest_first(store: &WorkspaceStore) -> Vec<(String, Option<u64>)> {
    let engine = store.engine();
    let parents: BTreeMap<&String, Vec<String>> = engine
        .active()
        .map(|(id, record)| {
            let parents = engine.resolve_effective_parents(&record.parents);
            (id, parents.unwrap_or_default())
        })
        .collect();
    let mut open: BTreeMap<&String, usize> = parents.keys().map(|id| (*id, 0)).collect();
    for parent in parents.values().flatten() {
        if let Some(open) = open.get_mut(parent) {
            *open += 1;
        }
    }
    let ready = |id: &String| (store.received_at(id), id.clone());
    let mut heap: BinaryHeap<_> = open
        .iter()
        .filter(|(_, open)| **open == 0)
        .map(|(id, _)| ready(id))
        .collect();
    let mut order = Vec::with_capacity(parents.len());
    while let Some((time, id)) = heap.pop() {
        for parent in &parents[&id] {
            if let Some(open) = open.get_mut(parent) {
                *open -= 1;
                if *open == 0 {
                    heap.push(ready(parent));
                }
            }
        }
        order.push((id, time));
    }
    order
}

/// Changed files with what they were before.
type Before = BTreeMap<String, (Kind, Option<FileEntry>)>;

fn changed(
    store: &mut WorkspaceStore,
    record: &SaveRecord,
    settled: &[&ConflictRecord],
) -> Result<Before, WorkspaceError> {
    let before = store.engine_mut().tree_at_heads(&record.parents)?;
    let mut files = Before::new();
    for (path, old) in &before {
        match record.tree.get(path) {
            Some(new) if new == old => {}
            Some(_) => {
                files.insert(path.clone(), (Kind::Changed, Some(old.clone())));
            }
            None => {
                files.insert(path.clone(), (Kind::Deleted, Some(old.clone())));
            }
        }
    }
    for path in record
        .tree
        .keys()
        .filter(|path| !before.contains_key(*path))
    {
        files.insert(path.clone(), (Kind::Added, None));
    }
    for conflict in settled {
        let path = &conflict.chosen.path;
        files
            .entry(path.clone())
            .or_insert_with(|| (Kind::Kept, before.get(path).cloned()));
    }
    Ok(files)
}

fn conflicts(
    store: &mut WorkspaceStore,
) -> Result<BTreeMap<String, ConflictRecord>, WorkspaceError> {
    let all = store.engine_mut().all_produced_conflicts()?;
    Ok(all.into_iter().map(|c| (c.id.clone(), c)).collect())
}

fn settled<'a>(
    all: &'a BTreeMap<String, ConflictRecord>,
    record: &SaveRecord,
) -> Vec<&'a ConflictRecord> {
    let ids = record.resolved_conflicts.iter();
    ids.filter_map(|id| all.get(id)).collect()
}

/// One page. `merges` leaves out everything that did not settle a conflict.
pub fn history(
    store: &mut WorkspaceStore,
    before: Option<&str>,
    merges: bool,
    limit: usize,
) -> Result<Page, WorkspaceError> {
    let order = newest_first(store);
    let start = match before {
        None => 0,
        Some(id) => {
            let at = order.iter().position(|(other, _)| other == id);
            at.ok_or(WorkspaceError::Changed)? + 1
        }
    };
    let main = store.engine_mut().head_state()?;
    let all = conflicts(store)?;
    let mut changes: Vec<Change> = Vec::new();
    let mut next = None;
    for (id, received_at) in order.into_iter().skip(start) {
        let Some(record) = store.engine().record(&id).cloned() else {
            continue;
        };
        if merges && record.resolved_conflicts.is_empty() {
            continue;
        }
        let files = changed(store, &record, &settled(&all, &record))?;
        if files.is_empty() {
            continue;
        }
        if changes.len() >= limit.max(1) {
            next = changes.last().map(|change| change.id.clone());
            break;
        }
        changes.push(Change {
            id,
            author: record.author,
            agent: record.agent,
            received_at,
            merged: !record.resolved_conflicts.is_empty(),
            files: files
                .into_iter()
                .map(|(path, (kind, _))| File {
                    latest: main.tree.get(&path) == record.tree.get(&path),
                    path,
                    kind,
                })
                .collect(),
        });
    }
    Ok(Page {
        changes,
        next,
        version: main.tree_hash,
    })
}

fn find(store: &WorkspaceStore, id: &str) -> Result<SaveRecord, WorkspaceError> {
    let record = store.engine().record(id).cloned();
    record.ok_or(WorkspaceError::Malformed("this change is not known here"))
}

/// The version of `path` that a merge did not take. Not where the two had different names:
/// then one cannot simply take the place of the other.
fn set_aside<'a>(settled: &[&'a ConflictRecord], path: &str) -> Option<&'a ConflictRecord> {
    let mut settled = settled.iter();
    let found = settled.find(|c| c.chosen.path == path && c.other.path == path);
    found.copied()
}

/// One file of a change.
pub fn change(store: &mut WorkspaceStore, id: &str, path: &str) -> Result<Detail, WorkspaceError> {
    let record = find(store, id)?;
    let all = conflicts(store)?;
    let settled = settled(&all, &record);
    let files = changed(store, &record, &settled)?;
    let (kind, before) = files.get(path).ok_or(WorkspaceError::Malformed(
        "this change is about other files",
    ))?;
    let after = record.tree.get(path);
    let main = store.engine_mut().head_state()?.tree;
    let other = match set_aside(&settled, path) {
        Some(conflict) => Some(Other {
            author: conflict.other.origin.author.clone(),
            agent: conflict.other.origin.agent.clone(),
            deleted: conflict.other.entry.is_none(),
            diff: diff(store, after, conflict.other.entry.as_ref())?,
        }),
        None => None,
    };
    Ok(Detail {
        file: File {
            path: path.to_owned(),
            kind: *kind,
            latest: main.get(path) == after,
        },
        diff: diff(store, before.as_ref(), after)?,
        now: seen(main.get(path)),
        other,
    })
}

/// Bring back an earlier version of one file, or of all files of a change, for everyone.
/// `now` is what the person was looking at: the file, or the version of the whole folder.
/// Returns how many files that changed.
#[allow(clippy::too_many_arguments)]
pub fn restore(
    store: &mut WorkspaceStore,
    identity: &InstanceIdentity,
    author: &str,
    id: &str,
    path: Option<&str>,
    to: To,
    now: Option<&str>,
) -> Result<usize, WorkspaceError> {
    let record = find(store, id)?;
    let all = conflicts(store)?;
    let settled = settled(&all, &record);
    let mut files: BTreeMap<String, Option<FileEntry>> = changed(store, &record, &settled)?
        .into_iter()
        .filter(|(name, _)| path.is_none_or(|path| path == name))
        .map(|(name, (_, before))| (name, before))
        .collect();
    if files.is_empty() {
        return Err(WorkspaceError::Malformed(
            "this change is about other files",
        ));
    }
    if to == To::Other {
        let conflict = path.and_then(|path| set_aside(&settled, path));
        let conflict = conflict.ok_or(WorkspaceError::Malformed("there is no other version"))?;
        files = [(conflict.other.path.clone(), conflict.other.entry.clone())].into();
    }
    let main = store.engine_mut().head_state()?;
    let current = match path {
        Some(path) => seen(main.tree.get(path)),
        None => Some(main.tree_hash.clone()),
    };
    if current.as_deref() != now {
        return Err(WorkspaceError::Changed);
    }
    // Signing over a gap in one's own history would look like a forgery.
    if !store.is_complete_for(author) {
        return Err(WorkspaceError::Incomplete);
    }
    let tree = with(&main.tree, &files);
    let names: BTreeSet<&String> = files.keys().collect();
    let count = names
        .iter()
        .filter(|name| main.tree.get(**name) != tree.get(**name))
        .count();
    if count == 0 {
        return Ok(0);
    }
    validate_tree(&tree).map_err(|_| {
        WorkspaceError::Malformed("another file or folder has this name now; rename it first")
    })?;
    let saved = store.engine_mut().create_save(
        identity,
        SaveRequest {
            author: author.to_owned(),
            agent: "user".to_owned(),
            base_heads: main.heads,
            tree,
            resolved_conflicts: Vec::new(),
            confirm_mass_delete: true,
        },
    )?;
    match saved {
        SaveDecision::Saved(_) => Ok(count),
        SaveDecision::NeedsConfirmation(_) => {
            Err(WorkspaceError::Malformed("confirmed save was held"))
        }
    }
}

fn with(tree: &Tree, files: &BTreeMap<String, Option<FileEntry>>) -> Tree {
    let mut tree = tree.clone();
    for (path, entry) in files {
        match entry {
            Some(entry) => tree.insert(path.clone(), entry.clone()),
            None => tree.remove(path),
        };
    }
    tree
}
