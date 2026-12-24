//! Remembers which files in a folder were written for other members, and which version each
//! came from. After an interruption this tells an unfinished update from local edits.
use super::store::WorkspaceStore;
use super::types::{FileEntry, Tree, canonical_segment_key};
use crate::fs::{read_json, write_secret_json};
use crate::shared_group::sha256_hex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Deletions within this time count as one, however slowly they happen.
const DELETION_WINDOW: u64 = 10 * 60;

/// A file, or `None` where the version has none.
pub(super) type Entry = Option<FileEntry>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Plan {
    version: usize,
    /// In the order in which they change. The log has one byte for each finished one.
    files: Vec<(String, Entry)>,
}

/// A local save that is about to be stored. It counts once the history has it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Saving {
    pub(super) id: String,
    /// Edits of the base version. Otherwise `files` came from another version.
    pub(super) on_base: bool,
    pub(super) files: Vec<(String, Entry)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct State {
    /// The version this folder holds. It is only ever stored together with the rest.
    base: Option<Vec<String>>,
    saving: Vec<Saving>,
    versions: Vec<Vec<String>>,
    /// Files that differ from the base version, and the version they were written from.
    seen: BTreeMap<String, (Entry, usize)>,
    plan: Option<Plan>,
    number: u64,
    /// Recent local deletions and additions, with the time in seconds.
    deleted: Vec<(u64, String, FileEntry)>,
    added: Vec<(u64, String, FileEntry)>,
}

pub(super) struct Journal {
    stem: PathBuf,
    state: State,
}

impl Journal {
    /// `base` is used for a folder without a journal.
    pub(super) fn load(store: &WorkspaceStore, agent: &str, base: &[String]) -> io::Result<Self> {
        let name = &sha256_hex(agent.as_bytes())[..32];
        let stem = store.root().join("folders").join(name);
        let mut state = match read_json(&stem.with_extension("json")) {
            Err(e) if e.kind() == ErrorKind::NotFound => State::default(),
            result => result?,
        };
        state.base.get_or_insert_with(|| base.to_vec());
        let mut journal = Self { stem, state };
        journal.saved(store);
        Ok(journal)
    }

    pub(super) fn save(&self) -> io::Result<()> {
        write_secret_json(&self.stem.with_extension("json"), &self.state)
    }

    fn log(&self, number: u64) -> PathBuf {
        self.stem.with_extension(format!("{number}.log"))
    }

    pub(super) fn base(&self) -> &[String] {
        self.state.base.as_deref().unwrap_or_default()
    }

    /// Whether some files belong to another version than the base.
    pub(super) fn is_mixed(&self) -> bool {
        !self.state.seen.is_empty() || self.state.plan.is_some()
    }

    pub(super) fn was_interrupted(&self) -> bool {
        self.state.plan.is_some()
    }

    /// Every version of a file that may have been written.
    pub(super) fn written(&self) -> impl Iterator<Item = (&String, &FileEntry)> {
        let seen = self
            .state
            .seen
            .iter()
            .map(|(path, (entry, _))| (path, entry));
        let plan = self.state.plan.iter().flat_map(|p| &p.files);
        seen.chain(plan.map(|(path, entry)| (path, entry)))
            .filter_map(|(path, entry)| Some((path, entry.as_ref()?)))
    }

    fn finished(&self) -> io::Result<usize> {
        match fs::metadata(self.log(self.state.number)) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(0),
            result => Ok(usize::try_from(result?.len()).unwrap_or(usize::MAX)),
        }
    }

    /// The files an interrupted update had finished.
    pub(super) fn finished_files(&self) -> io::Result<BTreeSet<&String>> {
        let done = self.finished()?;
        let plan = self.state.plan.iter().flat_map(|p| &p.files);
        Ok(plan.take(done).map(|(path, _)| path).collect())
    }

    /// Settle what an interrupted update has written. Only the file it stopped at, or any
    /// file after a power failure, is judged by its content.
    pub(super) fn settle(&mut self, disk: &Tree) -> io::Result<()> {
        let done = self.finished()?;
        if let Some(plan) = self.state.plan.take() {
            for (at, (path, entry)) in plan.files.into_iter().enumerate() {
                if at < done || disk.get(&path) == entry.as_ref() {
                    self.state.seen.insert(path, (entry, plan.version));
                }
            }
            // From now on a change to the folder is an edit.
            self.save()?;
        }
        Ok(())
    }

    /// What the folder holds as long as nobody edits it.
    pub(super) fn expected(&self, base: &Tree) -> Tree {
        let mut tree = base.clone();
        for (path, (entry, _)) in &self.state.seen {
            match entry {
                Some(entry) => tree.insert(path.clone(), entry.clone()),
                None => tree.remove(path),
            };
        }
        tree
    }

    /// The version a file was written from, unless that is the base version.
    pub(super) fn origin(&self, path: &str) -> Option<usize> {
        self.state.seen.get(path).map(|(_, version)| *version)
    }

    pub(super) fn version(&self, at: usize) -> &[String] {
        &self.state.versions[at]
    }

    /// The version that decided about a path which `path` cannot exist next to.
    pub(super) fn displaced(&self, path: &str, disk: &Tree) -> Option<usize> {
        self.state
            .seen
            .iter()
            .find(|(other, _)| !disk.contains_key(*other) && collide(other, path))
            .map(|(_, (_, version))| *version)
    }

    fn add_version(&mut self, heads: &[String]) -> usize {
        self.state.versions.push(heads.to_vec());
        self.state.versions.len() - 1
    }

    /// Store which saves are coming, before the history does.
    pub(super) fn prepare(&mut self, saving: Vec<Saving>) -> io::Result<()> {
        self.state.saving = saving;
        self.save()
    }

    /// Take over the announced saves that reached the history, and forget the others.
    pub(super) fn saved(&mut self, store: &WorkspaceStore) {
        for save in std::mem::take(&mut self.state.saving) {
            if !store.engine().knows(&save.id) {
                continue;
            }
            if save.on_base {
                self.state.base = Some(vec![save.id]);
                // These files, and what had to go for them, now belong to the base.
                self.state.seen.retain(|path, (entry, _)| {
                    !save.files.iter().any(|(file, saved)| {
                        file == path || entry.is_none() && saved.is_some() && collide(file, path)
                    })
                });
            } else {
                let version = self.add_version(&[save.id]);
                for (path, entry) in save.files {
                    self.state.seen.insert(path, (entry, version));
                }
            }
        }
    }

    /// Store what is about to change, before the first change. Returns the log.
    pub(super) fn begin(
        &mut self,
        heads: &[String],
        files: Vec<(String, Entry)>,
    ) -> io::Result<File> {
        let version = self.add_version(heads);
        let before = self.log(self.state.number);
        self.state.number += 1;
        self.state.plan = Some(Plan { version, files });
        fs::create_dir_all(self.stem.parent().expect("a folder"))?;
        let log = File::create(self.log(self.state.number))?;
        self.save()?;
        match fs::remove_file(before) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
            _ => Ok(log),
        }
    }

    /// The history no longer counts a part of what this folder was filled from: `before` is
    /// what it holds, `base` what is left of it at `heads`. None of that is an edit.
    pub(super) fn rebase(
        &mut self,
        before: &Tree,
        base: &Tree,
        heads: &[String],
    ) -> io::Result<()> {
        let version = self.add_version(heads);
        for path in before.keys().chain(base.keys()) {
            let entry = before.get(path);
            if entry != base.get(path) {
                let seen = self.state.seen.entry(path.clone());
                seen.or_insert_with(|| (entry.cloned(), version));
            }
        }
        self.state.base = Some(heads.to_vec());
        self.save()
    }

    /// The whole folder now holds `heads`.
    pub(super) fn finish(&mut self, heads: &[String]) -> io::Result<()> {
        self.state.versions.clear();
        self.state.seen.clear();
        self.state.plan = None;
        self.state.base = Some(heads.to_vec());
        self.save()
    }

    /// `expected` with everything that was deleted lately. A file that lately appeared
    /// under another name makes up for one deleted file with the same content.
    pub(super) fn before_deletions(&self, expected: &Tree, disk: &Tree) -> Tree {
        let time = now();
        let mut before = expected.clone();
        for (at, path, entry) in &self.state.deleted {
            if recent(*at, time) && !disk.contains_key(path) {
                before.entry(path.clone()).or_insert_with(|| entry.clone());
            }
        }
        let mut gone: BTreeMap<&str, usize> = BTreeMap::new();
        for (path, entry) in &before {
            if !disk.contains_key(path) {
                *gone.entry(entry.blob.as_str()).or_default() += 1;
            }
        }
        let moved: Vec<&String> = self
            .state
            .added
            .iter()
            .filter(|(at, path, entry)| {
                recent(*at, time)
                    && disk.get(path).is_some_and(|e| e.blob == entry.blob)
                    && before.contains_key(path)
            })
            .filter(|(_, _, entry)| match gone.get_mut(entry.blob.as_str()) {
                Some(left) if *left > 0 => {
                    *left -= 1;
                    true
                }
                _ => false,
            })
            .map(|(_, path, _)| path)
            .collect();
        for path in moved {
            before.remove(path);
        }
        before
    }

    /// Note a shared local change. A confirmation covers everything deleted so far.
    pub(super) fn note(&mut self, expected: &Tree, disk: &Tree, confirmed: bool) {
        let time = now();
        let state = &mut self.state;
        if confirmed {
            state.deleted.clear();
            state.added.clear();
            return;
        }
        state
            .deleted
            .retain(|(at, path, _)| recent(*at, time) && !disk.contains_key(path));
        state
            .added
            .retain(|(at, path, _)| recent(*at, time) && disk.contains_key(path));
        for (from, to, list) in [
            (expected, disk, &mut state.deleted),
            (disk, expected, &mut state.added),
        ] {
            for (path, entry) in from {
                if !to.contains_key(path) {
                    list.push((time, path.clone(), entry.clone()));
                }
            }
        }
    }
}

/// Whether two different paths cannot be in one folder: one is a folder in the other, or
/// they only differ in a way that some computers ignore.
pub(super) fn collide(a: &str, b: &str) -> bool {
    let (mut a, mut b) = (a.split('/'), b.split('/'));
    loop {
        match (a.next(), b.next()) {
            (Some(x), Some(y)) if x == y => {}
            (Some(x), Some(y)) => return canonical_segment_key(x) == canonical_segment_key(y),
            (None, None) => return false,
            _ => return true,
        }
    }
}

fn recent(at: u64, time: u64) -> bool {
    time.saturating_sub(at) < DELETION_WINDOW
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
