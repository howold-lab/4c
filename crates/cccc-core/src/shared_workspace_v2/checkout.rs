//! Keeps one working folder in step with the shared history, in both directions.
//!
//! A folder takes part once nobody has changed it for a moment, so half finished edits stay
//! local. Local changes are always saved first. Only then are files from other members
//! written, and only over content that is already in the history.
use super::guard::{DeleteGuardReason, SaveDecision, ScanCache, check_delete_guard, scan_hashes};
use super::journal::{Journal, Saving, collide};
use super::place::{self, absent, holds};
use super::store::WorkspaceStore;
use super::types::{FileEntry, Tree, WorkspaceError, canonical_path_key, tree_hash, validate_tree};
use super::{DeleteGuardConfig, SaveRequest, SkippedEntry};
use crate::instance_identity::InstanceIdentity;
use crate::workspace_names::shared_path;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A working folder and the version it currently holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkout {
    /// `"user"` or the agent that works here.
    pub agent: String,
    pub root: PathBuf,
    pub base_heads: Vec<String>,
}

/// What the previous scans saw. Lost on restart, which only costs one full read.
#[derive(Debug, Default)]
pub struct Watch {
    cache: ScanCache,
    seen: Option<(String, Instant)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    /// The folder holds the current shared version.
    Current,
    /// Someone is still editing. Nothing was saved or written.
    Editing,
    /// Too much disappeared at once. Nothing was saved or written.
    Held(DeleteGuardReason),
    /// A local file that is not shared occupies a path another member added.
    Blocked(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub step: Step,
    pub saved: Option<String>,
    /// Files changed in the folder on behalf of other members.
    pub updated: Vec<String>,
    pub skipped: Vec<SkippedEntry>,
    /// Names the files that are missing while a deletion is held.
    pub missing: Option<String>,
}

pub struct Options<'a> {
    pub quiet: Duration,
    pub deletions: Deletions<'a>,
}

/// What to do when too much disappeared at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Deletions<'a> {
    Hold,
    /// The person agreed to the missing files that this names (see `Report::missing`), or to
    /// whatever is missing now. Any other set is held again.
    Confirm(Option<&'a str>),
    /// Put the files back.
    Restore,
}

/// Run one step. The caller stores `checkout` afterwards. If that write is lost, the next
/// run saves the same content again on the older version, which merges without a change.
pub fn step(
    store: &mut WorkspaceStore,
    identity: &InstanceIdentity,
    author: &str,
    checkout: &mut Checkout,
    watch: &mut Watch,
    options: &Options<'_>,
) -> Result<Report, WorkspaceError> {
    let mut journal =
        Journal::load(store, &checkout.agent, &checkout.base_heads).map_err(io_error)?;
    checkout.base_heads = journal.base().to_vec();
    let Some(heads) = store
        .engine()
        .resolve_effective_parents(&checkout.base_heads)
    else {
        return Err(WorkspaceError::Incomplete);
    };
    // What a removed member shared too late is still in the folder, but nobody edited it here.
    if let Some(before) = store
        .tree_before_removal(&checkout.base_heads)
        .map_err(io_error)?
    {
        let base = store.engine_mut().tree_at_heads(&heads)?;
        journal.rebase(&before, &base, &heads).map_err(io_error)?;
        checkout.base_heads = heads;
    }
    let mut report = Report {
        step: Step::Current,
        saved: None,
        updated: Vec::new(),
        skipped: Vec::new(),
        missing: None,
    };
    let base = store.engine_mut().tree_at_heads(&checkout.base_heads)?;
    // Files another member shared are followed even where a rule here ignores them.
    let mut known = base.clone();
    for (path, entry) in journal.written() {
        known.entry(path.clone()).or_insert_with(|| entry.clone());
    }
    if journal.was_interrupted() {
        recover(&checkout.root, &base, &journal).map_err(io_error)?;
    }

    if options.deletions == Deletions::Restore {
        fs::create_dir_all(&checkout.root).map_err(io_error)?;
    }
    let scan = match scan_hashes(&checkout.root, Some(&known), &mut watch.cache)? {
        SaveDecision::Saved(scan) => scan,
        SaveDecision::NeedsConfirmation(reason) => {
            report.step = Step::Held(reason);
            return Ok(report);
        }
    };
    report.skipped = scan.skipped;
    let disk = scan.tree;
    journal.settle(&disk).map_err(io_error)?;
    let expected = journal.expected(&base);
    if disk == expected {
        watch.seen = None;
    } else {
        let hash = tree_hash(&disk);
        let since = match &watch.seen {
            Some((seen, since)) if *seen == hash => *since,
            _ => {
                let now = Instant::now();
                watch.seen = Some((hash, now));
                now
            }
        };
        if since.elapsed() < options.quiet {
            report.step = Step::Editing;
            return Ok(report);
        }
        let mut confirmed = false;
        if expected.keys().any(|path| !disk.contains_key(path)) {
            let before = journal.before_deletions(&expected, &disk);
            if options.deletions == Deletions::Restore {
                restore(&checkout.root, &disk, &before, store).map_err(io_error)?;
                // The next step looks at the folder again.
                watch.seen = None;
                report.step = Step::Editing;
                return Ok(report);
            }
            let reason = check_delete_guard(&before, &disk, DeleteGuardConfig::default(), false);
            if let Some(reason) = reason {
                let missing: Tree = before
                    .iter()
                    .filter(|(path, _)| !disk.contains_key(*path))
                    .map(|(path, entry)| (path.clone(), entry.clone()))
                    .collect();
                let missing = tree_hash(&missing);
                match options.deletions {
                    Deletions::Confirm(seen) if seen.is_none_or(|s| s == missing) => {
                        confirmed = true;
                    }
                    _ => {
                        report.missing = Some(missing);
                        report.step = Step::Held(reason);
                        return Ok(report);
                    }
                }
            }
        }
        // Signing over a gap in one's own history would look like a forgery.
        if !store.is_complete_for(author) {
            return Err(WorkspaceError::Incomplete);
        }
        for (path, entry) in &disk {
            if store.engine().blobs().contains(&entry.blob) {
                continue;
            }
            let bytes = fs::read(checkout.root.join(path)).map_err(io_error)?;
            if store
                .engine_mut()
                .blobs_mut()
                .put_verified(&entry.blob, bytes)
                .is_err()
            {
                watch.seen = None;
                report.step = Step::Editing;
                return Ok(report);
            }
        }
        let mut by_hand = if journal.is_mixed() {
            Vec::new()
        } else {
            super::resolve::settled_by_hand(store, journal.base(), &expected, &disk)?
        };
        let mut saving = Vec::new();
        for (version, paths, tree) in edits_by_version(&disk, &expected, &base, &journal, store)? {
            let heads = version.map_or(journal.base(), |at| journal.version(at));
            let decision = store.engine_mut().create_save(
                identity,
                SaveRequest {
                    author: author.to_owned(),
                    agent: checkout.agent.clone(),
                    base_heads: heads.to_vec(),
                    tree,
                    resolved_conflicts: if version.is_none() {
                        std::mem::take(&mut by_hand)
                    } else {
                        Vec::new()
                    },
                    confirm_mass_delete: true,
                },
            )?;
            let SaveDecision::Saved(record) = decision else {
                return Err(WorkspaceError::Malformed("confirmed save was held"));
            };
            let id = super::record_id(&record);
            report.saved = Some(id.clone());
            let files = paths
                .into_iter()
                .map(|path| (path.clone(), disk.get(path).cloned()))
                .collect();
            saving.push(Saving {
                id,
                on_base: version.is_none(),
                files,
            });
        }
        journal.note(&expected, &disk, confirmed);
        journal.prepare(saving).map_err(io_error)?;
        #[cfg(test)]
        place::tests_hook::before_place(&checkout.root);
        store.persist().map_err(io_error)?;
        #[cfg(test)]
        place::tests_hook::before_place(&checkout.root);
        journal.saved(store);
        checkout.base_heads = journal.base().to_vec();
        #[cfg(debug_assertions)]
        {
            // Otherwise the next step would take the difference for an edit, or miss one.
            let base = store.engine_mut().tree_at_heads(journal.base())?;
            debug_assert_eq!(
                journal.expected(&base),
                disk,
                "a save left the journal behind"
            );
        }
        watch.seen = None;
    }

    if store.engine().heads() == checkout.base_heads && !journal.is_mixed() {
        return Ok(report);
    }
    let main = store.engine_mut().head_state()?;
    match write_back(
        &checkout.root,
        &disk,
        &main.tree,
        store,
        &mut |files| journal.begin(&main.heads, files),
        &mut report.updated,
    )
    .map_err(io_error)?
    {
        Outcome::Done => {
            journal.finish(&main.heads).map_err(io_error)?;
            checkout.base_heads = main.heads;
        }
        // The older base stays. The journal tells which files were already written, and
        // the file that just changed is merged instead of overwritten.
        Outcome::Changed => report.step = Step::Editing,
        Outcome::Occupied(path) => report.step = Step::Blocked(path),
    }
    Ok(report)
}

fn io_error(error: io::Error) -> WorkspaceError {
    WorkspaceError::Io(error.to_string())
}

type Edits<'a> = Vec<(Option<usize>, Vec<&'a String>, Tree)>;

/// Split the local edits by the version their files came from, `None` being the base, each
/// with the whole tree to save.
fn edits_by_version<'a>(
    disk: &'a Tree,
    expected: &'a Tree,
    base: &Tree,
    journal: &Journal,
    store: &mut WorkspaceStore,
) -> Result<Edits<'a>, WorkspaceError> {
    let mut groups: BTreeMap<Option<usize>, BTreeSet<&String>> = BTreeMap::new();
    for path in disk.keys().chain(expected.keys()) {
        if disk.get(path) != expected.get(path) {
            // A new file belongs with the removal that made room for it.
            let version = journal
                .origin(path)
                .or_else(|| journal.displaced(path, disk));
            groups.entry(version).or_default().insert(path);
        }
    }
    let mut on_base = groups.remove(&None).unwrap_or_default();
    let mut edits = Edits::new();
    for (version, paths) in groups {
        let heads = journal
            .version(version.expect("the base was taken out"))
            .to_vec();
        let whole = store.engine_mut().tree_at_heads(&heads)?;
        let (tree, homeless) = apply(whole, &paths, disk, |path, entry| {
            journal.origin(path) == version || expected.get(path) == Some(entry)
        });
        on_base.extend(&homeless);
        let paths: Vec<_> = paths.difference(&homeless).copied().collect();
        if !paths.is_empty() {
            edits.push((version, paths, tree));
        }
    }
    if !on_base.is_empty() {
        // Whatever the base has in the way is gone from this folder.
        let (tree, _) = apply(base.clone(), &on_base, disk, |_, _| true);
        edits.push((None, on_base.into_iter().collect(), tree));
    }
    Ok(edits)
}

/// `tree` with the edits. A file in the way of a new one goes if `gone` agrees. Otherwise
/// the new one is returned as homeless.
fn apply<'a>(
    whole: Tree,
    paths: &BTreeSet<&'a String>,
    disk: &Tree,
    gone: impl Fn(&str, &FileEntry) -> bool,
) -> (Tree, BTreeSet<&'a String>) {
    let mut tree = whole.clone();
    for path in paths {
        match disk.get(*path) {
            Some(entry) => tree.insert((*path).clone(), entry.clone()),
            None => tree.remove(*path),
        };
    }
    let mut homeless = BTreeSet::new();
    if validate_tree(&tree).is_ok() {
        return (tree, homeless);
    }
    for path in paths.iter().filter(|path| disk.contains_key(**path)) {
        let in_the_way: Vec<String> = tree
            .keys()
            .filter(|other| !disk.contains_key(*other) && collide(other, path))
            .cloned()
            .collect();
        if in_the_way.iter().all(|other| gone(other, &tree[other])) {
            for other in in_the_way {
                tree.remove(&other);
            }
        } else {
            match whole.get(*path) {
                Some(entry) => tree.insert((*path).clone(), entry.clone()),
                None => tree.remove(*path),
            };
            homeless.insert(*path);
        }
    }
    (tree, homeless)
}

/// Write the files of `before` that are gone. Anything new in their place stays.
/// Bring back what a folder lacks of the version it builds on. The earlier version never
/// shared deletions, so nobody agreed to them.
pub fn fill(
    store: &mut WorkspaceStore,
    root: &Path,
    heads: &[String],
) -> Result<(), WorkspaceError> {
    if store.engine().resolve_effective_parents(heads).is_none() {
        return Err(WorkspaceError::Incomplete);
    }
    let base = store.engine_mut().tree_at_heads(heads)?;
    match scan_hashes(root, Some(&base), &mut ScanCache::default())? {
        SaveDecision::Saved(scan) => restore(root, &scan.tree, &base, store).map_err(io_error),
        SaveDecision::NeedsConfirmation(_) => {
            restore(root, &Tree::new(), &base, store).map_err(io_error)
        }
    }
}

fn restore(root: &Path, disk: &Tree, before: &Tree, store: &WorkspaceStore) -> io::Result<()> {
    for (path, entry) in before {
        if disk.contains_key(path) || !writable(root, path)? {
            continue;
        }
        let data = store
            .engine()
            .blobs()
            .load(&entry.blob)
            .ok_or_else(|| io::Error::other(format!("missing content of {path}")))?;
        let file = root.join(path);
        let dir = file.parent().expect("file in a folder");
        match fs::create_dir_all(dir) {
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::AlreadyExists | ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            result => result?,
        }
        clear_empty(&file);
        match place::prepare(dir, &data, entry.executable)?.persist_noclobber(&file) {
            Err(e)
                if !matches!(
                    e.error.kind(),
                    ErrorKind::AlreadyExists | ErrorKind::IsADirectory
                ) =>
            {
                return Err(e.error);
            }
            _ => {}
        }
    }
    Ok(())
}

/// Put files that a stopped write moved aside back in place, and drop its leftovers.
fn recover(root: &Path, base: &Tree, journal: &Journal) -> io::Result<()> {
    let mut versions: BTreeMap<&String, Vec<&FileEntry>> = BTreeMap::new();
    for (path, entry) in base.iter().chain(journal.written()) {
        versions.entry(path).or_default().push(entry);
    }
    let finished = journal.finished_files()?;
    let mut dirs = BTreeSet::new();
    for (path, entries) in versions {
        if writable(root, path)? {
            let file = root.join(path);
            place::recover(&file, &entries, finished.contains(path))?;
            dirs.insert(file.parent().expect("file in a folder").to_owned());
        }
    }
    dirs.iter().try_for_each(|dir| place::sweep(dir))
}

enum Outcome {
    Done,
    Changed,
    Occupied(String),
}

type Begin<'a> = &'a mut dyn FnMut(Vec<(String, Option<FileEntry>)>) -> io::Result<File>;

/// `begin` gets the changes in order, after all checks and before the first one. It returns
/// a log for the finished ones.
fn write_back(
    root: &Path,
    local: &Tree,
    target: &Tree,
    store: &WorkspaceStore,
    begin: Begin<'_>,
    updated: &mut Vec<String>,
) -> io::Result<Outcome> {
    let mut remove = Vec::new();
    let mut write = Vec::new();
    for (path, old) in local {
        if !target.contains_key(path) && writable(root, path)? {
            remove.push((path, old));
        }
    }
    for (path, new) in target {
        if local.get(path) != Some(new) && writable(root, path)? {
            write.push((path, new));
        }
    }
    if remove.is_empty() && write.is_empty() {
        return Ok(Outcome::Done);
    }
    // Check everything before the first change, so a busy folder is left alone.
    let leaving: BTreeSet<String> = remove.iter().map(|(p, _)| canonical_path_key(p)).collect();
    for (path, old) in &remove {
        if !holds(&root.join(path), old)? {
            return Ok(Outcome::Changed);
        }
    }
    let mut folders = BTreeSet::new();
    let mut there = BTreeSet::new();
    for (path, new) in &write {
        for (at, _) in path.match_indices('/') {
            let dir = &path[..at];
            if !folders.insert(dir) {
                continue;
            }
            match fs::symlink_metadata(root.join(dir)) {
                Ok(meta) if !meta.is_dir() && !leaving.contains(&canonical_path_key(dir)) => {
                    return Ok(Outcome::Occupied(dir.to_owned()));
                }
                Err(e) if !absent(&e) => return Err(e),
                _ => {}
            }
        }
        if let Some(old) = local.get(*path) {
            if !holds(&root.join(path), old)? {
                return Ok(Outcome::Changed);
            }
            continue;
        }
        if !leaving.contains(&canonical_path_key(path)) && already_there(root, path, new)? {
            there.insert(*path);
            continue;
        }
        let free = match fs::symlink_metadata(root.join(path)) {
            Err(e) if absent(&e) => true,
            Err(e) => return Err(e),
            Ok(meta) if meta.is_dir() => empties(root, path, &leaving)?,
            // The case-only rename of a file that is about to be removed.
            Ok(_) => leaving.contains(&canonical_path_key(path)),
        };
        if !free {
            // Someone's own file that is not shared, or was created just now.
            return Ok(Outcome::Occupied((*path).clone()));
        }
    }
    write.retain(|(path, _)| !there.contains(path));
    if remove.is_empty() && write.is_empty() {
        return Ok(Outcome::Done);
    }
    // New content comes first, so nothing is missing while the folder is in use. Only what
    // stands in the way of a new file goes before it.
    let arriving: BTreeSet<String> = write.iter().map(|(p, _)| canonical_path_key(p)).collect();
    let (first, last): (Vec<_>, Vec<_>) = remove.into_iter().partition(|(path, _)| {
        let key = canonical_path_key(path);
        let folder = format!("{key}/");
        arriving.contains(&key)
            || arriving
                .range(folder.clone()..)
                .next()
                .is_some_and(|p| p.starts_with(&folder))
            || key
                .match_indices('/')
                .any(|(at, _)| arriving.contains(&key[..at]))
    });
    let gone = |list: &[(&String, &FileEntry)]| -> Vec<_> {
        list.iter()
            .map(|(path, _)| ((*path).clone(), None))
            .collect()
    };
    let mut plan = gone(&first);
    plan.extend(
        write
            .iter()
            .map(|(p, new)| ((*p).clone(), Some((*new).clone()))),
    );
    plan.extend(gone(&last));
    let mut log = begin(plan)?;
    if !remove_all(root, &first, &mut log, updated)? {
        return Ok(Outcome::Changed);
    }
    for (path, new) in &write {
        let data = store
            .engine()
            .blobs()
            .load(&new.blob)
            .ok_or_else(|| io::Error::other(format!("missing content of {path}")))?;
        let file = root.join(path);
        let dir = file.parent().expect("file in a folder");
        match fs::create_dir_all(dir) {
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::AlreadyExists | ErrorKind::NotADirectory
                ) =>
            {
                return Ok(Outcome::Occupied((*path).clone()));
            }
            result => result?,
        }
        let temp = place::prepare(dir, &data, new.executable)?;
        match local.get(*path) {
            Some(old) => {
                if !place::replace(&file, old, new, temp, &mut log)? {
                    return Ok(Outcome::Changed);
                }
            }
            None => {
                clear_empty(&file);
                if let Err(error) = place::create(&file, temp, &mut log) {
                    return match error.kind() {
                        ErrorKind::AlreadyExists | ErrorKind::IsADirectory => {
                            Ok(Outcome::Occupied((*path).clone()))
                        }
                        _ => Err(error),
                    };
                }
            }
        }
        updated.push((*path).clone());
    }
    Ok(if remove_all(root, &last, &mut log, updated)? {
        Outcome::Done
    } else {
        Outcome::Changed
    })
}

/// A file that stayed local until now, such as one that `.gitignore` excludes, can already be
/// what the others share. The name on disk must be the same too, also in upper and lower case.
fn already_there(root: &Path, path: &str, entry: &FileEntry) -> io::Result<bool> {
    let file = root.join(path);
    Ok(holds(&file, entry)? && fs::canonicalize(&file)? == fs::canonicalize(root)?.join(path))
}

fn remove_all(
    root: &Path,
    files: &[(&String, &FileEntry)],
    log: &mut File,
    updated: &mut Vec<String>,
) -> io::Result<bool> {
    for (path, old) in files {
        let file = root.join(path);
        if !place::remove(&file, old, log)? {
            return Ok(false);
        }
        updated.push((*path).clone());
        let mut dir = file;
        while dir.pop() && dir != root && fs::remove_dir(&dir).is_ok() {}
    }
    Ok(true)
}

/// Remove folders without files, which an interruption can leave where a file belongs.
fn clear_empty(dir: &Path) {
    let is_dir = |path: &Path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir());
    if is_dir(dir) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            if is_dir(&entry.path()) {
                clear_empty(&entry.path());
            }
        }
        // Fails if anything is left inside.
        let _ = fs::remove_dir(dir);
    }
}

/// Whether nothing stays in this folder once the `leaving` files are gone.
fn empties(root: &Path, dir: &str, leaving: &BTreeSet<String>) -> io::Result<bool> {
    for entry in fs::read_dir(root.join(dir))? {
        let entry = entry?;
        let path = format!("{dir}/{}", entry.file_name().to_string_lossy());
        let goes = if entry.file_type()?.is_dir() {
            empties(root, &path, leaving)?
        } else {
            leaving.contains(&canonical_path_key(&path))
        };
        if !goes {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Never write a name the scanner ignores, and never through a link.
fn writable(root: &Path, path: &str) -> io::Result<bool> {
    if !shared_path(path, false) {
        return Ok(false);
    }
    let mut at = root.to_owned();
    for part in path.split('/') {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(meta) if meta.is_symlink() => return Ok(false),
            Ok(_) => {}
            Err(e) if absent(&e) => break,
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}
