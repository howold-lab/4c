//! A member's full copy of the shared folder history on disk.
//!
//! File contents and folder listings are stored once under their hash, as Git does, so a
//! save costs only the files and folders it changed. Records are never rewritten or removed.
use super::engine::{EngineSnapshot, WorkspaceEngine};
use super::guard::DeleteGuardConfig;
use super::record::{header_of, header_record_id};
use super::types::{
    BlobStore, EquivocationProof, FileEntry, RecordHeader, SaveRecord, Tree, WorkspaceCutoffs,
    is_sha256_hex,
};
use crate::fs::{read_json, sync_dir, try_exclusive_lock, write_secret_json};
use crate::shared_group::{Roster, sha256_hex};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// Content addressed files, `<two hex digits>/<hash>`.
#[derive(Debug)]
pub struct DiskBlobs {
    root: PathBuf,
    known: Mutex<BTreeSet<String>>,
    /// Damaged content, until it has been fetched again.
    lost: Mutex<BTreeSet<String>>,
    /// Folders with new files whose names may not be on disk yet.
    unsynced: Mutex<BTreeSet<PathBuf>>,
}

impl PartialEq for DiskBlobs {
    fn eq(&self, other: &Self) -> bool {
        self.root == other.root
    }
}
impl Eq for DiskBlobs {}

impl DiskBlobs {
    fn open(root: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&root)?;
        let mut known = BTreeSet::new();
        for dir in fs::read_dir(&root)? {
            let dir = dir?;
            if dir.file_type()?.is_dir() {
                for file in fs::read_dir(dir.path())? {
                    if let Some(name) = file?.file_name().to_str().filter(|n| is_sha256_hex(n)) {
                        known.insert(name.to_owned());
                    }
                }
            }
        }
        Ok(Self {
            root,
            known: Mutex::new(known),
            lost: Mutex::default(),
            unsynced: Mutex::default(),
        })
    }

    fn known(&self) -> MutexGuard<'_, BTreeSet<String>> {
        lock(&self.known)
    }

    pub(super) fn lost(&self) -> BTreeSet<String> {
        lock(&self.lost).clone()
    }

    fn forget(&self, hash: &str) {
        self.known().remove(hash);
        lock(&self.lost).insert(hash.to_owned());
    }

    /// Make the names of all new files durable.
    pub(super) fn sync(&self) -> io::Result<()> {
        let mut dirs = lock(&self.unsynced);
        if !dirs.is_empty() {
            for dir in dirs.iter() {
                sync_dir(dir)?;
            }
            sync_dir(&self.root)?;
            dirs.clear();
        }
        Ok(())
    }

    fn path(&self, hash: &str) -> PathBuf {
        self.root.join(&hash[..2]).join(hash)
    }

    pub(super) fn contains(&self, hash: &str) -> bool {
        self.known().contains(hash)
    }

    pub(super) fn write(&self, hash: &str, data: &[u8]) -> io::Result<()> {
        if self.contains(hash) {
            return Ok(());
        }
        let path = self.path(hash);
        let dir = path.parent().expect("sharded path");
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(data)?;
        file.as_file().sync_data()?;
        file.persist(&path).map_err(|e| e.error)?;
        lock(&self.unsynced).insert(dir.to_owned());
        self.known().insert(hash.to_owned());
        lock(&self.lost).remove(hash);
        Ok(())
    }

    pub(super) fn read_part(&self, hash: &str, offset: u64, max: usize) -> Option<(Vec<u8>, u64)> {
        if !self.contains(hash) {
            return None;
        }
        let mut file = File::open(self.path(hash)).ok()?;
        let size = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(offset)).ok()?;
        let mut data = Vec::new();
        file.take(max as u64).read_to_end(&mut data).ok()?;
        Some((data, size))
    }

    /// Damaged content is forgotten, so it can be fetched again from another member.
    pub(super) fn read(&self, hash: &str) -> Option<Vec<u8>> {
        if !self.contains(hash) {
            return None;
        }
        match fs::read(self.path(hash)) {
            Ok(data) if sha256_hex(&data) == hash => Some(data),
            Ok(_) => {
                // Gone from disk too, so a restart also knows it is missing.
                let _ = fs::remove_file(self.path(hash));
                self.forget(hash);
                None
            }
            Err(error) => {
                if error.kind() == io::ErrorKind::NotFound {
                    self.forget(hash);
                }
                None
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// One folder: file name to content, or folder name to its own listing.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Node {
    File(FileEntry),
    Folder { dir: String },
}

#[derive(Serialize, Deserialize)]
struct StoredRecord {
    header: RecordHeader,
    /// Empty for a save without files.
    dir: String,
}

#[derive(Default, PartialEq, Serialize, Deserialize)]
struct Meta {
    #[serde(default)]
    cutoffs: Option<WorkspaceCutoffs>,
    #[serde(default)]
    equivocations: BTreeMap<String, EquivocationProof>,
    #[serde(default)]
    voided_headers: BTreeMap<String, RecordHeader>,
}

/// The engine together with its files. Only one process may hold it.
pub struct WorkspaceStore {
    root: PathBuf,
    engine: WorkspaceEngine,
    dirs: DiskBlobs,
    stored: BTreeSet<String>,
    meta: Meta,
    /// The highest save per author on this disk, usable or not.
    highest: BTreeMap<String, u64>,
    _lock: File,
}

fn invalid(error: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

impl WorkspaceStore {
    /// Open or create the history under `root`.
    pub fn open(root: &Path, roster: Roster) -> io::Result<Self> {
        let lock = try_exclusive_lock(&root.join("store.lock"))?.ok_or_else(|| {
            io::Error::new(io::ErrorKind::WouldBlock, "shared folder is already open")
        })?;
        let blobs = BlobStore::on_disk(Arc::new(DiskBlobs::open(root.join("blobs"))?));
        let dirs = DiskBlobs::open(root.join("dirs"))?;
        let saved = root.join("records");
        fs::create_dir_all(&saved)?;
        let path = root.join("meta.json");
        let meta: Meta = if path.try_exists()? {
            read_json(&path)?
        } else {
            Meta::default()
        };
        let mut records = Vec::new();
        let mut stored = BTreeSet::new();
        let mut cache = BTreeMap::new();
        let mut highest: BTreeMap<String, u64> = BTreeMap::new();
        for file in fs::read_dir(&saved)? {
            let file = file?;
            let name = file.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            if !is_sha256_hex(id) {
                continue;
            }
            let record: StoredRecord = read_json(&file.path())?;
            if header_record_id(&record.header) != id {
                return Err(invalid(format!("damaged save {id}")));
            }
            // Kept on disk for recovery, but no longer part of the history.
            if meta.voided_headers.contains_key(id) {
                stored.insert(id.to_owned());
                continue;
            }
            let last = highest.entry(record.header.author.clone()).or_default();
            *last = record.header.seq.max(*last);
            let mut tree = Tree::new();
            // A save with missing parts is left out and fetched again from another member.
            if !record.dir.is_empty() && !read_tree(&dirs, &record.dir, "", &mut tree, &mut cache)?
                || tree.values().any(|entry| !blobs.contains(&entry.blob))
            {
                tracing::warn!(id, "a shared folder save is incomplete on disk");
                continue;
            }
            stored.insert(id.to_owned());
            records.push(with_tree(record.header, tree));
        }
        let engine = WorkspaceEngine::restore(
            EngineSnapshot {
                roster,
                cutoffs: meta.cutoffs.clone(),
                blobs: BTreeMap::new(),
                records,
                waiting: Vec::new(),
                equivocations: meta.equivocations.clone(),
                voided_headers: meta.voided_headers.clone(),
            },
            DeleteGuardConfig::default(),
            blobs,
        )
        .map_err(invalid)?;
        Ok(Self {
            root: root.to_owned(),
            engine,
            dirs,
            stored,
            meta,
            highest,
            _lock: lock,
        })
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    #[must_use]
    pub fn engine(&self) -> &WorkspaceEngine {
        &self.engine
    }

    /// When this save arrived here, in milliseconds. Its file is written once.
    #[must_use]
    pub fn received_at(&self, id: &str) -> Option<u64> {
        let path = self.root.join("records").join(format!("{id}.json"));
        let time = fs::metadata(path).ok()?.modified().ok()?;
        let time = time.duration_since(std::time::UNIX_EPOCH).ok()?;
        u64::try_from(time.as_millis()).ok()
    }

    /// The files at `heads` as they were while saves after a member's removal still counted.
    /// `None` if none of `heads` is such a save, or a part of it is missing.
    pub(super) fn tree_before_removal(&self, heads: &[String]) -> io::Result<Option<Tree>> {
        let engine = &self.engine;
        let late = |header: &RecordHeader| {
            let cutoff = engine.cutoffs()?.cutoff_for(&header.author)?;
            let paused = engine.paused_authors().get(&header.author);
            Some(header.seq > cutoff && paused.is_none_or(|proof| header.seq < proof.seq))
        };
        let (removed, mut voided): (BTreeMap<_, _>, BTreeMap<_, _>) = engine
            .voided_headers()
            .into_iter()
            .map(|header| (header_record_id(&header), header))
            .partition(|(_, header)| late(header) == Some(true));
        if heads.iter().all(|head| !removed.contains_key(head)) {
            return Ok(None);
        }
        let mut records = engine.active_records();
        let mut cache = BTreeMap::new();
        for (id, header) in removed {
            let path = self.root.join("records").join(format!("{id}.json"));
            let mut tree = Tree::new();
            let here = path.try_exists()? && {
                let record: StoredRecord = read_json(&path)?;
                (record.dir.is_empty()
                    || read_tree(&self.dirs, &record.dir, "", &mut tree, &mut cache)?)
                    && tree
                        .values()
                        .all(|entry| engine.blobs().contains(&entry.blob))
            };
            if here {
                records.push(with_tree(header, tree));
            } else {
                // It never was in the folder here, but later saves still build on it.
                voided.insert(id, header);
            }
        }
        let snapshot = EngineSnapshot {
            roster: engine.roster().clone(),
            cutoffs: None,
            blobs: BTreeMap::new(),
            records,
            waiting: Vec::new(),
            equivocations: engine.paused_authors().clone(),
            voided_headers: voided,
        };
        let blobs = engine.blobs().clone();
        let guard = DeleteGuardConfig::default();
        let earlier = WorkspaceEngine::restore(snapshot, guard, blobs);
        let tree = earlier.and_then(|mut earlier| {
            let known = heads.iter().all(|head| earlier.record(head).is_some());
            known.then(|| earlier.tree_at_heads(heads)).transpose()
        });
        Ok(tree.unwrap_or_else(|error| {
            tracing::warn!(%error, "could not look at the files before a member was removed");
            None
        }))
    }

    /// Whether no save of this author is waiting to be fetched again.
    #[must_use]
    pub fn is_complete_for(&self, author: &str) -> bool {
        self.highest.get(author).is_none_or(|last| {
            let engine = &self.engine;
            engine.author_seqs().get(author).copied().unwrap_or(0) >= *last
                || engine
                    .cutoffs()
                    .is_some_and(|c| c.cutoff_for(author).is_some())
        })
    }

    /// Change the history. Call `persist` before anyone else can see the result.
    pub fn engine_mut(&mut self) -> &mut WorkspaceEngine {
        &mut self.engine
    }

    /// Write everything new. After an error drop this store and open it again: a signed save
    /// that reached a peer but not this disk would later look like a forged history.
    pub fn persist(&mut self) -> io::Result<()> {
        self.engine.blobs_mut().flush()?;
        let mut fresh: Vec<(String, SaveRecord)> = self
            .engine
            .active()
            .filter(|(id, _)| !self.stored.contains(*id))
            .map(|(id, record)| (id.clone(), record.clone()))
            .collect();
        // An interruption may leave the end of an author's saves out, never a gap.
        fresh.sort_by(|(_, a), (_, b)| (&a.author, a.seq).cmp(&(&b.author, b.seq)));
        let mut listed = Vec::new();
        for (id, record) in fresh {
            let dir = if record.tree.is_empty() {
                String::new()
            } else {
                let files: Vec<_> = record.tree.iter().map(|(p, e)| (p.as_str(), e)).collect();
                write_tree(&self.dirs, &files)?
            };
            listed.push((id, header_of(&record), dir));
        }
        self.engine.blobs().sync()?;
        self.dirs.sync()?;
        for (id, header, dir) in listed {
            write_secret_json(
                &self.root.join("records").join(format!("{id}.json")),
                &StoredRecord { header, dir },
            )?;
            self.stored.insert(id);
            #[cfg(test)]
            super::place::tests_hook::before_place(&self.root);
        }
        let meta = Meta {
            cutoffs: self.engine.cutoffs().cloned(),
            equivocations: self.engine.paused_authors().clone(),
            voided_headers: self
                .engine
                .voided_headers()
                .into_iter()
                .map(|h| (header_record_id(&h), h))
                .collect(),
        };
        if meta != self.meta {
            write_secret_json(&self.root.join("meta.json"), &meta)?;
            self.meta = meta;
        }
        Ok(())
    }
}

fn with_tree(h: RecordHeader, tree: Tree) -> SaveRecord {
    SaveRecord {
        v: h.v,
        algo: h.algo,
        group_id: h.group_id,
        author: h.author,
        author_key: h.author_key,
        agent: h.agent,
        seq: h.seq,
        prev: h.prev,
        parents: h.parents,
        tree_hash: h.tree_hash,
        tree,
        resolved_conflicts: h.resolved_conflicts,
        sig: h.sig,
    }
}

/// `files` are sorted, relative to this folder.
fn write_tree(dirs: &DiskBlobs, files: &[(&str, &FileEntry)]) -> io::Result<String> {
    let mut nodes = BTreeMap::new();
    let mut folders: BTreeMap<&str, Vec<(&str, &FileEntry)>> = BTreeMap::new();
    for (path, entry) in files {
        match path.split_once('/') {
            None => {
                nodes.insert((*path).to_owned(), Node::File((*entry).clone()));
            }
            Some((dir, rest)) => folders.entry(dir).or_default().push((rest, entry)),
        }
    }
    for (name, files) in folders {
        let dir = write_tree(dirs, &files)?;
        nodes.insert(name.to_owned(), Node::Folder { dir });
    }
    let bytes = serde_json::to_vec(&nodes)?;
    let hash = sha256_hex(&bytes);
    dirs.write(&hash, &bytes)?;
    Ok(hash)
}

type Listing = Arc<BTreeMap<String, Node>>;

/// False if a listing is missing or damaged.
fn read_tree(
    dirs: &DiskBlobs,
    hash: &str,
    prefix: &str,
    tree: &mut Tree,
    cache: &mut BTreeMap<String, Listing>,
) -> io::Result<bool> {
    let nodes = match cache.get(hash) {
        Some(nodes) => nodes.clone(),
        None => {
            let Some(bytes) = dirs.read(hash) else {
                return Ok(false);
            };
            let nodes: Listing = Arc::new(serde_json::from_slice(&bytes)?);
            cache.insert(hash.to_owned(), nodes.clone());
            nodes
        }
    };
    for (name, node) in nodes.iter() {
        let path = format!("{prefix}{name}");
        match node {
            Node::File(entry) => {
                tree.insert(path, entry.clone());
            }
            Node::Folder { dir } => {
                if !read_tree(dirs, dir, &format!("{path}/"), tree, cache)? {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}
