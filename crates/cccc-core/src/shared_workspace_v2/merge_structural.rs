//! Cross-path structural conflict resolution for `MERGE_ALGO_V1`:
//! 1. Directory case / Unicode NFC-NFD spelling unification (merges non-overlapping files and
//!    records `CaseCollision` only when different files land on the same unified path).
//! 2. File vs directory prefix swaps (matched canonically across case/NFC).
//! 3. Full-path case / Unicode NFC-NFD collisions.
use super::merge::{
    PathProvenance, make_conflict, order_sides_with_prov, pick_agreed_origin, singleton_provenance,
    store_provenance, union_sorted,
};
use super::types::{
    ConflictKind, ConflictRecord, ConflictSide, EntryOrigin, Tree, canonical_path_key,
    canonical_segment_key,
};
use std::collections::BTreeMap;

/// Resolve paths that are simultaneously a file and a directory prefix of other files
/// (matching canonically across case/NFC differences so macOS/Windows never collide).
pub(super) fn resolve_file_dir_conflicts(
    base: &Tree,
    tree: &mut Tree,
    origins: &mut BTreeMap<String, EntryOrigin>,
    provenance: &mut BTreeMap<String, PathProvenance>,
    conflicts: &mut Vec<ConflictRecord>,
) {
    // Index canonical path -> exact paths once in O(N log N) so prefix queries are O(log N).
    let mut by_canon: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in tree.keys() {
        by_canon
            .entry(canonical_path_key(path))
            .or_default()
            .push(path.clone());
    }

    let mut candidates: Vec<String> = tree.keys().cloned().collect();
    candidates.sort_by(|a, b| {
        let da = a.bytes().filter(|&c| c == b'/').count();
        let db = b.bytes().filter(|&c| c == b'/').count();
        da.cmp(&db).then_with(|| a.cmp(b))
    });

    for path in candidates {
        let Some(file_entry) = tree.get(&path).cloned() else {
            continue;
        };
        let canon_prefix = format!("{}/", canonical_path_key(&path));
        let children: Vec<String> = by_canon
            .range(canon_prefix.clone()..)
            .take_while(|(k, _)| k.starts_with(&canon_prefix))
            .flat_map(|(_, originals)| originals.iter())
            .filter(|orig| tree.contains_key(orig.as_str()))
            .cloned()
            .collect();
        if children.is_empty() {
            continue;
        }
        let file_origin = origins
            .get(&path)
            .cloned()
            .expect("every tree entry has an origin");

        let rep_child = children
            .iter()
            .min_by(|a, b| {
                let oa = origins.get(*a).map(|o| o.record_id.as_str()).unwrap_or("");
                let ob = origins.get(*b).map(|o| o.record_id.as_str()).unwrap_or("");
                oa.cmp(ob).then_with(|| a.cmp(b))
            })
            .expect("children non-empty")
            .clone();
        let rep_entry = tree
            .get(&rep_child)
            .cloned()
            .expect("rep child exists in tree");
        let rep_origin = origins
            .get(&rep_child)
            .cloned()
            .expect("rep child has origin");

        let file_wins = (file_origin.record_id.as_str(), 0u8, path.as_str())
            <= (rep_origin.record_id.as_str(), 1u8, rep_child.as_str());

        if file_wins {
            let chosen_side = ConflictSide {
                path: path.clone(),
                entry: Some(file_entry),
                origin: file_origin,
            };
            for child_path in children {
                if let Some(child_entry) = tree.remove(&child_path) {
                    let child_origin = origins
                        .remove(&child_path)
                        .expect("removed child had origin");
                    provenance.remove(&child_path);
                    conflicts.push(make_conflict(
                        ConflictKind::FileDirConflict,
                        &path,
                        base.get(&child_path).cloned(),
                        chosen_side.clone(),
                        ConflictSide {
                            path: child_path,
                            entry: Some(child_entry),
                            origin: child_origin,
                        },
                    ));
                }
            }
        } else {
            tree.remove(&path);
            origins.remove(&path);
            provenance.remove(&path);
            conflicts.push(make_conflict(
                ConflictKind::FileDirConflict,
                &path,
                base.get(&path).cloned(),
                ConflictSide {
                    path: rep_child,
                    entry: Some(rep_entry),
                    origin: rep_origin,
                },
                ConflictSide {
                    path: path.clone(),
                    entry: Some(file_entry),
                    origin: file_origin,
                },
            ));
        }
    }
}

/// Unify parent directory spellings that differ only by case or Unicode NFC/NFD
/// (e.g., `Docs/00..19` + `docs/new` -> all 21 files unified under `Docs/`).
///
/// Only files that land on the exact same unified path with different entries produce a
/// `CaseCollision` conflict; non-overlapping files under both directory spellings are kept.
pub(super) fn unify_directory_case_spellings(
    base: &Tree,
    tree: &mut Tree,
    origins: &mut BTreeMap<String, EntryOrigin>,
    provenance: &mut BTreeMap<String, PathProvenance>,
    conflicts: &mut Vec<ConflictRecord>,
) {
    let max_depth = tree
        .keys()
        .map(|p| p.bytes().filter(|&b| b == b'/').count())
        .max()
        .unwrap_or(0);

    for depth in 0..max_depth {
        let mut by_canon_dir: BTreeMap<(String, String), BTreeMap<String, Vec<String>>> =
            BTreeMap::new();
        for path in tree.keys() {
            let segs: Vec<&str> = path.split('/').collect();
            if segs.len() <= depth + 1 {
                continue;
            }
            let parent_canon = segs[..depth]
                .iter()
                .map(|s| canonical_segment_key(s))
                .collect::<Vec<_>>()
                .join("/");
            let seg_canon = canonical_segment_key(segs[depth]);
            let exact_prefix = segs[..=depth].join("/");
            by_canon_dir
                .entry((parent_canon, seg_canon))
                .or_default()
                .entry(exact_prefix)
                .or_default()
                .push(path.clone());
        }

        for (_, variants) in by_canon_dir {
            if variants.len() <= 1 {
                continue;
            }
            // Pick the winning directory spelling deterministically:
            // 1) Most files under that spelling (preserves bulk folder renames),
            // 2) Smallest (min origin.record_id, dir_prefix) to break ties.
            let mut ranked: Vec<(usize, String, String, Vec<String>)> = variants
                .into_iter()
                .map(|(dir_prefix, mut files)| {
                    files.sort();
                    let min_rec = files
                        .iter()
                        .filter_map(|p| origins.get(p).map(|o| o.record_id.as_str()))
                        .min()
                        .unwrap_or("")
                        .to_owned();
                    (files.len(), min_rec, dir_prefix, files)
                })
                .collect();
            ranked.sort_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });

            let winner_dir = ranked[0].2.clone();
            for (_, _, loser_dir, loser_files) in ranked.into_iter().skip(1) {
                let loser_prefix = format!("{loser_dir}/");
                for loser_path in loser_files {
                    let Some(loser_entry) = tree.remove(&loser_path) else {
                        continue;
                    };
                    let loser_origin = origins
                        .remove(&loser_path)
                        .expect("removed loser had origin");
                    let loser_prov = provenance
                        .remove(&loser_path)
                        .unwrap_or_else(|| singleton_provenance(&loser_origin.record_id));
                    let suffix = loser_path
                        .strip_prefix(&loser_prefix)
                        .expect("loser_path starts with loser_prefix");
                    let target_path = format!("{winner_dir}/{suffix}");

                    match tree.get(&target_path).cloned() {
                        None => {
                            // No collision at target path: move file seamlessly into unified dir.
                            tree.insert(target_path.clone(), loser_entry);
                            store_provenance(provenance, &target_path, &loser_origin, loser_prov);
                            origins.insert(target_path, loser_origin);
                        }
                        Some(existing_entry) if existing_entry == loser_entry => {
                            // Identical file already present under winning spelling: deduplicate.
                            let existing_origin = origins
                                .get(&target_path)
                                .expect("existing entry has origin");
                            let existing_prov =
                                provenance.get(&target_path).cloned().unwrap_or_else(|| {
                                    singleton_provenance(&existing_origin.record_id)
                                });
                            let kept = pick_agreed_origin(
                                existing_origin,
                                &loser_origin,
                                None,
                                false,
                                false,
                            );
                            let combined = PathProvenance {
                                blob: union_sorted(&existing_prov.blob, &loser_prov.blob),
                                exec: union_sorted(&existing_prov.exec, &loser_prov.exec),
                            };
                            store_provenance(provenance, &target_path, &kept, combined);
                            origins.insert(target_path, kept);
                        }
                        Some(existing_entry) => {
                            // Different content/mode landed on the same unified path: keep
                            // deterministic winner and preserve the other as CaseCollision.
                            let existing_origin = origins
                                .get(&target_path)
                                .cloned()
                                .expect("existing entry has origin");
                            let existing_prov =
                                provenance.get(&target_path).cloned().unwrap_or_else(|| {
                                    singleton_provenance(&existing_origin.record_id)
                                });
                            let ((chosen, chosen_prov), (other, _)) = order_sides_with_prov(
                                (
                                    ConflictSide {
                                        path: target_path.clone(),
                                        entry: Some(existing_entry),
                                        origin: existing_origin,
                                    },
                                    existing_prov,
                                ),
                                (
                                    ConflictSide {
                                        path: loser_path.clone(),
                                        entry: Some(loser_entry),
                                        origin: loser_origin,
                                    },
                                    loser_prov,
                                ),
                            );
                            let chosen_entry =
                                chosen.entry.clone().expect("case collision side has entry");
                            tree.insert(target_path.clone(), chosen_entry);
                            store_provenance(provenance, &target_path, &chosen.origin, chosen_prov);
                            origins.insert(target_path.clone(), chosen.origin.clone());
                            conflicts.push(make_conflict(
                                ConflictKind::CaseCollision,
                                &target_path,
                                base.get(&target_path)
                                    .or_else(|| base.get(&loser_path))
                                    .cloned(),
                                chosen,
                                other,
                            ));
                        }
                    }
                }
            }
        }
    }
}

/// Resolve full file paths that differ only by pinned Unicode case folding or NFC/NFD.
pub(super) fn resolve_path_case_collisions(
    base: &Tree,
    tree: &mut Tree,
    origins: &mut BTreeMap<String, EntryOrigin>,
    provenance: &mut BTreeMap<String, PathProvenance>,
    conflicts: &mut Vec<ConflictRecord>,
) {
    let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in tree.keys() {
        groups
            .entry(canonical_path_key(path))
            .or_default()
            .push(path.clone());
    }
    for (_, mut paths) in groups {
        if paths.len() <= 1 {
            continue;
        }
        paths.sort_by(|a, b| {
            let oa = origins.get(a).map(|o| o.record_id.as_str()).unwrap_or("");
            let ob = origins.get(b).map(|o| o.record_id.as_str()).unwrap_or("");
            let ea = tree.get(a);
            let eb = tree.get(b);
            oa.cmp(ob).then_with(|| a.cmp(b)).then_with(|| ea.cmp(&eb))
        });
        let winner_path = paths[0].clone();
        let winner_side = ConflictSide {
            path: winner_path.clone(),
            entry: tree.get(&winner_path).cloned(),
            origin: origins
                .get(&winner_path)
                .cloned()
                .expect("winner has origin"),
        };
        for loser_path in paths.into_iter().skip(1) {
            if let Some(loser_entry) = tree.remove(&loser_path) {
                let loser_origin = origins.remove(&loser_path).expect("loser had origin");
                provenance.remove(&loser_path);
                conflicts.push(make_conflict(
                    ConflictKind::CaseCollision,
                    &winner_path,
                    base.get(&loser_path).cloned(),
                    winner_side.clone(),
                    ConflictSide {
                        path: loser_path,
                        entry: Some(loser_entry),
                        origin: loser_origin,
                    },
                ));
            }
        }
    }
}
