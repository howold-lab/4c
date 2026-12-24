//! Core data types, canonical tree hashing, fixed Unicode NFC/case path normalization,
//! signed equivocation proofs, owner-signed workspace cutoffs, and content-addressed blobs.
use crate::instance_identity::InstanceIdentity;
use crate::shared_group::{Roster, sha256_hex, verify};
use icu_normalizer::ComposingNormalizer;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Current signed save-record schema version.
pub const RECORD_FORMAT_V1: u8 = 1;
/// Current deterministic merge algorithm version.
pub const MERGE_ALGO_V1: u32 = 1;

/// One file entry inside a workspace snapshot tree.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    /// Lowercase 64-char SHA-256 hex digest of the raw file bytes.
    pub blob: String,
    /// POSIX executable bit (`+x`), participating in 3-way merges.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub executable: bool,
}

/// Canonical workspace snapshot: normalized relative POSIX paths mapped to entries.
pub type Tree = BTreeMap<String, FileEntry>;

/// Provenance of a file entry or conflict side.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryOrigin {
    pub record_id: String,
    pub author: String,
    pub agent: String,
}

/// Signed header of a workspace save record (excludes the full `tree` payload).
/// Used for lightweight cryptographic signatures, `record_id` hashing, and portable
/// equivocation proofs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordHeader {
    pub v: u8,
    pub algo: u32,
    pub group_id: String,
    pub author: String,
    pub author_key: String,
    pub agent: String,
    pub seq: u64,
    pub prev: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<String>,
    pub tree_hash: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolved_conflicts: Vec<String>,
    #[serde(default)]
    pub sig: String,
}

/// A signed workspace save record: per-author tamper chain (`seq`/`prev`) + causal `parents`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaveRecord {
    pub v: u8,
    pub algo: u32,
    pub group_id: String,
    /// Author handle from the shared-group roster.
    pub author: String,
    /// Author instance raw base64 Ed25519 public key (must match roster member key).
    pub author_key: String,
    /// Writer principal: `"user"` or an agent ID owned by `author`.
    pub agent: String,
    /// 1-based contiguous per-author tamper-chain sequence number.
    pub seq: u64,
    /// `record_id` of this author's previous record; empty for `seq == 1`.
    pub prev: String,
    /// Sorted unique `record_id`s of the causal parent heads this working directory was based on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parents: Vec<String>,
    /// Canonical SHA-256 hex of `tree`.
    pub tree_hash: String,
    /// Complete snapshot tree of this save.
    pub tree: Tree,
    /// Sorted unique `conflict_id`s explicitly resolved by this save.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resolved_conflicts: Vec<String>,
    /// Base64 Ed25519 signature over canonical header bytes (all header fields except `sig`).
    #[serde(default)]
    pub sig: String,
}

/// Classification of deterministic merge conflicts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    TextConflict,
    DeleteModify,
    BinaryConflict,
    FileDirConflict,
    CaseCollision,
    ModeConflict,
}

/// One side of a recorded merge conflict.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConflictSide {
    pub path: String,
    /// `None` when this side deleted the file (e.g. DeleteModify).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<FileEntry>,
    pub origin: EntryOrigin,
}

/// A preserved conflict record; main tree never contains conflict markers.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConflictRecord {
    pub id: String,
    pub kind: ConflictKind,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<FileEntry>,
    pub chosen: ConflictSide,
    pub other: ConflictSide,
}

/// Portable, independently verifiable proof that an author signed two distinct records at
/// the same sequence number. Propagated between members so all replicas deterministically
/// pause the author and void both conflicting record IDs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EquivocationProof {
    pub author: String,
    pub seq: u64,
    /// Conflicting signed headers ordered by `header_record_id` ascending.
    pub headers: [RecordHeader; 2],
}

impl EquivocationProof {
    /// Sorted pair of conflicting `record_id`s proven by this equivocation.
    #[must_use]
    pub fn record_ids(&self) -> [String; 2] {
        [
            super::record::header_record_id(&self.headers[0]),
            super::record::header_record_id(&self.headers[1]),
        ]
    }
}

/// Owner-signed per-author workspace chain cutoffs, independent from chat `removed.final_seq`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkspaceCutoffs {
    pub v: u8,
    pub group_id: String,
    pub owner_key: String,
    pub epoch: u64,
    /// Author handle -> highest accepted workspace record `seq` (0 voids all records of that author).
    pub final_seqs: BTreeMap<String, u64>,
    #[serde(default)]
    pub sig: String,
}

impl WorkspaceCutoffs {
    /// Create an unsigned cutoff table for `roster`.
    #[must_use]
    pub fn create(roster: &Roster, epoch: u64, final_seqs: BTreeMap<String, u64>) -> Self {
        Self {
            v: RECORD_FORMAT_V1,
            group_id: roster.group_id.clone(),
            owner_key: roster.owner_key.clone(),
            epoch,
            final_seqs,
            sig: String::new(),
        }
    }

    #[must_use]
    pub fn signing_material(&self) -> Vec<u8> {
        let payload = serde_json::json!({
            "v": self.v,
            "group_id": self.group_id,
            "owner_key": self.owner_key,
            "epoch": self.epoch,
            "final_seqs": self.final_seqs,
        });
        serde_json::to_vec(&payload).expect("cutoffs JSON always serializes")
    }

    pub fn sign(&mut self, owner_identity: &InstanceIdentity) -> Result<(), WorkspaceError> {
        if owner_identity.public_key_b64 != self.owner_key {
            return Err(WorkspaceError::InvalidCutoffs(
                "only the group owner may sign workspace cutoffs".into(),
            ));
        }
        self.sig = owner_identity
            .sign(&self.signing_material())
            .map_err(|e| WorkspaceError::Io(e.to_string()))?;
        Ok(())
    }

    /// Verify standalone signature and consistency with `roster`.
    pub fn verify(&self, roster: &Roster) -> Result<(), WorkspaceError> {
        if self.v != RECORD_FORMAT_V1 {
            return Err(WorkspaceError::InvalidCutoffs(format!(
                "unsupported cutoffs version {}",
                self.v
            )));
        }
        if self.group_id != roster.group_id || self.owner_key != roster.owner_key {
            return Err(WorkspaceError::InvalidCutoffs(
                "cutoffs belong to another group or owner".into(),
            ));
        }
        if self.epoch == 0 {
            return Err(WorkspaceError::InvalidCutoffs(
                "cutoffs epoch must be >= 1".into(),
            ));
        }
        for author in self.final_seqs.keys() {
            if roster.member(author).is_none() {
                return Err(WorkspaceError::InvalidCutoffs(format!(
                    "cutoff references unknown member {author}"
                )));
            }
            if roster.owner().handle == *author {
                return Err(WorkspaceError::InvalidCutoffs(
                    "cannot set removal cutoff for owner".into(),
                ));
            }
        }
        if !verify(&self.owner_key, &self.sig, &self.signing_material()) {
            return Err(WorkspaceError::InvalidCutoffs(
                "cutoffs signature does not verify against owner key".into(),
            ));
        }
        Ok(())
    }

    /// Ensure `next` strictly advances `epoch` and never lifts or weakens an earlier cutoff.
    pub fn check_successor(&self, next: &Self, roster: &Roster) -> Result<(), WorkspaceError> {
        next.verify(roster)?;
        if next.epoch <= self.epoch {
            return Err(WorkspaceError::InvalidCutoffs(format!(
                "stale cutoffs epoch {} <= {}",
                next.epoch, self.epoch
            )));
        }
        for (author, &prev_final) in &self.final_seqs {
            match next.final_seqs.get(author) {
                Some(&next_final) if next_final <= prev_final => {}
                _ => {
                    return Err(WorkspaceError::InvalidCutoffs(format!(
                        "cutoff for {author} cannot be removed or raised"
                    )));
                }
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn cutoff_for(&self, author: &str) -> Option<u64> {
        self.final_seqs.get(author).copied()
    }
}

/// Errors produced by validation, verification, storage or merge operations.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum WorkspaceError {
    #[error("part of the history is missing here and has to come from another member first")]
    Incomplete,
    #[error("this changed in the meantime")]
    Changed,
    #[error("unsupported record format version {0}")]
    UnsupportedVersion(u8),
    #[error("unsupported merge algorithm version {0}")]
    UnsupportedAlgorithm(u32),
    #[error("record belongs to another group: expected {expected}, got {actual}")]
    WrongGroup { expected: String, actual: String },
    #[error("shared group is dissolved")]
    Dissolved,
    #[error("unknown roster author {0}")]
    UnknownAuthor(String),
    #[error("author key does not match roster entry for {0}")]
    Impersonation(String),
    #[error("author {author} may not write as agent {agent:?}")]
    UnauthorizedAgent { author: String, agent: String },
    #[error("author {author} workspace cutoff reached; seq {seq} exceeds final_seq {final_seq}")]
    RemovedAuthor {
        author: String,
        seq: u64,
        final_seq: u64,
    },
    #[error("author {author} is paused due to equivocation at seq {equivocation_seq}")]
    AuthorPaused {
        author: String,
        equivocation_seq: u64,
    },
    #[error("invalid signature for {author} seq {seq}")]
    BadSignature { author: String, seq: u64 },
    #[error("broken chain for {author} seq {seq}: {reason}")]
    BrokenChain {
        author: String,
        seq: u64,
        reason: &'static str,
    },
    #[error("gap in {author} chain: got seq {seq}, expected {expected}")]
    Gap {
        author: String,
        seq: u64,
        expected: u64,
    },
    #[error("unknown base head record_id {0}")]
    UnknownBaseHead(String),
    #[error("invalid equivocation proof: {0}")]
    InvalidProof(&'static str),
    #[error("invalid workspace cutoffs: {0}")]
    InvalidCutoffs(String),
    #[error("malformed record: {0}")]
    Malformed(&'static str),
    #[error("invalid path {path:?}: {reason}")]
    InvalidPath { path: String, reason: &'static str },
    #[error("invalid tree: {0}")]
    InvalidTree(String),
    #[error("tree hash mismatch: declared {declared}, computed {computed}")]
    TreeHashMismatch { declared: String, computed: String },
    #[error("missing blob {0}")]
    MissingBlob(String),
    #[error("roster update rejected: {0}")]
    Roster(String),
    #[error("io error: {0}")]
    Io(String),
}

/// Pure in-memory content-addressed blob store keyed by SHA-256 hex digest.
///
/// With a disk directory attached, content goes to disk and only what could not be written
/// stays in memory until `flush`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BlobStore {
    blobs: BTreeMap<String, Arc<Vec<u8>>>,
    disk: Option<Arc<super::store::DiskBlobs>>,
}

impl BlobStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub(super) fn on_disk(disk: Arc<super::store::DiskBlobs>) -> Self {
        Self {
            blobs: BTreeMap::new(),
            disk: Some(disk),
        }
    }

    /// Insert raw bytes and return their SHA-256 hex digest.
    pub fn put(&mut self, bytes: impl Into<Vec<u8>>) -> String {
        let data = bytes.into();
        let hash = sha256_hex(&data);
        self.keep(hash.clone(), data);
        hash
    }

    fn keep(&mut self, hash: String, data: Vec<u8>) {
        if self.contains(&hash)
            || self
                .disk
                .as_ref()
                .is_some_and(|disk| disk.write(&hash, &data).is_ok())
        {
            return;
        }
        self.blobs.insert(hash, Arc::new(data));
    }

    /// Write whatever an earlier disk error left in memory.
    pub fn flush(&mut self) -> std::io::Result<()> {
        if let Some(disk) = &self.disk {
            while let Some((hash, data)) = self.blobs.first_key_value() {
                disk.write(hash, data)?;
                self.blobs.pop_first();
            }
        }
        Ok(())
    }

    pub(super) fn sync(&self) -> std::io::Result<()> {
        self.disk.as_ref().map_or(Ok(()), |d| d.sync())
    }

    /// Content that turned out to be damaged and is wanted from another member.
    #[must_use]
    pub fn lost(&self) -> std::collections::BTreeSet<String> {
        self.disk.as_ref().map(|d| d.lost()).unwrap_or_default()
    }

    /// Read content from memory or disk. Damaged content counts as missing.
    #[must_use]
    pub fn load(&self, hash: &str) -> Option<Arc<Vec<u8>>> {
        self.blobs
            .get(hash)
            .cloned()
            .or_else(|| self.disk.as_ref()?.read(hash).map(Arc::new))
    }

    /// Up to `max` bytes from `offset`, and the full size. The receiver checks the digest.
    #[must_use]
    pub fn read_part(&self, hash: &str, offset: u64, max: usize) -> Option<(Vec<u8>, u64)> {
        if let Some(data) = self.blobs.get(hash) {
            let start = usize::try_from(offset).ok()?.min(data.len());
            let end = data.len().min(start.saturating_add(max));
            return Some((data[start..end].to_vec(), data.len() as u64));
        }
        self.disk.as_ref()?.read_part(hash, offset, max)
    }

    /// Insert bytes only if they match the declared digest.
    pub fn put_verified(
        &mut self,
        expected_hash: &str,
        bytes: Vec<u8>,
    ) -> Result<(), WorkspaceError> {
        let actual = sha256_hex(&bytes);
        if actual != expected_hash {
            return Err(WorkspaceError::Malformed(
                "blob content does not match sha256",
            ));
        }
        self.keep(actual, bytes);
        Ok(())
    }

    #[must_use]
    pub fn get(&self, hash: &str) -> Option<&[u8]> {
        self.blobs.get(hash).map(|v| v.as_slice())
    }

    #[must_use]
    pub fn contains(&self, hash: &str) -> bool {
        self.blobs.contains_key(hash) || self.disk.as_ref().is_some_and(|d| d.contains(hash))
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.blobs.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blobs.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.blobs.iter().map(|(k, v)| (k.as_str(), v.as_slice()))
    }

    pub fn extend_from(&mut self, other: &Self) {
        for (hash, bytes) in &other.blobs {
            self.blobs
                .entry(hash.clone())
                .or_insert_with(|| Arc::clone(bytes));
        }
    }
}

/// Check whether `value` is a valid lowercase 64-character SHA-256 hex string.
#[must_use]
pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

/// Fixed v1 canonical case-insensitive & NFC-normalized comparison key for a single path segment.
///
/// Uses pinned `icu_normalizer =2.2.0` (NFC) + pinned `unicase =2.9.0` (Unicode case folding),
/// never Rust stdlib's `str::to_lowercase()`, so behavior stays identical across Rust releases
/// and handles macOS NFD vs Linux/Windows NFC filenames identically.
#[must_use]
pub fn canonical_segment_key(segment: &str) -> String {
    if segment.is_ascii() {
        return segment.to_ascii_lowercase();
    }
    let nfc = ComposingNormalizer::new_nfc();
    let first = nfc.normalize(segment);
    let folded = unicase::UniCase::unicode(first.as_ref()).to_folded_case();
    nfc.normalize(&folded).into_owned()
}

/// Fixed v1 canonical comparison key for a full POSIX relative path.
#[must_use]
pub fn canonical_path_key(path: &str) -> String {
    if path.is_ascii() {
        return path.to_ascii_lowercase();
    }
    path.split('/')
        .map(canonical_segment_key)
        .collect::<Vec<_>>()
        .join("/")
}

/// Validate a canonical relative POSIX workspace path.
pub fn validate_path(path: &str) -> Result<(), WorkspaceError> {
    let invalid = |reason: &'static str| WorkspaceError::InvalidPath {
        path: path.to_owned(),
        reason,
    };
    if path.is_empty() {
        return Err(invalid("empty path"));
    }
    if path.starts_with('/') || path.ends_with('/') {
        return Err(invalid("leading or trailing slash"));
    }
    if path.contains('\\') || path.contains('\0') {
        return Err(invalid("backslash or nul byte"));
    }
    for segment in path.split('/') {
        if segment.is_empty() {
            return Err(invalid("empty path segment"));
        }
        if segment == "." || segment == ".." {
            return Err(invalid("dot segment"));
        }
    }
    Ok(())
}

/// Validate every path, blob hash, file/dir separation, full-path case/NFC uniqueness,
/// and parent-directory case/NFC uniqueness inside a single tree.
pub fn validate_tree(tree: &Tree) -> Result<(), WorkspaceError> {
    let mut canon_dirs_set = BTreeSet::new();
    let mut canon_files: BTreeMap<String, &str> = BTreeMap::new();
    // Map canonical parent dir path -> canonical child dir segment -> exact child dir spelling.
    let mut canon_dirs: BTreeMap<(String, String), &str> = BTreeMap::new();

    for (path, entry) in tree {
        validate_path(path)?;
        if !is_sha256_hex(&entry.blob) {
            return Err(WorkspaceError::InvalidTree(format!(
                "invalid blob hash for {path:?}"
            )));
        }
        let canon = canonical_path_key(path);
        if let Some(prev) = canon_files.insert(canon, path.as_str()) {
            return Err(WorkspaceError::InvalidTree(format!(
                "case/NFC collision inside single tree: {prev:?} vs {path:?}"
            )));
        }

        // Collect all ancestor directory prefixes and check directory-level case/NFC consistency.
        let mut parent_canon = String::new();
        let mut idx = 0;
        while let Some(slash) = path[idx..].find('/') {
            let seg = &path[idx..idx + slash];
            let seg_canon = canonical_segment_key(seg);
            if let Some(&prev_seg) = canon_dirs.get(&(parent_canon.clone(), seg_canon.clone()))
                && prev_seg != seg
            {
                return Err(WorkspaceError::InvalidTree(format!(
                    "parent directory case/NFC collision inside single tree: {prev_seg:?} vs {seg:?}"
                )));
            }
            canon_dirs.insert((parent_canon.clone(), seg_canon.clone()), seg);
            if !parent_canon.is_empty() {
                parent_canon.push('/');
            }
            parent_canon.push_str(&seg_canon);
            canon_dirs_set.insert(parent_canon.clone());
            idx += slash + 1;
        }
    }

    for (canon, path) in &canon_files {
        if canon_dirs_set.contains(canon) {
            return Err(WorkspaceError::InvalidTree(format!(
                "path {path:?} is both a file and a directory"
            )));
        }
    }
    Ok(())
}

/// Compute the canonical SHA-256 hex digest of a workspace tree.
#[must_use]
pub fn tree_hash(tree: &Tree) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"cccc-ws-tree-v1\n");
    for (path, entry) in tree {
        hasher.update(b"F\0");
        hasher.update(path.as_bytes());
        hasher.update(b"\0");
        hasher.update(if entry.executable { b"1" } else { b"0" });
        hasher.update(b"\0");
        hasher.update(entry.blob.as_bytes());
        hasher.update(b"\n");
    }
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Compute a deterministic SHA-256 conflict ID from all canonical conflict fields.
#[must_use]
pub fn conflict_id(
    kind: ConflictKind,
    path: &str,
    base: &Option<FileEntry>,
    chosen: &ConflictSide,
    other: &ConflictSide,
) -> String {
    let payload = serde_json::json!({
        "algo": MERGE_ALGO_V1,
        "kind": kind,
        "path": path,
        "base": base,
        "chosen": chosen,
        "other": other,
    });
    sha256_hex(&serde_json::to_vec(&payload).expect("conflict JSON always serializes"))
}
