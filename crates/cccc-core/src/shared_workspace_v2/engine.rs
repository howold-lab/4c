//! Pure local deterministic workspace state machine, decoupled tamper-chain (`prev`) vs
//! causal DAG (`parents`) indexing, portable equivocation proofs, owner-signed workspace
//! cutoffs, portable signed voided headers (tombstones for ancestor bridging), and snapshot
//! persistence.
use super::dag::{BitSet, ResolvedState};
use super::guard::{
    DeleteGuardConfig, SaveDecision, SkippedEntry, check_delete_guard, scan_dir, scan_tracked,
};
use super::record::{
    SealParams, authenticate_header_base, authenticate_record_base, header_of, seal_record,
    verify_equivocation_proof,
};
use super::types::{
    BlobStore, ConflictRecord, EquivocationProof, RecordHeader, SaveRecord, Tree, WorkspaceCutoffs,
    WorkspaceError, validate_tree,
};
use crate::instance_identity::InstanceIdentity;
use crate::shared_group::Roster;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

/// Public summary of the current deterministic main workspace state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainState {
    /// Sorted `record_id`s of current causal frontier heads.
    pub heads: Vec<String>,
    /// Canonical SHA-256 hex digest of `tree`.
    pub tree_hash: String,
    /// Current merged main tree (never contains conflict markers).
    pub tree: Tree,
    /// Open (unresolved) deterministic conflict records, sorted by `conflict_id`.
    pub conflicts: Vec<ConflictRecord>,
    /// Authors paused due to equivocation (`author -> portable proof`).
    pub paused_authors: BTreeMap<String, EquivocationProof>,
}

/// Result of importing a signed record into the local engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportOutcome {
    /// Record verified, appended to active chain, and DAG updated (may also release buffered records).
    Accepted {
        record_id: String,
        released: Vec<String>,
    },
    /// Identical record was already held (idempotent).
    Duplicate { record_id: String },
    /// Signature and roster checks passed, but predecessor (`prev`) or causal `parents` are missing.
    Waiting { record_id: String },
    /// Author signed two different records for the same `seq`; author is paused and truncated to `seq - 1`.
    Equivocated(Box<EquivocationProof>),
}

/// Parameters for creating a new local signed save record.
///
/// Callers MUST supply `base_heads` — the exact version the working directory was based on —
/// so stale working directories never silently overwrite newer peer or sibling-agent saves.
#[derive(Clone, Debug)]
pub struct SaveRequest {
    pub author: String,
    pub agent: String,
    /// Causal parent heads this working directory was actually based on (empty for initial save).
    pub base_heads: Vec<String>,
    pub tree: Tree,
    pub resolved_conflicts: Vec<String>,
    pub confirm_mass_delete: bool,
}

/// Outcome of saving from a local working directory, including any skipped entries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveDirOutcome {
    pub decision: SaveDecision<SaveRecord>,
    pub skipped: Vec<SkippedEntry>,
}

/// Lightweight counters showing cache effectiveness and incremental merge work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MergeStats {
    pub cache_hits: u64,
    pub three_way_merges: u64,
    pub full_rebuilds: u64,
}

/// Serializable snapshot for pure-local restart / recovery testing.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EngineSnapshot {
    pub roster: Roster,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cutoffs: Option<WorkspaceCutoffs>,
    pub blobs: BTreeMap<String, Vec<u8>>,
    pub records: Vec<SaveRecord>,
    pub waiting: Vec<SaveRecord>,
    pub equivocations: BTreeMap<String, EquivocationProof>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub voided_headers: BTreeMap<String, RecordHeader>,
}

/// Pure local deterministic workspace merge kernel.
#[derive(Clone, Debug)]
pub struct WorkspaceEngine {
    pub(super) roster: Roster,
    pub(super) cutoffs: Option<WorkspaceCutoffs>,
    pub(super) blobs: BlobStore,
    pub(super) guard_config: DeleteGuardConfig,

    pub(super) records: BTreeMap<String, SaveRecord>,
    pub(super) by_author_seq: BTreeMap<(String, u64), String>,
    pub(super) author_heads: BTreeMap<String, (u64, String)>,
    pub(super) waiting: BTreeMap<String, SaveRecord>,
    pub(super) equivocations: BTreeMap<String, EquivocationProof>,
    /// Authentic signed headers of records voided by equivocation or workspace cutoffs.
    /// Preserved and propagated between peers so downstream records bridge cleanly across
    /// voided parents to their nearest active ancestors and late joiners never stall.
    pub(super) voided_headers: BTreeMap<String, RecordHeader>,

    pub(super) id_to_idx: BTreeMap<String, usize>,
    pub(super) idx_to_id: Vec<String>,
    pub(super) ancestors: BTreeMap<String, BitSet>,
    pub(super) heads: Vec<String>,
    pub(super) merge_cache: BTreeMap<Vec<String>, Arc<ResolvedState>>,
    pub(super) historical_conflicts: BTreeMap<String, Arc<Vec<ConflictRecord>>>,
    pub(super) resolved_ids: BTreeSet<String>,
    pub(super) stats: MergeStats,
}

impl WorkspaceEngine {
    /// Create a new local workspace engine bound to a verified shared-group roster.
    pub fn new(roster: Roster) -> Result<Self, WorkspaceError> {
        roster
            .verify()
            .map_err(|e| WorkspaceError::Roster(e.to_string()))?;
        Ok(Self {
            roster,
            cutoffs: None,
            blobs: BlobStore::new(),
            guard_config: DeleteGuardConfig::default(),
            records: BTreeMap::new(),
            by_author_seq: BTreeMap::new(),
            author_heads: BTreeMap::new(),
            waiting: BTreeMap::new(),
            equivocations: BTreeMap::new(),
            voided_headers: BTreeMap::new(),
            id_to_idx: BTreeMap::new(),
            idx_to_id: Vec::new(),
            ancestors: BTreeMap::new(),
            heads: Vec::new(),
            merge_cache: BTreeMap::new(),
            historical_conflicts: BTreeMap::new(),
            resolved_ids: BTreeSet::new(),
            stats: MergeStats::default(),
        })
    }

    pub fn with_guard_config(mut self, config: DeleteGuardConfig) -> Self {
        self.guard_config = config;
        self
    }

    #[must_use]
    pub fn roster(&self) -> &Roster {
        &self.roster
    }

    /// Current causal frontier, without merging.
    #[must_use]
    pub fn heads(&self) -> &[String] {
        &self.heads
    }

    pub(super) fn active(&self) -> impl Iterator<Item = (&String, &SaveRecord)> {
        self.records.iter()
    }

    /// Highest contiguous accepted `seq` per author.
    #[must_use]
    pub fn author_seqs(&self) -> BTreeMap<String, u64> {
        self.author_heads
            .iter()
            .map(|(author, (seq, _))| (author.clone(), *seq))
            .collect()
    }

    /// Whether the history has this save, even if it no longer counts.
    #[must_use]
    pub fn knows(&self, id: &str) -> bool {
        self.records.contains_key(id) || self.voided_headers.contains_key(id)
    }

    /// The latest accepted save per author. Two members with the same number but another id
    /// hold two different histories of that author.
    #[must_use]
    pub fn author_heads(&self) -> &BTreeMap<String, (u64, String)> {
        &self.author_heads
    }

    /// The id of one author's accepted save.
    #[must_use]
    pub fn author_save(&self, author: &str, seq: u64) -> Option<&str> {
        self.by_author_seq
            .get(&(author.to_owned(), seq))
            .map(String::as_str)
    }

    /// One author's accepted records from `from` on, in order.
    pub fn author_records(&self, author: &str, from: u64) -> impl Iterator<Item = &SaveRecord> {
        self.by_author_seq
            .range((author.to_owned(), from)..=(author.to_owned(), u64::MAX))
            .filter_map(|(_, id)| self.records.get(id))
    }

    #[must_use]
    pub fn cutoffs(&self) -> Option<&WorkspaceCutoffs> {
        self.cutoffs.as_ref()
    }

    #[must_use]
    pub fn blobs(&self) -> &BlobStore {
        &self.blobs
    }

    pub fn blobs_mut(&mut self) -> &mut BlobStore {
        &mut self.blobs
    }

    #[must_use]
    pub fn stats(&self) -> MergeStats {
        self.stats
    }

    #[must_use]
    pub fn record(&self, id: &str) -> Option<&SaveRecord> {
        self.records.get(id)
    }

    /// All active verified records in deterministic `(author, seq)` order.
    #[must_use]
    pub fn active_records(&self) -> Vec<SaveRecord> {
        self.by_author_seq
            .values()
            .filter_map(|id| self.records.get(id).cloned())
            .collect()
    }

    /// All records currently waiting on missing predecessors or parents.
    #[must_use]
    pub fn waiting_records(&self) -> Vec<SaveRecord> {
        self.waiting.values().cloned().collect()
    }

    #[must_use]
    pub fn paused_authors(&self) -> &BTreeMap<String, EquivocationProof> {
        &self.equivocations
    }

    /// Portable equivocation proofs suitable for gossiping to other members.
    #[must_use]
    pub fn equivocation_proofs(&self) -> Vec<EquivocationProof> {
        self.equivocations.values().cloned().collect()
    }

    /// Portable signed headers of all records voided by equivocation or workspace cutoffs.
    /// Sync these alongside `equivocation_proofs` and `cutoffs` so late joiners can bridge
    /// downstream records across voided ancestors without stalling.
    #[must_use]
    pub fn voided_headers(&self) -> Vec<RecordHeader> {
        self.voided_headers.values().cloned().collect()
    }

    #[must_use]
    pub fn voided_record_ids(&self) -> BTreeSet<String> {
        self.voided_headers.keys().cloned().collect()
    }

    /// Whether `ancestor_id` is a causal ancestor (via `parents`, bridged through voided headers,
    /// never via `prev`) of `descendant_id`.
    #[must_use]
    pub fn is_causal_ancestor(&self, ancestor_id: &str, descendant_id: &str) -> bool {
        let Some(&anc_idx) = self.id_to_idx.get(ancestor_id) else {
            return false;
        };
        self.ancestors
            .get(descendant_id)
            .is_some_and(|bits| bits.contains(anc_idx))
    }

    /// Return every conflict produced across active multi-parent merges and current heads
    /// (both open and previously resolved).
    pub fn all_produced_conflicts(&mut self) -> Result<Vec<ConflictRecord>, WorkspaceError> {
        let heads = self.heads.clone();
        let resolved = self.resolve_heads(&heads)?;
        let mut by_id: BTreeMap<String, ConflictRecord> = BTreeMap::new();
        for conflicts in self.historical_conflicts.values() {
            for c in conflicts.iter() {
                by_id.entry(c.id.clone()).or_insert_with(|| c.clone());
            }
        }
        for c in resolved.direct_conflicts.iter() {
            by_id.entry(c.id.clone()).or_insert_with(|| c.clone());
        }
        Ok(by_id.into_values().collect())
    }

    /// Compute the deterministic tree for any explicit subset of head IDs (bridging voided IDs).
    pub fn tree_at_heads(&mut self, heads: &[String]) -> Result<Tree, WorkspaceError> {
        let active = self
            .resolve_effective_parents(heads)
            .unwrap_or_else(|| self.minimal_heads_from_ids(heads));
        let state = self.resolve_heads(&active)?;
        Ok((*state.tree).clone())
    }

    /// Update the signed group roster (membership & keys only; chat `removed.final_seq` does
    /// NOT truncate workspace chains — use `apply_workspace_cutoffs` for workspace cutoffs).
    pub fn apply_roster(&mut self, next: Roster) -> Result<(), WorkspaceError> {
        self.roster
            .check_successor(&next)
            .map_err(|e| WorkspaceError::Roster(e.to_string()))?;
        self.roster = next;
        Ok(())
    }

    /// Apply an owner-signed workspace cutoff table (independent from chat `removed.final_seq`).
    /// Truncated records have their signed headers retained in `voided_headers` so downstream
    /// records bridge cleanly to earlier active ancestors regardless of arrival order.
    pub fn apply_workspace_cutoffs(
        &mut self,
        next: WorkspaceCutoffs,
    ) -> Result<(), WorkspaceError> {
        match &self.cutoffs {
            Some(prev) => prev.check_successor(&next, &self.roster)?,
            None => next.verify(&self.roster)?,
        }
        self.cutoffs = Some(next);
        let mut truncated = false;

        let active_drop: Vec<String> = self
            .records
            .iter()
            .filter_map(|(id, rec)| {
                let cutoff = self.cutoffs.as_ref()?.cutoff_for(&rec.author)?;
                (rec.seq > cutoff).then(|| id.clone())
            })
            .collect();
        if !active_drop.is_empty() {
            truncated = true;
            for id in active_drop {
                if let Some(rec) = self.records.remove(&id) {
                    self.voided_headers
                        .entry(id)
                        .or_insert_with(|| header_of(&rec));
                }
            }
        }

        let wait_drop: Vec<String> = self
            .waiting
            .iter()
            .filter_map(|(id, rec)| {
                let cutoff = self.cutoffs.as_ref()?.cutoff_for(&rec.author)?;
                (rec.seq > cutoff).then(|| id.clone())
            })
            .collect();
        for id in wait_drop {
            if let Some(rec) = self.waiting.remove(&id) {
                self.voided_headers
                    .entry(id)
                    .or_insert_with(|| header_of(&rec));
            }
        }

        if truncated {
            self.rebuild_active_dag()?;
        }
        self.drain_waiting()?;
        Ok(())
    }

    /// Import a portable equivocation proof propagated from another member.
    /// Pauses the author, retains both conflicting headers plus any truncated `seq >= proof.seq`
    /// headers in `voided_headers`, and releases waiting downstream records.
    pub fn import_equivocation_proof(
        &mut self,
        proof: EquivocationProof,
    ) -> Result<bool, WorkspaceError> {
        let [id0, id1] = verify_equivocation_proof(&self.roster, &proof)?;
        let mut changed = false;
        if let std::collections::btree_map::Entry::Vacant(e) = self.voided_headers.entry(id0) {
            e.insert(proof.headers[0].clone());
            changed = true;
        }
        if let std::collections::btree_map::Entry::Vacant(e) = self.voided_headers.entry(id1) {
            e.insert(proof.headers[1].clone());
            changed = true;
        }

        let should_update = match self.equivocations.get(&proof.author) {
            None => true,
            Some(existing) => proof.seq < existing.seq,
        };
        if should_update {
            changed = true;
            let cutoff_seq = proof.seq;
            let author = proof.author.clone();
            self.equivocations.insert(author.clone(), proof);
            self.truncate_author_at(&author, cutoff_seq)?;
        }
        if changed {
            self.drain_waiting()?;
        }
        Ok(changed)
    }

    /// Import a portable signed header of a record already proven void by a known equivocation
    /// or owner-signed workspace cutoff. Enables late joiners to bridge downstream records
    /// without receiving full bodies/blobs of voided records.
    pub fn import_voided_header(&mut self, header: RecordHeader) -> Result<bool, WorkspaceError> {
        let id = authenticate_header_base(&self.roster, &header)?;
        let voided_by_equiv = self
            .equivocations
            .get(&header.author)
            .is_some_and(|ev| header.seq >= ev.seq);
        let voided_by_cutoff = self
            .cutoffs
            .as_ref()
            .and_then(|c| c.cutoff_for(&header.author))
            .is_some_and(|final_seq| header.seq > final_seq);
        if !voided_by_equiv && !voided_by_cutoff {
            return Err(WorkspaceError::InvalidProof(
                "header is not voided by any known equivocation or workspace cutoff",
            ));
        }
        if self.voided_headers.contains_key(&id) {
            return Ok(false);
        }
        self.voided_headers.insert(id, header);
        self.drain_waiting()?;
        Ok(true)
    }

    /// Create, sign, guard-check and locally accept a new save record.
    ///
    /// Both `record.parents` and the delete guard baseline use `request.base_heads` (the exact
    /// version this working directory was based on), never silently substituting current heads.
    pub fn create_save(
        &mut self,
        identity: &InstanceIdentity,
        request: SaveRequest,
    ) -> Result<SaveDecision<SaveRecord>, WorkspaceError> {
        if let Some(ev) = self.equivocations.get(&request.author) {
            return Err(WorkspaceError::AuthorPaused {
                author: request.author,
                equivocation_seq: ev.seq,
            });
        }
        validate_tree(&request.tree)?;
        for entry in request.tree.values() {
            if !self.blobs.contains(&entry.blob) {
                return Err(WorkspaceError::MissingBlob(entry.blob.clone()));
            }
        }

        let mut base_heads = request.base_heads;
        base_heads.sort();
        base_heads.dedup();
        let active_base = self.resolve_effective_parents(&base_heads).ok_or_else(|| {
            let missing = base_heads
                .iter()
                .find(|h| !self.records.contains_key(*h) && !self.voided_headers.contains_key(*h))
                .cloned()
                .unwrap_or_default();
            WorkspaceError::UnknownBaseHead(missing)
        })?;
        let baseline = self.resolve_heads(&active_base)?;

        if let Some(reason) = check_delete_guard(
            &baseline.tree,
            &request.tree,
            self.guard_config,
            request.confirm_mass_delete,
        ) {
            return Ok(SaveDecision::NeedsConfirmation(reason));
        }

        let (prev_seq, prev_id) = self
            .author_heads
            .get(&request.author)
            .cloned()
            .unwrap_or_else(|| (0, String::new()));
        let seq = prev_seq
            .checked_add(1)
            .ok_or(WorkspaceError::Malformed("sequence overflow"))?;

        let record = seal_record(
            identity,
            SealParams {
                group_id: &self.roster.group_id,
                author: &request.author,
                agent: &request.agent,
                seq,
                prev: &prev_id,
                parents: base_heads,
                tree: request.tree,
                resolved_conflicts: request.resolved_conflicts,
            },
        )?;
        match self.import_record(record.clone())? {
            ImportOutcome::Accepted { .. } | ImportOutcome::Duplicate { .. } => {
                Ok(SaveDecision::Saved(record))
            }
            ImportOutcome::Equivocated(ev) => Err(WorkspaceError::AuthorPaused {
                author: ev.author,
                equivocation_seq: ev.seq,
            }),
            ImportOutcome::Waiting { .. } => Err(WorkspaceError::Malformed(
                "locally created record unexpectedly waited on missing parents",
            )),
        }
    }

    /// Scan a local directory based on `base_heads` (preserving baseline entries when tracked
    /// files become symlinks, inheriting baseline executable bits on non-Unix, skipping non-UTF-8
    /// paths with explicit reasons, and running delete guards against the base tree).
    #[allow(clippy::too_many_arguments)]
    pub fn create_save_from_dir(
        &mut self,
        identity: &InstanceIdentity,
        author: &str,
        agent: &str,
        base_heads: Vec<String>,
        root: &Path,
        resolved_conflicts: Vec<String>,
        confirm_mass_delete: bool,
    ) -> Result<SaveDirOutcome, WorkspaceError> {
        let mut normalized_base = base_heads;
        normalized_base.sort();
        normalized_base.dedup();
        let active_base = self
            .resolve_effective_parents(&normalized_base)
            .ok_or_else(|| {
                let missing = normalized_base
                    .iter()
                    .find(|h| {
                        !self.records.contains_key(*h) && !self.voided_headers.contains_key(*h)
                    })
                    .cloned()
                    .unwrap_or_default();
                WorkspaceError::UnknownBaseHead(missing)
            })?;
        let baseline = self.resolve_heads(&active_base)?;

        let mut staged_blobs = BlobStore::new();
        let scan = match scan_dir(root, Some(&baseline.tree), &mut staged_blobs)? {
            SaveDecision::NeedsConfirmation(reason) => {
                return Ok(SaveDirOutcome {
                    decision: SaveDecision::NeedsConfirmation(reason),
                    skipped: Vec::new(),
                });
            }
            SaveDecision::Saved(scan) => scan,
        };

        if let Some(reason) = check_delete_guard(
            &baseline.tree,
            &scan.tree,
            self.guard_config,
            confirm_mass_delete,
        ) {
            return Ok(SaveDirOutcome {
                decision: SaveDecision::NeedsConfirmation(reason),
                skipped: scan.skipped,
            });
        }

        self.blobs.extend_from(&staged_blobs);
        let decision = self.create_save(
            identity,
            SaveRequest {
                author: author.to_owned(),
                agent: agent.to_owned(),
                base_heads: normalized_base,
                tree: scan.tree,
                resolved_conflicts,
                confirm_mass_delete: true,
            },
        )?;
        Ok(SaveDirOutcome {
            decision,
            skipped: scan.skipped,
        })
    }

    /// Save a folder that holds exactly the files which are already part of the project.
    pub fn create_save_from_tracked(
        &mut self,
        identity: &InstanceIdentity,
        author: &str,
        base_heads: Vec<String>,
        root: &Path,
    ) -> Result<SaveDecision<SaveRecord>, WorkspaceError> {
        let baseline = self.tree_at_heads(&base_heads)?;
        let mut blobs = BlobStore::new();
        let scan = match scan_tracked(root, &baseline, &mut blobs)? {
            SaveDecision::NeedsConfirmation(reason) => {
                return Ok(SaveDecision::NeedsConfirmation(reason));
            }
            SaveDecision::Saved(scan) => scan,
        };
        self.blobs.extend_from(&blobs);
        self.create_save(
            identity,
            SaveRequest {
                author: author.to_owned(),
                agent: "user".to_owned(),
                base_heads,
                tree: scan.tree,
                resolved_conflicts: Vec::new(),
                confirm_mass_delete: true,
            },
        )
    }

    /// Import a signed record strictly: missing `prev` returns `Err(Gap)` instead of buffering.
    pub fn import_record_strict(
        &mut self,
        record: SaveRecord,
    ) -> Result<ImportOutcome, WorkspaceError> {
        let id = authenticate_record_base(&self.roster, &record)?;
        if let Some(final_seq) = self
            .cutoffs
            .as_ref()
            .and_then(|c| c.cutoff_for(&record.author))
            && record.seq > final_seq
        {
            if let std::collections::btree_map::Entry::Vacant(e) = self.voided_headers.entry(id) {
                e.insert(header_of(&record));
                self.drain_waiting()?;
            }
            return Err(WorkspaceError::RemovedAuthor {
                author: record.author,
                seq: record.seq,
                final_seq,
            });
        }
        self.ensure_record_blobs(&record)?;
        if let Some(ev) = self.check_equivocation(&id, &record)? {
            return Ok(ImportOutcome::Equivocated(Box::new(ev)));
        }
        if self.records.contains_key(&id) {
            return Ok(ImportOutcome::Duplicate { record_id: id });
        }
        let expected_seq = self
            .author_heads
            .get(&record.author)
            .map_or(1, |(seq, _)| seq + 1);
        if record.seq > expected_seq {
            return Err(WorkspaceError::Gap {
                author: record.author,
                seq: record.seq,
                expected: expected_seq,
            });
        }
        self.import_record(record)
    }

    /// Import a signed record (supports out-of-order buffering, idempotent duplicates,
    /// tamper-chain validation, signed tombstone preservation for cutoffs/equivocation, and
    /// causal DAG updates).
    pub fn import_record(&mut self, record: SaveRecord) -> Result<ImportOutcome, WorkspaceError> {
        let id = authenticate_record_base(&self.roster, &record)?;

        if let Some(final_seq) = self
            .cutoffs
            .as_ref()
            .and_then(|c| c.cutoff_for(&record.author))
            && record.seq > final_seq
        {
            if let std::collections::btree_map::Entry::Vacant(e) = self.voided_headers.entry(id) {
                e.insert(header_of(&record));
                self.drain_waiting()?;
            }
            return Err(WorkspaceError::RemovedAuthor {
                author: record.author,
                seq: record.seq,
                final_seq,
            });
        }

        if let Some(ev) = self.check_equivocation(&id, &record)? {
            return Ok(ImportOutcome::Equivocated(Box::new(ev)));
        }
        if self.records.contains_key(&id) || self.waiting.contains_key(&id) {
            return Ok(ImportOutcome::Duplicate { record_id: id });
        }
        self.ensure_record_blobs(&record)?;

        let (head_seq, head_hash) = self
            .author_heads
            .get(&record.author)
            .cloned()
            .unwrap_or_else(|| (0, String::new()));

        if record.seq <= head_seq {
            return Ok(ImportOutcome::Duplicate { record_id: id });
        }
        if record.seq == head_seq + 1 && record.prev != head_hash {
            return Err(WorkspaceError::BrokenChain {
                author: record.author,
                seq: record.seq,
                reason: "prev hash does not match author chain head",
            });
        }

        if record.seq > head_seq + 1 || !self.parents_ready(&record) {
            self.waiting.insert(id.clone(), record);
            return Ok(ImportOutcome::Waiting { record_id: id });
        }

        self.accept_ready_record(id.clone(), record)?;
        let released = self.drain_waiting()?;
        Ok(ImportOutcome::Accepted {
            record_id: id,
            released,
        })
    }

    /// Compute the deterministic main tree and open conflict list for the current active DAG.
    pub fn head_state(&mut self) -> Result<MainState, WorkspaceError> {
        let heads = self.heads.clone();
        let resolved = self.resolve_heads(&heads)?;

        let mut by_id: BTreeMap<String, ConflictRecord> = BTreeMap::new();
        for conflicts in self.historical_conflicts.values() {
            for c in conflicts.iter() {
                if !self.resolved_ids.contains(&c.id) {
                    by_id.entry(c.id.clone()).or_insert_with(|| c.clone());
                }
            }
        }
        for c in resolved.direct_conflicts.iter() {
            if !self.resolved_ids.contains(&c.id) {
                by_id.entry(c.id.clone()).or_insert_with(|| c.clone());
            }
        }
        Ok(MainState {
            heads,
            tree_hash: resolved.tree_hash.clone(),
            tree: (*resolved.tree).clone(),
            conflicts: by_id.into_values().collect(),
            paused_authors: self.equivocations.clone(),
        })
    }

    /// Verify that a saved blob hash is retrievable from the main tree, active history,
    /// or open conflict records.
    pub fn content_is_recoverable(&mut self, blob_hash: &str) -> Result<bool, WorkspaceError> {
        if !self.blobs.contains(blob_hash) {
            return Ok(false);
        }
        let main = self.head_state()?;
        if main.tree.values().any(|e| e.blob == blob_hash) {
            return Ok(true);
        }
        if main.conflicts.iter().any(|c| {
            c.chosen.entry.as_ref().is_some_and(|e| e.blob == blob_hash)
                || c.other.entry.as_ref().is_some_and(|e| e.blob == blob_hash)
                || c.base.as_ref().is_some_and(|e| e.blob == blob_hash)
        }) {
            return Ok(true);
        }
        Ok(self
            .records
            .values()
            .any(|rec| rec.tree.values().any(|e| e.blob == blob_hash)))
    }

    pub(super) fn ensure_record_blobs(&self, record: &SaveRecord) -> Result<(), WorkspaceError> {
        for entry in record.tree.values() {
            if !self.blobs.contains(&entry.blob) {
                return Err(WorkspaceError::MissingBlob(entry.blob.clone()));
            }
        }
        Ok(())
    }

    fn check_equivocation(
        &mut self,
        incoming_id: &str,
        record: &SaveRecord,
    ) -> Result<Option<EquivocationProof>, WorkspaceError> {
        if let Some(existing) = self.equivocations.get(&record.author).cloned() {
            if record.seq >= existing.seq {
                if let std::collections::btree_map::Entry::Vacant(e) =
                    self.voided_headers.entry(incoming_id.to_owned())
                {
                    e.insert(header_of(record));
                    self.drain_waiting()?;
                }
                return Err(WorkspaceError::AuthorPaused {
                    author: record.author.clone(),
                    equivocation_seq: existing.seq,
                });
            }
            if let Some((other_id, other_rec)) =
                self.find_same_author_seq(&record.author, record.seq, incoming_id)
            {
                let proof = build_proof(incoming_id, record, &other_id, &other_rec);
                self.voided_headers
                    .entry(incoming_id.to_owned())
                    .or_insert_with(|| header_of(record));
                self.voided_headers
                    .entry(other_id)
                    .or_insert_with(|| header_of(&other_rec));
                self.equivocations
                    .insert(record.author.clone(), proof.clone());
                self.truncate_author_at(&record.author, record.seq)?;
                self.drain_waiting()?;
                return Ok(Some(proof));
            }
            return Ok(None);
        }

        if let Some((other_id, other_rec)) =
            self.find_same_author_seq(&record.author, record.seq, incoming_id)
        {
            let proof = build_proof(incoming_id, record, &other_id, &other_rec);
            self.voided_headers
                .entry(incoming_id.to_owned())
                .or_insert_with(|| header_of(record));
            self.voided_headers
                .entry(other_id)
                .or_insert_with(|| header_of(&other_rec));
            self.equivocations
                .insert(record.author.clone(), proof.clone());
            self.truncate_author_at(&record.author, record.seq)?;
            self.drain_waiting()?;
            return Ok(Some(proof));
        }
        Ok(None)
    }

    fn find_same_author_seq(
        &self,
        author: &str,
        seq: u64,
        incoming_id: &str,
    ) -> Option<(String, SaveRecord)> {
        if let Some(existing_id) = self.by_author_seq.get(&(author.to_owned(), seq))
            && existing_id != incoming_id
            && let Some(rec) = self.records.get(existing_id)
        {
            return Some((existing_id.clone(), rec.clone()));
        }
        for (wait_id, wait_rec) in &self.waiting {
            if wait_rec.author == author && wait_rec.seq == seq && wait_id != incoming_id {
                return Some((wait_id.clone(), wait_rec.clone()));
            }
        }
        None
    }

    fn truncate_author_at(&mut self, author: &str, cutoff_seq: u64) -> Result<(), WorkspaceError> {
        let mut dropped_active = false;
        let active_drop: Vec<String> = self
            .records
            .iter()
            .filter(|&(_, rec)| rec.author == author && rec.seq >= cutoff_seq)
            .map(|(id, _)| id.clone())
            .collect();
        if !active_drop.is_empty() {
            dropped_active = true;
            for id in active_drop {
                if let Some(rec) = self.records.remove(&id) {
                    self.voided_headers
                        .entry(id)
                        .or_insert_with(|| header_of(&rec));
                }
            }
        }
        let wait_drop: Vec<String> = self
            .waiting
            .iter()
            .filter(|&(_, rec)| rec.author == author && rec.seq >= cutoff_seq)
            .map(|(id, _)| id.clone())
            .collect();
        for id in wait_drop {
            if let Some(rec) = self.waiting.remove(&id) {
                self.voided_headers
                    .entry(id)
                    .or_insert_with(|| header_of(&rec));
            }
        }
        if dropped_active {
            self.rebuild_active_dag()?;
        }
        Ok(())
    }

    pub(super) fn parents_ready(&self, record: &SaveRecord) -> bool {
        self.resolve_effective_parents(&record.parents).is_some()
    }
}

fn build_proof(
    id_a: &str,
    rec_a: &SaveRecord,
    id_b: &str,
    rec_b: &SaveRecord,
) -> EquivocationProof {
    let headers = if id_a <= id_b {
        [header_of(rec_a), header_of(rec_b)]
    } else {
        [header_of(rec_b), header_of(rec_a)]
    };
    EquivocationProof {
        author: rec_a.author.clone(),
        seq: rec_a.seq,
        headers,
    }
}
