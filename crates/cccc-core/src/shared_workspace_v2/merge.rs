//! Deterministic 3-way tree and line-level text merge (algorithm v1).
//!
//! Rules fixed for `MERGE_ALGO_V1`:
//! - Fast path compares `(blob_hash, executable)` without reading file bytes.
//! - Text files (valid UTF-8 without NUL bytes, within fixed byte and line limits) use
//!   `diffy =0.5.2` `merge_bytes` with inputs ordered canonically so merges are independent
//!   of operand order and machine speed.
//! - Overlapping text edits, oversized text edits, delete/modify, binary edits, file/directory
//!   swaps, and case/NFC-NFD collisions (both full-path and parent-directory level) never write
//!   conflict markers into the main tree: one side enters the main tree by a fixed rule and the
//!   other is preserved as a `ConflictRecord`.
//! - Delete/modify always keeps the modified file in the main tree and records the delete
//!   as the other conflict side.
use super::merge_structural::{
    resolve_file_dir_conflicts, resolve_path_case_collisions, unify_directory_case_spellings,
};
use super::types::{
    BlobStore, ConflictKind, ConflictRecord, ConflictSide, EntryOrigin, FileEntry, Tree,
    WorkspaceError, conflict_id, tree_hash,
};
use std::collections::{BTreeMap, BTreeSet};

/// Fixed v1 byte ceiling for line-level 3-way text merge (2 MiB).
/// Files larger than this deterministically fall back to whole-file `TextConflict`
/// so fast and slow machines always produce the exact same main tree hash.
pub const MAX_TEXT_MERGE_BYTES: usize = 2 * 1024 * 1024;
/// Fixed v1 line ceiling for line-level 3-way text merge (50,000 lines).
pub const MAX_TEXT_MERGE_LINES: usize = 50_000;

/// Per-path causal provenance split across its two orthogonal attributes (`blob` and `executable`).
///
/// Each vector is a sorted, deduplicated join-semilattice of record IDs representing active
/// independent edits not yet superseded by a descendant edit on that attribute.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PathProvenance {
    pub blob: Vec<String>,
    pub exec: Vec<String>,
}

/// One branch's snapshot and provenance passed into 3-way tree merge.
pub struct MergeSide<'a> {
    pub tree: &'a Tree,
    pub origins: &'a BTreeMap<String, EntryOrigin>,
    /// Sparse per-path provenance overrides when a path's blob/exec provenance differs from
    /// the singleton `{origins[path].record_id}`.
    pub provenance: Option<&'a BTreeMap<String, PathProvenance>>,
    /// Fallback provenance for deletions introduced by this branch.
    pub tip_origin: &'a EntryOrigin,
}

/// Output of a single deterministic 3-way tree merge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergeOutcome {
    pub tree: Tree,
    pub tree_hash: String,
    pub origins: BTreeMap<String, EntryOrigin>,
    /// Sparse per-path provenance overrides for merged or attribute-divergent paths.
    pub provenance: BTreeMap<String, PathProvenance>,
    pub conflicts: Vec<ConflictRecord>,
}

/// Perform a deterministic, origin-aware 3-way merge of `left` and `right` against `base`.
///
/// Tracking separate join-semilattice provenance sets for `blob` and `executable` ensures:
/// - Orthogonal edits (one side changes content, the other changes executable bit) merge cleanly;
/// - Explicit reverts back to an ancestor value (`true -> false -> true`) are recognized as real
///   edits rather than unchanged state;
/// - Independent identical edits preserve both edit IDs across merges so a third branch reverting
///   only one of them produces a deterministic conflict instead of silently overwriting the other.
///
/// Any newly merged text blobs are written into `blobs`.
pub fn merge_trees(
    base: MergeSide<'_>,
    left: MergeSide<'_>,
    right: MergeSide<'_>,
    blobs: &mut BlobStore,
) -> Result<MergeOutcome, WorkspaceError> {
    let mut paths = BTreeSet::new();
    paths.extend(base.tree.keys().map(String::as_str));
    paths.extend(left.tree.keys().map(String::as_str));
    paths.extend(right.tree.keys().map(String::as_str));

    let mut tree = Tree::new();
    let mut origins = BTreeMap::new();
    let mut provenance = BTreeMap::new();
    let mut conflicts = Vec::new();

    for path in paths {
        let base_e = base.tree.get(path);
        let left_e = left.tree.get(path);
        let right_e = right.tree.get(path);
        let base_origin = base.origins.get(path);
        let left_origin = left.origins.get(path);
        let right_origin = right.origins.get(path);
        let base_prov = side_provenance(&base, path, base_e);
        let left_prov = side_provenance(&left, path, left_e);
        let right_prov = side_provenance(&right, path, right_e);

        // Fast path 1: both sides agree (including both deleted).
        if left_e == right_e {
            if let Some(entry) = left_e {
                tree.insert(path.to_owned(), entry.clone());
                let blob_unchanged_l = base_e.is_some_and(|b| b.blob == entry.blob)
                    && is_subset_sorted(&left_prov.blob, &base_prov.blob);
                let blob_unchanged_r = base_e.is_some_and(|b| b.blob == entry.blob)
                    && is_subset_sorted(&right_prov.blob, &base_prov.blob);
                let exec_unchanged_l = base_e.is_some_and(|b| b.executable == entry.executable)
                    && is_subset_sorted(&left_prov.exec, &base_prov.exec);
                let exec_unchanged_r = base_e.is_some_and(|b| b.executable == entry.executable)
                    && is_subset_sorted(&right_prov.exec, &base_prov.exec);

                let left_unchanged = blob_unchanged_l && exec_unchanged_l;
                let right_unchanged = blob_unchanged_r && exec_unchanged_r;
                let l_orig = left_origin.unwrap_or(left.tip_origin);
                let r_orig = right_origin.unwrap_or(right.tip_origin);
                let origin = pick_agreed_origin(
                    l_orig,
                    r_orig,
                    base_origin,
                    left_unchanged,
                    right_unchanged,
                );
                let merged_prov = PathProvenance {
                    blob: merge_agreed_prov(
                        &left_prov.blob,
                        &right_prov.blob,
                        blob_unchanged_l,
                        blob_unchanged_r,
                    ),
                    exec: merge_agreed_prov(
                        &left_prov.exec,
                        &right_prov.exec,
                        exec_unchanged_l,
                        exec_unchanged_r,
                    ),
                };
                store_provenance(&mut provenance, path, &origin, merged_prov);
                origins.insert(path.to_owned(), origin);
            }
            continue;
        }
        // Fast path 2: only right changed (left matches base in value AND both provenance sets).
        if left_e == base_e && same_path_provenance(left_e, &left_prov, &base_prov) {
            if let Some(entry) = right_e {
                let r_orig = right_origin.unwrap_or(right.tip_origin).clone();
                tree.insert(path.to_owned(), entry.clone());
                store_provenance(&mut provenance, path, &r_orig, right_prov);
                origins.insert(path.to_owned(), r_orig);
            }
            continue;
        }
        // Fast path 3: only left changed (right matches base in value AND both provenance sets).
        if right_e == base_e && same_path_provenance(right_e, &right_prov, &base_prov) {
            if let Some(entry) = left_e {
                let l_orig = left_origin.unwrap_or(left.tip_origin).clone();
                tree.insert(path.to_owned(), entry.clone());
                store_provenance(&mut provenance, path, &l_orig, left_prov);
                origins.insert(path.to_owned(), l_orig);
            }
            continue;
        }

        // Both sides diverged from base and from each other.
        match (left_e, right_e) {
            // Delete/modify: always keep the modified file; record conflict with deleter.
            (Some(mod_entry), None) => {
                let mod_origin = left.origins.get(path).unwrap_or(left.tip_origin).clone();
                tree.insert(path.to_owned(), mod_entry.clone());
                store_provenance(&mut provenance, path, &mod_origin, left_prov);
                origins.insert(path.to_owned(), mod_origin.clone());
                conflicts.push(make_conflict(
                    ConflictKind::DeleteModify,
                    path,
                    base_e.cloned(),
                    ConflictSide {
                        path: path.to_owned(),
                        entry: Some(mod_entry.clone()),
                        origin: mod_origin,
                    },
                    ConflictSide {
                        path: path.to_owned(),
                        entry: None,
                        origin: right.tip_origin.clone(),
                    },
                ));
            }
            (None, Some(mod_entry)) => {
                let mod_origin = right.origins.get(path).unwrap_or(right.tip_origin).clone();
                tree.insert(path.to_owned(), mod_entry.clone());
                store_provenance(&mut provenance, path, &mod_origin, right_prov);
                origins.insert(path.to_owned(), mod_origin.clone());
                conflicts.push(make_conflict(
                    ConflictKind::DeleteModify,
                    path,
                    base_e.cloned(),
                    ConflictSide {
                        path: path.to_owned(),
                        entry: Some(mod_entry.clone()),
                        origin: mod_origin,
                    },
                    ConflictSide {
                        path: path.to_owned(),
                        entry: None,
                        origin: left.tip_origin.clone(),
                    },
                ));
            }
            // Both sides have a file at `path` with different entries.
            (Some(l_entry), Some(r_entry)) => {
                let l_origin = left.origins.get(path).unwrap_or(left.tip_origin).clone();
                let r_origin = right.origins.get(path).unwrap_or(right.tip_origin).clone();
                let (merged_entry, merged_origin, merged_prov, conflict) = merge_file_entries(
                    path,
                    base_e,
                    &base_prov,
                    (l_entry, l_origin, left_prov),
                    (r_entry, r_origin, right_prov),
                    blobs,
                )?;
                tree.insert(path.to_owned(), merged_entry);
                store_provenance(&mut provenance, path, &merged_origin, merged_prov);
                origins.insert(path.to_owned(), merged_origin);
                if let Some(c) = conflict {
                    conflicts.push(c);
                }
            }
            (None, None) => {}
        }
    }

    // Resolve structural conflicts across paths in deterministic order:
    // 1. Unify colliding directory spellings (merging files from both sides under one spelling
    //    and recording conflicts only when two different files land on the exact same path).
    // 2. Resolve file/directory swaps (canonically across case/NFC).
    // 3. Resolve remaining full-path case/NFC collisions.
    unify_directory_case_spellings(
        base.tree,
        &mut tree,
        &mut origins,
        &mut provenance,
        &mut conflicts,
    );
    resolve_file_dir_conflicts(
        base.tree,
        &mut tree,
        &mut origins,
        &mut provenance,
        &mut conflicts,
    );
    resolve_path_case_collisions(
        base.tree,
        &mut tree,
        &mut origins,
        &mut provenance,
        &mut conflicts,
    );

    conflicts.sort_by(|a, b| a.id.cmp(&b.id));
    conflicts.dedup_by(|a, b| a.id == b.id);
    let hash = tree_hash(&tree);
    Ok(MergeOutcome {
        tree,
        tree_hash: hash,
        origins,
        provenance,
        conflicts,
    })
}

fn merge_file_entries(
    path: &str,
    base_e: Option<&FileEntry>,
    base_prov: &PathProvenance,
    left: (&FileEntry, EntryOrigin, PathProvenance),
    right: (&FileEntry, EntryOrigin, PathProvenance),
    blobs: &mut BlobStore,
) -> Result<
    (
        FileEntry,
        EntryOrigin,
        PathProvenance,
        Option<ConflictRecord>,
    ),
    WorkspaceError,
> {
    let (l_entry, l_origin, l_prov) = left;
    let (r_entry, r_origin, r_prov) = right;

    // Order the two sides canonically up front so both content and mode resolution are
    // strictly symmetric with respect to operand order.
    let ((first, first_prov), (second, second_prov)) = order_sides_with_prov(
        (
            ConflictSide {
                path: path.to_owned(),
                entry: Some(l_entry.clone()),
                origin: l_origin,
            },
            l_prov,
        ),
        (
            ConflictSide {
                path: path.to_owned(),
                entry: Some(r_entry.clone()),
                origin: r_origin,
            },
            r_prov,
        ),
    );
    let first_entry = first.entry.as_ref().expect("entry present");
    let second_entry = second.entry.as_ref().expect("entry present");

    // Step 1: Provenance-aware 3-way merge of the executable bit.
    let first_exec_unchanged = base_e.is_some_and(|b| b.executable == first_entry.executable)
        && is_subset_sorted(&first_prov.exec, &base_prov.exec);
    let second_exec_unchanged = base_e.is_some_and(|b| b.executable == second_entry.executable)
        && is_subset_sorted(&second_prov.exec, &base_prov.exec);

    let (merged_exec, merged_exec_prov, mode_conflict) =
        if first_entry.executable == second_entry.executable {
            (
                first_entry.executable,
                merge_agreed_prov(
                    &first_prov.exec,
                    &second_prov.exec,
                    first_exec_unchanged,
                    second_exec_unchanged,
                ),
                false,
            )
        } else if first_exec_unchanged {
            (second_entry.executable, second_prov.exec.clone(), false)
        } else if second_exec_unchanged {
            (first_entry.executable, first_prov.exec.clone(), false)
        } else {
            (first_entry.executable, first_prov.exec.clone(), true)
        };

    // Step 2: Provenance-aware 3-way merge of file content (`blob`).
    let first_blob_unchanged = base_e.is_some_and(|b| b.blob == first_entry.blob)
        && is_subset_sorted(&first_prov.blob, &base_prov.blob);
    let second_blob_unchanged = base_e.is_some_and(|b| b.blob == second_entry.blob)
        && is_subset_sorted(&second_prov.blob, &base_prov.blob);

    if first_entry.blob == second_entry.blob {
        let merged_blob_prov = merge_agreed_prov(
            &first_prov.blob,
            &second_prov.blob,
            first_blob_unchanged,
            second_blob_unchanged,
        );
        let chosen_entry = FileEntry {
            blob: first_entry.blob.clone(),
            executable: merged_exec,
        };
        let chosen_origin = first.origin.clone();
        let conflict = mode_conflict.then(|| {
            make_conflict(
                ConflictKind::ModeConflict,
                path,
                base_e.cloned(),
                first,
                second,
            )
        });
        return Ok((
            chosen_entry,
            chosen_origin,
            PathProvenance {
                blob: merged_blob_prov,
                exec: merged_exec_prov,
            },
            conflict,
        ));
    }

    // Orthogonal case: only one side modified `blob`; the other side kept the exact base blob
    // AND base blob provenance (e.g. it only toggled `executable`).
    if first_blob_unchanged {
        let chosen_entry = FileEntry {
            blob: second_entry.blob.clone(),
            executable: merged_exec,
        };
        let chosen_origin = second.origin.clone();
        let conflict = mode_conflict.then(|| {
            make_conflict(
                ConflictKind::ModeConflict,
                path,
                base_e.cloned(),
                first,
                second,
            )
        });
        return Ok((
            chosen_entry,
            chosen_origin,
            PathProvenance {
                blob: second_prov.blob,
                exec: merged_exec_prov,
            },
            conflict,
        ));
    }
    if second_blob_unchanged {
        let chosen_entry = FileEntry {
            blob: first_entry.blob.clone(),
            executable: merged_exec,
        };
        let chosen_origin = first.origin.clone();
        let conflict = mode_conflict.then(|| {
            make_conflict(
                ConflictKind::ModeConflict,
                path,
                base_e.cloned(),
                first,
                second,
            )
        });
        return Ok((
            chosen_entry,
            chosen_origin,
            PathProvenance {
                blob: first_prov.blob,
                exec: merged_exec_prov,
            },
            conflict,
        ));
    }

    // Both sides independently edited content (including an explicit revert back to `base.blob`).
    let base_bytes = match base_e {
        Some(b) => blobs
            .load(&b.blob)
            .ok_or_else(|| WorkspaceError::MissingBlob(b.blob.clone()))?
            .to_vec(),
        None => Vec::new(),
    };
    let first_bytes = blobs
        .load(&first_entry.blob)
        .ok_or_else(|| WorkspaceError::MissingBlob(first_entry.blob.clone()))?
        .to_vec();
    let second_bytes = blobs
        .load(&second_entry.blob)
        .ok_or_else(|| WorkspaceError::MissingBlob(second_entry.blob.clone()))?
        .to_vec();

    // If one side explicitly reverted its content back to `base` (different provenance, same blob)
    // while the other side concurrently edited content, treat it as a whole-file conflict so
    // the revert is never silently swallowed by diffy seeing `base == first`.
    if let Some(b) = base_e
        && (first_entry.blob == b.blob || second_entry.blob == b.blob)
    {
        let kind = if is_text(&base_bytes) && is_text(&first_bytes) && is_text(&second_bytes) {
            ConflictKind::TextConflict
        } else {
            ConflictKind::BinaryConflict
        };
        let chosen_entry = first_entry.clone();
        let chosen_origin = first.origin.clone();
        let conflict = make_conflict(kind, path, base_e.cloned(), first, second);
        return Ok((chosen_entry, chosen_origin, first_prov, Some(conflict)));
    }

    if !is_text(&base_bytes) || !is_text(&first_bytes) || !is_text(&second_bytes) {
        let chosen_entry = first_entry.clone();
        let chosen_origin = first.origin.clone();
        let conflict = make_conflict(
            ConflictKind::BinaryConflict,
            path,
            base_e.cloned(),
            first,
            second,
        );
        return Ok((chosen_entry, chosen_origin, first_prov, Some(conflict)));
    }

    if exceeds_text_merge_limit(&base_bytes)
        || exceeds_text_merge_limit(&first_bytes)
        || exceeds_text_merge_limit(&second_bytes)
    {
        let chosen_entry = first_entry.clone();
        let chosen_origin = first.origin.clone();
        let conflict = make_conflict(
            ConflictKind::TextConflict,
            path,
            base_e.cloned(),
            first,
            second,
        );
        return Ok((chosen_entry, chosen_origin, first_prov, Some(conflict)));
    }

    match diffy::merge_bytes(&base_bytes, &first_bytes, &second_bytes) {
        Ok(merged_bytes) => {
            let blob = blobs.put(merged_bytes);
            let combined_blob_prov = union_sorted(&first_prov.blob, &second_prov.blob);
            let chosen_entry = FileEntry {
                blob,
                executable: merged_exec,
            };
            let chosen_origin = first.origin.clone();
            let conflict = mode_conflict.then(|| {
                make_conflict(
                    ConflictKind::ModeConflict,
                    path,
                    base_e.cloned(),
                    first,
                    second,
                )
            });
            Ok((
                chosen_entry,
                chosen_origin,
                PathProvenance {
                    blob: combined_blob_prov,
                    exec: merged_exec_prov,
                },
                conflict,
            ))
        }
        Err(_) => {
            let chosen_entry = first_entry.clone();
            let chosen_origin = first.origin.clone();
            let conflict = make_conflict(
                ConflictKind::TextConflict,
                path,
                base_e.cloned(),
                first,
                second,
            );
            Ok((chosen_entry, chosen_origin, first_prov, Some(conflict)))
        }
    }
}

/// Fixed v1 text/binary classifier: valid UTF-8 with no NUL byte is text.
#[must_use]
pub fn is_text(bytes: &[u8]) -> bool {
    !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok()
}

/// Fixed v1 size/line guard: deterministic across all CPU speeds and memory sizes.
#[must_use]
pub fn exceeds_text_merge_limit(bytes: &[u8]) -> bool {
    if bytes.len() > MAX_TEXT_MERGE_BYTES {
        return true;
    }
    count_lines(bytes) > MAX_TEXT_MERGE_LINES
}

fn count_lines(bytes: &[u8]) -> usize {
    if bytes.is_empty() {
        return 0;
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    if bytes.ends_with(b"\n") {
        newlines
    } else {
        newlines + 1
    }
}

fn side_sort_key(side: &ConflictSide) -> (&str, &str, Option<&FileEntry>) {
    (
        side.origin.record_id.as_str(),
        side.path.as_str(),
        side.entry.as_ref(),
    )
}

pub(super) fn order_sides_with_prov(
    a: (ConflictSide, PathProvenance),
    b: (ConflictSide, PathProvenance),
) -> (
    (ConflictSide, PathProvenance),
    (ConflictSide, PathProvenance),
) {
    if side_sort_key(&a.0) <= side_sort_key(&b.0) {
        (a, b)
    } else {
        (b, a)
    }
}

pub(super) fn singleton_provenance(record_id: &str) -> PathProvenance {
    PathProvenance {
        blob: vec![record_id.to_owned()],
        exec: vec![record_id.to_owned()],
    }
}

fn side_provenance(side: &MergeSide<'_>, path: &str, entry: Option<&FileEntry>) -> PathProvenance {
    if entry.is_none() {
        return PathProvenance::default();
    }
    if let Some(prov) = side.provenance.and_then(|map| map.get(path)) {
        return prov.clone();
    }
    singleton_provenance(&side.origins.get(path).unwrap_or(side.tip_origin).record_id)
}

fn is_subset_sorted(sub: &[String], sup: &[String]) -> bool {
    sub.iter().all(|id| sup.binary_search(id).is_ok())
}

pub(super) fn union_sorted(a: &[String], b: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(a.len() + b.len());
    out.extend(a.iter().cloned());
    out.extend(b.iter().cloned());
    out.sort();
    out.dedup();
    out
}

fn merge_agreed_prov(
    left: &[String],
    right: &[String],
    left_unchanged: bool,
    right_unchanged: bool,
) -> Vec<String> {
    if left_unchanged && !right_unchanged {
        right.to_vec()
    } else if right_unchanged && !left_unchanged {
        left.to_vec()
    } else {
        union_sorted(left, right)
    }
}

pub(super) fn store_provenance(
    provenance: &mut BTreeMap<String, PathProvenance>,
    path: &str,
    origin: &EntryOrigin,
    prov: PathProvenance,
) {
    let is_default = prov.blob.len() == 1
        && prov.blob[0] == origin.record_id
        && prov.exec.len() == 1
        && prov.exec[0] == origin.record_id;
    if is_default {
        provenance.remove(path);
    } else if !prov.blob.is_empty() || !prov.exec.is_empty() {
        provenance.insert(path.to_owned(), prov);
    }
}

fn same_path_provenance(
    entry: Option<&FileEntry>,
    side_prov: &PathProvenance,
    base_prov: &PathProvenance,
) -> bool {
    entry.is_none()
        || (is_subset_sorted(&side_prov.blob, &base_prov.blob)
            && is_subset_sorted(&side_prov.exec, &base_prov.exec))
}

pub(super) fn pick_agreed_origin(
    left: &EntryOrigin,
    right: &EntryOrigin,
    base: Option<&EntryOrigin>,
    left_unchanged: bool,
    right_unchanged: bool,
) -> EntryOrigin {
    // If one side kept the unchanged base provenance while the other actively wrote/reverted
    // back to the same value, preserve the active edit's provenance so later merges do not
    // mistake it for untouched base state.
    if left_unchanged && !right_unchanged {
        return right.clone();
    }
    if right_unchanged && !left_unchanged {
        return left.clone();
    }
    if Some(left) == base && Some(right) != base {
        return right.clone();
    }
    if Some(right) == base && Some(left) != base {
        return left.clone();
    }
    if left <= right {
        left.clone()
    } else {
        right.clone()
    }
}

pub(super) fn make_conflict(
    kind: ConflictKind,
    path: &str,
    base: Option<FileEntry>,
    chosen: ConflictSide,
    other: ConflictSide,
) -> ConflictRecord {
    let id = conflict_id(kind, path, &base, &chosen, &other);
    ConflictRecord {
        id,
        kind,
        path: path.to_owned(),
        base,
        chosen,
        other,
    }
}
