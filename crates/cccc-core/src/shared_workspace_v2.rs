//! Shared Workspace v2: pure local deterministic merge kernel and signed save chains.
//!
//! Design goals:
//! - Every save is an Ed25519-signed snapshot record forming a gap-free per-author tamper
//!   chain (`seq`/`prev`) while carrying explicit causal `parents` for multi-agent work.
//! - Given the same verified records, equivocation proofs, roster and workspace cutoffs,
//!   every replica deterministically computes the exact same main tree hash and conflict
//!   list regardless of arrival order.
//! - Non-overlapping edits merge automatically (different files, non-overlapping text hunks,
//!   and executable flags). Overlapping edits, delete/modify, binary edits, file/directory
//!   swaps, and case/NFC-NFD collisions (including parent directory collisions) never write
//!   conflict markers and never lose content: one side enters the main tree by a fixed rule
//!   and the other is preserved as a conflict record.
//! - Deletions are first-class save records guarded against missing directories or anomalous
//!   mass deletions relative to the directory's explicit base version.

pub mod checkout;
mod dag;
pub mod engine;
pub mod guard;
pub mod history;
mod journal;
pub mod merge;
mod merge_structural;
mod place;
pub mod record;
pub mod resolve;
pub mod store;
pub mod types;

#[cfg(test)]
mod bench_tests;
#[cfg(test)]
mod checkout_tests;
#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod random_tests;
#[cfg(test)]
mod regression_tests;
#[cfg(test)]
mod resolve_tests;
#[cfg(test)]
mod tests;

pub use engine::{
    EngineSnapshot, ImportOutcome, MainState, MergeStats, SaveDirOutcome, SaveRequest,
    WorkspaceEngine,
};
pub use guard::{
    DeleteGuardConfig, DeleteGuardReason, SaveDecision, ScanCache, ScanResult, SkipReason,
    SkippedEntry, check_delete_guard, resolve_scanned_executable, scan_dir, scan_hashes,
};
pub use merge::{MAX_TEXT_MERGE_BYTES, MAX_TEXT_MERGE_LINES, MergeOutcome, merge_trees};
pub use record::{
    header_of, header_record_id, record_id, seal_record, verify_header_standalone,
    verify_record_standalone,
};
pub use types::{
    BlobStore, ConflictKind, ConflictRecord, ConflictSide, EntryOrigin, EquivocationProof,
    FileEntry, MERGE_ALGO_V1, RECORD_FORMAT_V1, RecordHeader, SaveRecord, Tree, WorkspaceCutoffs,
    WorkspaceError, canonical_path_key, canonical_segment_key, tree_hash, validate_path,
    validate_tree,
};
