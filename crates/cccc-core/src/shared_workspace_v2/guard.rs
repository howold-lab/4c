//! Deletion guard and safe local directory scanner.
//!
//! Normal deletions become first-class signed save records, whereas a missing workspace root,
//! sudden wipe of all files, or anomalous mass deletion relative to the directory's base
//! tree returns `SaveDecision::NeedsConfirmation` without generating or propagating a record.
//!
//! Safety rules during scanning:
//! - Symlinks and special files are reported in `skipped`; if a symlink replaces an already
//!   tracked file in `baseline`, its baseline entry is preserved instead of propagating a delete.
//! - Non-UTF-8 filenames are skipped and reported (`SkipReason::InvalidUtf8Path`) instead of
//!   lossy-renaming them into potential collisions.
//! - On platforms where POSIX executable bits cannot be read (e.g. Windows), tracked files
//!   inherit their `baseline` executable bit instead of clearing `+x` on every save.
use super::types::{BlobStore, FileEntry, Tree, WorkspaceError, validate_tree};
use crate::shared_group::sha256_hex;
use crate::workspace_names::shared_path;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

/// Configurable thresholds for anomalous mass-deletion protection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeleteGuardConfig {
    /// Minimum baseline file count before ratio-based mass-delete guard activates.
    pub min_files_for_ratio: usize,
    /// Maximum allowed deleted percentage (0..=100) before requiring confirmation.
    pub max_delete_ratio_percent: u8,
    /// Maximum allowed absolute deleted file count in one save before requiring confirmation.
    pub max_delete_count: usize,
}

impl Default for DeleteGuardConfig {
    fn default() -> Self {
        Self {
            min_files_for_ratio: 5,
            max_delete_ratio_percent: 50,
            max_delete_count: 50,
        }
    }
}

/// Reason why a save was paused pending explicit user confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeleteGuardReason {
    /// Target workspace root directory does not exist or is not a directory.
    WorkspaceMissing { path: String },
    /// Every tracked file disappeared at once from a non-empty baseline.
    AllFilesDeleted { previous_count: usize },
    /// Deletion count or ratio exceeded safety thresholds.
    MassDelete {
        deleted_count: usize,
        previous_count: usize,
        sample_paths: Vec<String>,
    },
}

/// Outcome of attempting to save a workspace snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveDecision<T> {
    Saved(T),
    NeedsConfirmation(DeleteGuardReason),
}

/// Reason a filesystem entry was skipped during directory scanning.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    Symlink,
    UnsupportedFileType,
    InvalidUtf8Path,
}

/// Record of an entry skipped while scanning a working directory.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkippedEntry {
    pub path: String,
    pub reason: SkipReason,
}

/// Output of scanning a local directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanResult {
    pub tree: Tree,
    pub skipped: Vec<SkippedEntry>,
}

/// Decide the executable bit for a scanned file: use the platform bit when available,
/// otherwise inherit the baseline entry's bit (so Windows never clears Unix `+x`).
#[must_use]
pub fn resolve_scanned_executable(
    platform_exec: Option<bool>,
    baseline: Option<&FileEntry>,
) -> bool {
    platform_exec.unwrap_or_else(|| baseline.is_some_and(|e| e.executable))
}

/// Inspect the diff from `baseline` to `candidate` and decide whether deletion protection triggers.
#[must_use]
pub fn check_delete_guard(
    baseline: &Tree,
    candidate: &Tree,
    config: DeleteGuardConfig,
    confirmed: bool,
) -> Option<DeleteGuardReason> {
    if confirmed || baseline.is_empty() {
        return None;
    }
    let previous_count = baseline.len();
    if candidate.is_empty() {
        return Some(DeleteGuardReason::AllFilesDeleted { previous_count });
    }
    // Content that reappears under a new name was moved, not deleted. Each new
    // file accounts for one old file, so copies cannot hide a deletion.
    let mut moved: BTreeMap<&str, usize> = BTreeMap::new();
    for (path, entry) in candidate {
        if !baseline.contains_key(path) {
            *moved.entry(entry.blob.as_str()).or_default() += 1;
        }
    }
    let deleted: Vec<&String> = baseline
        .iter()
        .filter(|(path, _)| !candidate.contains_key(*path))
        .filter(|(_, entry)| match moved.get_mut(entry.blob.as_str()) {
            Some(left) if *left > 0 => {
                *left -= 1;
                false
            }
            _ => true,
        })
        .map(|(path, _)| path)
        .collect();
    let deleted_count = deleted.len();
    if deleted_count == 0 {
        return None;
    }
    let ratio_exceeded = previous_count >= config.min_files_for_ratio
        && deleted_count.saturating_mul(100)
            > previous_count.saturating_mul(usize::from(config.max_delete_ratio_percent));
    let count_exceeded = deleted_count >= config.max_delete_count;
    if ratio_exceeded || count_exceeded {
        return Some(DeleteGuardReason::MassDelete {
            deleted_count,
            previous_count,
            sample_paths: deleted.into_iter().take(10).cloned().collect(),
        });
    }
    None
}

/// Scan a local directory into a validated `Tree`, storing file bytes in `blobs` and
/// returning any skipped entries with their paths and reasons.
///
/// Passing `baseline` preserves tracked entries that were replaced by symlinks or special
/// files, and preserves executable bits on platforms without POSIX mode bits.
pub fn scan_dir(
    root: &Path,
    baseline: Option<&Tree>,
    blobs: &mut BlobStore,
) -> Result<SaveDecision<ScanResult>, WorkspaceError> {
    scan(root, baseline, false, None, &mut |bytes| blobs.put(bytes))
}

/// Like `scan_dir`, for files that Git or the earlier version already tracks. What
/// `.gitignore` or a `vendor` folder would keep local later is part of the project here.
pub fn scan_tracked(
    root: &Path,
    baseline: &Tree,
    blobs: &mut BlobStore,
) -> Result<SaveDecision<ScanResult>, WorkspaceError> {
    scan(root, Some(baseline), true, None, &mut |bytes| {
        blobs.put(bytes)
    })
}

/// Like `scan_dir`, but only hashes. Files unchanged since the previous scan are not read again.
pub fn scan_hashes(
    root: &Path,
    baseline: Option<&Tree>,
    cache: &mut ScanCache,
) -> Result<SaveDecision<ScanResult>, WorkspaceError> {
    let mut old = std::mem::take(cache);
    if !cfg!(unix) && old.1.is_none_or(|read| read.elapsed() > REREAD) {
        old = ScanCache(BTreeMap::new(), Some(Instant::now()));
    }
    cache.1 = old.1;
    let result = scan(
        root,
        baseline,
        false,
        Some((&mut old, cache)),
        &mut |bytes| sha256_hex(&bytes),
    );
    if result.is_err() {
        *cache = old;
    }
    result
}

type Stamp = (u64, SystemTime, u64, i64, i64);

/// File hashes from the previous scan, keyed by path and checked against file metadata.
#[derive(Debug, Default)]
pub struct ScanCache(BTreeMap<String, (Stamp, String)>, Option<Instant>);

/// Without a change time some edits stay invisible, so everything is read again this often.
const REREAD: Duration = Duration::from_secs(10 * 60);

fn stamp(meta: &fs::Metadata) -> std::io::Result<Stamp> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok((
            meta.len(),
            meta.modified()?,
            meta.ino(),
            meta.ctime(),
            meta.ctime_nsec(),
        ))
    }
    #[cfg(not(unix))]
    Ok((meta.len(), meta.modified()?, 0, 0, 0))
}

type Caches<'a> = Option<(&'a mut ScanCache, &'a mut ScanCache)>;
type Sink<'a> = &'a mut dyn FnMut(Vec<u8>) -> String;

// A file written during the last moments can change again without a new timestamp.
const SETTLED: Duration = Duration::from_secs(2);

/// The hash, and the executable bit where the platform has one.
fn read_file(
    path: &Path,
    name: &str,
    caches: &mut Caches<'_>,
    sink: Sink<'_>,
) -> std::io::Result<(String, Option<bool>)> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() {
        return Err(std::io::Error::other("a file changed while it was read"));
    }
    let before = stamp(&meta)?;
    let known = caches
        .as_ref()
        .and_then(|(old, _)| old.0.get(name))
        .filter(|(known, _)| *known == before)
        .map(|(_, hash)| hash.clone());
    let hash = match known {
        Some(hash) => hash,
        None => sink(read_no_link(path)?),
    };
    if let Some((_, new)) = caches
        && settled(&before)
        && stamp(&fs::symlink_metadata(path)?)? == before
    {
        new.0.insert(name.to_owned(), (before, hash.clone()));
    }
    Ok((hash, platform_executable(&meta)))
}

/// The change time counts too, since a tool can set an old modification time.
fn settled(stamp: &Stamp) -> bool {
    let changed = SystemTime::UNIX_EPOCH + Duration::from_secs(stamp.3.max(0).unsigned_abs());
    SystemTime::now()
        .duration_since(stamp.1.max(changed))
        .is_ok_and(|age| age > SETTLED)
}

/// Never follows a link that just took the place of the file.
fn read_no_link(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut options = fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NOFOLLOW.bits().cast_signed());
    }
    let mut data = Vec::new();
    options.open(path)?.read_to_end(&mut data)?;
    Ok(data)
}

fn scan(
    root: &Path,
    baseline: Option<&Tree>,
    all_tracked: bool,
    caches: Caches<'_>,
    sink: Sink<'_>,
) -> Result<SaveDecision<ScanResult>, WorkspaceError> {
    let meta = match fs::metadata(root) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(SaveDecision::NeedsConfirmation(
                DeleteGuardReason::WorkspaceMissing {
                    path: root.display().to_string(),
                },
            ));
        }
        Err(err) => return Err(WorkspaceError::Io(err.to_string())),
    };
    if !meta.is_dir() {
        return Ok(SaveDecision::NeedsConfirmation(
            DeleteGuardReason::WorkspaceMissing {
                path: root.display().to_string(),
            },
        ));
    }

    let mut walk = Walk {
        baseline,
        all_tracked,
        tree: Tree::new(),
        skipped: Vec::new(),
        rules: Vec::new(),
        caches,
        sink,
    };
    walk.dir(root, "", false)?;
    let Walk {
        mut tree,
        mut skipped,
        ..
    } = walk;
    // A name this version does not write to disk is not a local deletion.
    for (path, entry) in baseline.into_iter().flatten() {
        if !shared_path(path, false) {
            tree.insert(path.clone(), entry.clone());
        }
    }
    skipped.sort();
    validate_tree(&tree)?;
    Ok(SaveDecision::Saved(ScanResult { tree, skipped }))
}

struct Walk<'a> {
    baseline: Option<&'a Tree>,
    all_tracked: bool,
    tree: Tree,
    skipped: Vec<SkippedEntry>,
    /// The `.gitignore` files from the root down to the current folder.
    rules: Vec<Gitignore>,
    caches: Caches<'a>,
    sink: Sink<'a>,
}

impl Walk<'_> {
    fn dir(
        &mut self,
        dir: &Path,
        rel_prefix: &str,
        in_ignored: bool,
    ) -> Result<(), WorkspaceError> {
        let mut entries = Vec::new();
        for entry in fs::read_dir(dir).map_err(|e| WorkspaceError::Io(e.to_string()))? {
            entries.push(entry.map_err(|e| WorkspaceError::Io(e.to_string()))?);
        }
        entries.sort_by_key(|e| e.file_name());
        // Only rules that travel with the project count, so every member ignores the same files.
        let own = entries.iter().any(|e| e.file_name() == ".gitignore");
        if own {
            let mut builder = GitignoreBuilder::new(dir);
            // An invalid line is skipped, as Git does.
            let _ = builder.add(dir.join(".gitignore"));
            self.rules
                .push(builder.build().unwrap_or_else(|_| Gitignore::empty()));
        }

        for entry in entries {
            let name = entry.file_name();
            if name == ".git"
                || name == ".cccc"
                || name
                    .to_str()
                    .is_some_and(|n| n.starts_with(super::place::PRIVATE))
            {
                continue;
            }
            let Some(name_utf8) = name.to_str() else {
                let lossy = name.to_string_lossy();
                let display = if rel_prefix.is_empty() {
                    lossy.into_owned()
                } else {
                    format!("{rel_prefix}/{lossy}")
                };
                self.skipped.push(SkippedEntry {
                    path: display,
                    reason: SkipReason::InvalidUtf8Path,
                });
                continue;
            };

            let rel_str = if rel_prefix.is_empty() {
                name_utf8.to_owned()
            } else {
                format!("{rel_prefix}/{name_utf8}")
            };
            let path = entry.path();
            let file_type = entry
                .file_type()
                .map_err(|e| WorkspaceError::Io(e.to_string()))?;

            // Generated folders and private files stay local. A dependency folder
            // is shared only as far as the project already carries it.
            // Git keeps following a file that was shared before it was ignored.
            let is_dir = file_type.is_dir();
            let ignored = in_ignored || is_ignored(&self.rules, &path, is_dir);
            if ignored && !self.all_tracked && !tracked(self.baseline, &rel_str) {
                continue;
            }
            if !shared_path(&rel_str, is_dir)
                || !self.all_tracked
                    && !file_type.is_dir()
                    && rel_str.split('/').any(|p| p.eq_ignore_ascii_case("vendor"))
                    && self
                        .baseline
                        .is_some_and(|known| !known.contains_key(&rel_str))
            {
                continue;
            }

            if file_type.is_symlink() {
                preserve_baseline_on_skip(&rel_str, self.baseline, &mut self.tree);
                self.skipped.push(SkippedEntry {
                    path: rel_str,
                    reason: SkipReason::Symlink,
                });
                continue;
            }
            if file_type.is_dir() {
                self.dir(&path, &rel_str, ignored)?;
            } else if file_type.is_file() {
                let (blob, platform_exec) = read_file(&path, &rel_str, &mut self.caches, self.sink)
                    .map_err(|e| WorkspaceError::Io(e.to_string()))?;
                let executable = resolve_scanned_executable(
                    platform_exec,
                    self.baseline.and_then(|b| b.get(&rel_str)),
                );
                self.tree.insert(rel_str, FileEntry { blob, executable });
            } else {
                preserve_baseline_on_skip(&rel_str, self.baseline, &mut self.tree);
                self.skipped.push(SkippedEntry {
                    path: rel_str,
                    reason: SkipReason::UnsupportedFileType,
                });
            }
        }
        if own {
            self.rules.pop();
        }
        Ok(())
    }
}

/// The nearest `.gitignore` that mentions the path decides.
fn is_ignored(rules: &[Gitignore], path: &Path, is_dir: bool) -> bool {
    rules
        .iter()
        .rev()
        .map(|rules| rules.matched(path, is_dir))
        .find(|found| !found.is_none())
        .is_some_and(|found| found.is_ignore())
}

/// Whether the shared version has this file, or anything in this folder.
fn tracked(baseline: Option<&Tree>, path: &str) -> bool {
    let Some(base) = baseline else { return false };
    let folder = format!("{path}/");
    base.contains_key(path)
        || base
            .range(folder.clone()..)
            .next()
            .is_some_and(|(name, _)| name.starts_with(&folder))
}

/// If a tracked file (or tracked subtree) was replaced on disk by a symlink/special file,
/// keep its baseline entries instead of silently propagating a deletion.
fn preserve_baseline_on_skip(rel_path: &str, baseline: Option<&Tree>, tree: &mut Tree) {
    let Some(base) = baseline else {
        return;
    };
    if let Some(entry) = base.get(rel_path) {
        tree.insert(rel_path.to_owned(), entry.clone());
    }
    let prefix = format!("{rel_path}/");
    for (path, entry) in base
        .range(prefix.clone()..)
        .take_while(|(k, _)| k.starts_with(&prefix))
    {
        tree.insert(path.clone(), entry.clone());
    }
}

#[cfg(unix)]
fn platform_executable(meta: &fs::Metadata) -> Option<bool> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn platform_executable(_meta: &fs::Metadata) -> Option<bool> {
    None
}
