//! Fully deterministic, seed-reproducible randomized convergence, stale-workdir, multi-agent,
//! equivocation, cutoff, voided-successor late-joiner, folder case-rename, exec-bit flip, and
//! no-silent-overwrite attribution tests for Shared Workspace v2.
//!
//! Member Ed25519 keys are derived deterministically from `seed` so any failure is 100%
//! bit-for-bit reproducible via `CCCC_WS_SEED=<seed>`.
use super::*;
use crate::instance_identity::InstanceIdentity;
use crate::shared_group::Roster;
use std::collections::{BTreeMap, BTreeSet};

/// Deterministic SplitMix64 PRNG (zero extra dependencies, identical across platforms).
#[derive(Clone, Debug)]
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn next_seed_bytes(&mut self) -> [u8; 32] {
        let mut bytes = [0u8; 32];
        for chunk in bytes.chunks_exact_mut(8) {
            chunk.copy_from_slice(&self.next_u64().to_le_bytes());
        }
        bytes
    }

    fn range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            return 0;
        }
        (self.next_u64() as usize) % upper
    }

    fn chance(&mut self, num: usize, den: usize) -> bool {
        self.range(den) < num
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.range(i + 1);
            items.swap(i, j);
        }
    }
}

struct AgentWorkdir {
    agent: String,
    /// Exact version heads this agent's working directory was last synced to (often stale!).
    base_heads: Vec<String>,
    tree: Tree,
    blobs: BlobStore,
}

struct Replica {
    handle: String,
    identity: InstanceIdentity,
    engine: WorkspaceEngine,
    agents: Vec<AgentWorkdir>,
    partition: usize,
}

/// Metadata tracked per saved edit so we can assert no edit vanishes silently.
struct TrackedEdit {
    record_id: String,
    path: String,
    entry: FileEntry,
    line_marker: Option<String>,
}

fn setup_replicas(rng: &mut Rng, count: usize) -> (Roster, Vec<Replica>) {
    let names = ["alice", "bob", "charlie", "dave", "erin"];
    let mut handles = Vec::new();
    let mut ids = Vec::new();
    for &name in names.iter().take(count) {
        let id = InstanceIdentity::from_seed_bytes(rng.next_seed_bytes()).expect("seeded id");
        handles.push(name.to_owned());
        ids.push(id);
    }

    let mut roster = Roster::create("g_rand", &ids[0].public_key_b64, &handles[0], "d");
    for i in 1..count {
        roster
            .admit(&ids[i].public_key_b64, &handles[i])
            .expect("admit");
    }
    roster.sign(&ids[0]).expect("sign roster");

    let guard = DeleteGuardConfig {
        min_files_for_ratio: 10,
        max_delete_ratio_percent: 80,
        max_delete_count: 100,
    };

    let replicas = handles
        .into_iter()
        .zip(ids)
        .enumerate()
        .map(|(idx, (handle, identity))| {
            let agent_names = if idx == 0 {
                vec!["lead".to_owned(), "helper".to_owned()]
            } else {
                vec![format!("{handle}-dev"), format!("{handle}-qa")]
            };
            let agents = agent_names
                .into_iter()
                .map(|agent| AgentWorkdir {
                    agent,
                    base_heads: Vec::new(),
                    tree: Tree::new(),
                    blobs: BlobStore::new(),
                })
                .collect();
            let engine = WorkspaceEngine::new(roster.clone())
                .expect("engine")
                .with_guard_config(guard);
            Replica {
                handle,
                identity,
                engine,
                agents,
                partition: 0,
            }
        })
        .collect();
    (roster, replicas)
}

fn run_random_scenario(seed: u64, replica_count: usize, rounds: usize, inject_faults: bool) {
    let mut rng = Rng::new(seed);
    let (roster, mut replicas) = setup_replicas(&mut rng, replica_count);
    let mut in_flight: Vec<(usize, SaveRecord, BlobStore)> = Vec::new();
    let mut proof_flight: Vec<(usize, EquivocationProof)> = Vec::new();
    let mut all_records: Vec<(SaveRecord, BlobStore)> = Vec::new();
    let mut tracked_edits: Vec<TrackedEdit> = Vec::new();
    let mut active_cutoffs: Option<WorkspaceCutoffs> = None;

    let normal_paths = [
        "alpha.txt",
        "beta.txt",
        "gamma.txt",
        "src/main.rs",
        "src/util.rs",
        "bin/data.bin",
        "scripts/run.sh",
    ];
    let swap_file = "node";
    let swap_children = ["node/one.txt", "node/two.txt"];
    let nfc_pair = ["caf\u{00e9}.txt", "cafe\u{0301}.txt"];

    // Seed initial base on replica 0, including a multi-file `docs/` folder for case-rename tests.
    {
        let mut init_tree = Tree::new();
        for &p in &normal_paths[..4] {
            let bytes = format!("top-{p}\nmid1-{p}\nmid2-{p}\nmid3-{p}\nbot-{p}\n");
            let blob = replicas[0].engine.blobs_mut().put(bytes.into_bytes());
            init_tree.insert(
                p.to_owned(),
                FileEntry {
                    blob,
                    executable: false,
                },
            );
        }
        for i in 0..3 {
            let p = format!("docs/f{i}.txt");
            let blob = replicas[0]
                .engine
                .blobs_mut()
                .put(format!("doc-{i}\n").into_bytes());
            init_tree.insert(
                p,
                FileEntry {
                    blob,
                    executable: false,
                },
            );
        }
        let script_blob = replicas[0]
            .engine
            .blobs_mut()
            .put(b"#!/bin/sh\necho init\n".to_vec());
        init_tree.insert(
            "scripts/run.sh".into(),
            FileEntry {
                blob: script_blob,
                executable: true,
            },
        );

        let id0 = replicas[0].identity.clone();
        let author0 = replicas[0].handle.clone();
        let agent0 = replicas[0].agents[0].agent.clone();
        let rec = match replicas[0]
            .engine
            .create_save(
                &id0,
                SaveRequest {
                    author: author0,
                    agent: agent0,
                    base_heads: vec![],
                    tree: init_tree,
                    resolved_conflicts: vec![],
                    confirm_mass_delete: true,
                },
            )
            .expect("seed save")
        {
            SaveDecision::Saved(r) => r,
            SaveDecision::NeedsConfirmation(_) => panic!("seed={seed}: unexpected guard"),
        };
        let blobs = replicas[0].engine.blobs().clone();
        all_records.push((rec.clone(), blobs.clone()));
        for (target, replica) in replicas.iter_mut().enumerate().take(replica_count) {
            if target > 0 {
                replica.engine.blobs_mut().extend_from(&blobs);
                replica
                    .engine
                    .import_record(rec.clone())
                    .expect("seed import");
            }
            let st = replica.engine.head_state().expect("init state");
            for ag in &mut replica.agents {
                ag.base_heads = st.heads.clone();
                ag.tree = st.tree.clone();
                ag.blobs.extend_from(&blobs);
            }
        }
    }

    let equivocating_member = if inject_faults && replica_count >= 4 {
        Some(replica_count - 1)
    } else {
        None
    };
    let cutoff_member = if inject_faults && replica_count >= 4 {
        Some(replica_count - 2)
    } else {
        None
    };
    let mut did_equivocate = false;
    let mut did_cutoff = false;
    let mut cutoff_epoch = 0u64;

    for round in 0..rounds {
        if round % 7 == 0 {
            let groups = if rng.chance(2, 3) { 2 } else { 1 };
            for r in &mut replicas {
                r.partition = rng.range(groups);
            }
        }

        // Inject a double-signed record at seq 1 AFTER `equivocating_member` has already written
        // seq >= 2 (creating voided successors that peers may have built on top of!).
        if let Some(bad_idx) = equivocating_member
            && !did_equivocate
            && round >= rounds / 2
        {
            let bad_handle = replicas[bad_idx].handle.clone();
            let bad_recs: Vec<SaveRecord> = replicas[bad_idx]
                .engine
                .active_records()
                .into_iter()
                .filter(|r| r.author == bad_handle)
                .collect();
            if bad_recs.len() >= 2
                && let Some(orig) = bad_recs.into_iter().find(|r| r.seq == 1)
            {
                did_equivocate = true;
                let mut evil_tree = orig.tree.clone();
                let evil_blob = replicas[bad_idx]
                    .engine
                    .blobs_mut()
                    .put(format!("evil-fork-{seed}\n").into_bytes());
                evil_tree.insert(
                    "evil_fork.txt".into(),
                    FileEntry {
                        blob: evil_blob,
                        executable: false,
                    },
                );
                let evil_rec = seal_record(
                    &replicas[bad_idx].identity,
                    record::SealParams {
                        group_id: "g_rand",
                        author: &bad_handle,
                        agent: &replicas[bad_idx].agents[0].agent,
                        seq: orig.seq,
                        prev: &orig.prev,
                        parents: orig.parents.clone(),
                        tree: evil_tree,
                        resolved_conflicts: vec![],
                    },
                )
                .expect("seal evil");
                let blobs = replicas[bad_idx].engine.blobs().clone();
                all_records.push((evil_rec.clone(), blobs.clone()));
                if let Ok(ImportOutcome::Equivocated(proof)) =
                    replicas[bad_idx].engine.import_record(evil_rec.clone())
                {
                    for t in 0..replica_count {
                        if t != bad_idx {
                            in_flight.push((t, evil_rec.clone(), blobs.clone()));
                            if rng.chance(1, 2) {
                                proof_flight.push((t, (*proof).clone()));
                            }
                        }
                    }
                }
            }
        }

        // Inject an owner-signed workspace cutoff for `cutoff_member` after it has seq >= 2.
        if let Some(cut_idx) = cutoff_member
            && !did_cutoff
            && round >= (rounds * 2) / 3
        {
            let cut_handle = replicas[cut_idx].handle.clone();
            let max_seq = replicas[cut_idx]
                .engine
                .active_records()
                .iter()
                .filter(|r| r.author == cut_handle)
                .map(|r| r.seq)
                .max()
                .unwrap_or(0);
            if max_seq >= 2 {
                did_cutoff = true;
                cutoff_epoch += 1;
                let mut finals = BTreeMap::new();
                finals.insert(cut_handle, 1);
                let mut cutoffs =
                    WorkspaceCutoffs::create(replicas[0].engine.roster(), cutoff_epoch, finals);
                cutoffs.sign(&replicas[0].identity).expect("sign cutoffs");
                replicas[0]
                    .engine
                    .apply_workspace_cutoffs(cutoffs.clone())
                    .expect("owner apply cutoffs");
                active_cutoffs = Some(cutoffs);
            }
        }

        let actor_idx = rng.range(replica_count);
        let handle = replicas[actor_idx].handle.clone();
        if replicas[actor_idx]
            .engine
            .paused_authors()
            .contains_key(&handle)
        {
            continue;
        }
        let agent_idx = rng.range(replicas[actor_idx].agents.len());

        // Only refresh this agent's working directory ~35% of the time; ~65% happen on STALE heads.
        if rng.chance(35, 100) {
            let st = replicas[actor_idx].engine.head_state().expect("head");
            let blobs = replicas[actor_idx].engine.blobs().clone();
            let ag = &mut replicas[actor_idx].agents[agent_idx];
            ag.base_heads = st.heads;
            ag.tree = st.tree;
            ag.blobs.extend_from(&blobs);
        }

        let mut next_tree = replicas[actor_idx].agents[agent_idx].tree.clone();
        let base_heads = replicas[actor_idx].agents[agent_idx].base_heads.clone();
        let mut pending_markers: Vec<(String, Option<String>)> = Vec::new();
        let ops = 1 + rng.range(2);

        for op_i in 0..ops {
            match rng.range(10) {
                0..=2 => {
                    let path = normal_paths[rng.range(5)];
                    let mut lines: Vec<String> = next_tree
                        .get(path)
                        .and_then(|e| replicas[actor_idx].agents[agent_idx].blobs.get(&e.blob))
                        .and_then(|b| std::str::from_utf8(b).ok())
                        .map(|s| s.lines().map(ToOwned::to_owned).collect())
                        .unwrap_or_else(|| {
                            vec![
                                format!("top-{path}"),
                                format!("mid1-{path}"),
                                format!("mid2-{path}"),
                                format!("mid3-{path}"),
                                format!("bot-{path}"),
                            ]
                        });
                    if lines.len() < 5 {
                        lines.resize(5, "pad".to_owned());
                    }
                    let line_idx = match rng.range(3) {
                        0 => 0,
                        1 => 2,
                        _ => lines.len() - 1,
                    };
                    let marker = format!("r{round}-m{actor_idx}-g{agent_idx}-o{op_i}");
                    lines[line_idx] = marker.clone();
                    let mut text = lines.join("\n");
                    text.push('\n');
                    let exec = next_tree.get(path).is_some_and(|e| e.executable);
                    let bytes = text.into_bytes();
                    let blob = replicas[actor_idx].engine.blobs_mut().put(bytes.clone());
                    let _ = replicas[actor_idx].agents[agent_idx].blobs.put(bytes);
                    next_tree.insert(
                        path.to_owned(),
                        FileEntry {
                            blob,
                            executable: exec,
                        },
                    );
                    pending_markers.push((path.to_owned(), Some(marker)));
                }
                // Frequent executable bit toggling (back and forth) on scripts/run.sh & src/main.rs.
                3 | 4 => {
                    let path = if rng.chance(2, 3) {
                        normal_paths[6]
                    } else {
                        normal_paths[3]
                    };
                    if let Some(entry) = next_tree.get_mut(path) {
                        entry.executable = !entry.executable;
                        pending_markers.push((path.to_owned(), None));
                    } else {
                        let marker = format!("echo r{round}-m{actor_idx}-g{agent_idx}");
                        let bytes = format!("#!/bin/sh\n{marker}\n").into_bytes();
                        let blob = replicas[actor_idx].engine.blobs_mut().put(bytes.clone());
                        let _ = replicas[actor_idx].agents[agent_idx].blobs.put(bytes);
                        next_tree.insert(
                            path.to_owned(),
                            FileEntry {
                                blob,
                                executable: rng.chance(1, 2),
                            },
                        );
                        pending_markers.push((path.to_owned(), Some(marker)));
                    }
                }
                5 => {
                    if next_tree.len() > 2 {
                        let keys: Vec<String> = next_tree.keys().cloned().collect();
                        let victim = keys[rng.range(keys.len())].clone();
                        next_tree.remove(&victim);
                    }
                }
                6 => {
                    let path = normal_paths[5];
                    let bytes = vec![
                        0u8,
                        (round & 0xff) as u8,
                        actor_idx as u8,
                        agent_idx as u8,
                        0xff,
                    ];
                    let blob = replicas[actor_idx].engine.blobs_mut().put(bytes);
                    next_tree.insert(
                        path.to_owned(),
                        FileEntry {
                            blob,
                            executable: false,
                        },
                    );
                    pending_markers.push((path.to_owned(), None));
                }
                7 => {
                    if rng.chance(1, 2) {
                        for child in swap_children {
                            next_tree.remove(child);
                        }
                        let marker = format!("file-node-{round}-{actor_idx}-{agent_idx}");
                        let blob = replicas[actor_idx]
                            .engine
                            .blobs_mut()
                            .put(format!("{marker}\n").into_bytes());
                        next_tree.insert(
                            swap_file.to_owned(),
                            FileEntry {
                                blob,
                                executable: false,
                            },
                        );
                        pending_markers.push((swap_file.to_owned(), Some(marker)));
                    } else {
                        next_tree.remove(swap_file);
                        let child = swap_children[rng.range(swap_children.len())];
                        let marker = format!("dir-child-{round}-{actor_idx}-{agent_idx}");
                        let blob = replicas[actor_idx]
                            .engine
                            .blobs_mut()
                            .put(format!("{marker}\n").into_bytes());
                        next_tree.insert(
                            child.to_owned(),
                            FileEntry {
                                blob,
                                executable: false,
                            },
                        );
                        pending_markers.push((child.to_owned(), Some(marker)));
                    }
                }
                // Whole-folder case rename (`docs/` <-> `Docs/`) or adding a file under current spelling.
                8 => {
                    let has_upper = next_tree.keys().any(|k| k.starts_with("Docs/"));
                    let has_lower = next_tree.keys().any(|k| k.starts_with("docs/"));
                    if rng.chance(1, 2) && (has_upper || has_lower) {
                        let (from_p, to_p) = if has_upper {
                            ("Docs/", "docs/")
                        } else {
                            ("docs/", "Docs/")
                        };
                        let moving: Vec<(String, FileEntry)> = next_tree
                            .iter()
                            .filter(|(k, _)| k.starts_with(from_p))
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect();
                        for (old_k, entry) in moving {
                            next_tree.remove(&old_k);
                            let new_k = format!("{to_p}{}", &old_k[from_p.len()..]);
                            next_tree.insert(new_k.clone(), entry);
                            pending_markers.push((new_k, None));
                        }
                    } else {
                        let prefix = if has_upper { "Docs" } else { "docs" };
                        let p = format!("{prefix}/f{}.txt", rng.range(5));
                        let marker = format!("doc-{round}-{actor_idx}-{agent_idx}");
                        let blob = replicas[actor_idx]
                            .engine
                            .blobs_mut()
                            .put(format!("{marker}\n").into_bytes());
                        next_tree.insert(
                            p.clone(),
                            FileEntry {
                                blob,
                                executable: false,
                            },
                        );
                        pending_markers.push((p, Some(marker)));
                    }
                }
                _ => {
                    let pick = rng.range(2);
                    next_tree.remove(nfc_pair[1 - pick]);
                    let marker = format!("nfc-{pick}-{round}-{actor_idx}-{agent_idx}");
                    let blob = replicas[actor_idx]
                        .engine
                        .blobs_mut()
                        .put(format!("{marker}\n").into_bytes());
                    next_tree.insert(
                        nfc_pair[pick].to_owned(),
                        FileEntry {
                            blob,
                            executable: false,
                        },
                    );
                    pending_markers.push((nfc_pair[pick].to_owned(), Some(marker)));
                }
            }
        }

        let mut resolved = Vec::new();
        let cur_state = replicas[actor_idx].engine.head_state().expect("cur");
        if base_heads == cur_state.heads && !cur_state.conflicts.is_empty() && rng.chance(1, 3) {
            let c = &cur_state.conflicts[rng.range(cur_state.conflicts.len())];
            resolved.push(c.id.clone());
        }

        let identity = replicas[actor_idx].identity.clone();
        let agent_name = replicas[actor_idx].agents[agent_idx].agent.clone();
        let save_res = replicas[actor_idx].engine.create_save(
            &identity,
            SaveRequest {
                author: handle.clone(),
                agent: agent_name,
                base_heads,
                tree: next_tree,
                resolved_conflicts: resolved,
                confirm_mass_delete: true,
            },
        );

        if let Ok(SaveDecision::Saved(rec)) = save_res {
            let rid = record_id(&rec);
            let blobs = replicas[actor_idx].engine.blobs().clone();
            replicas[actor_idx].agents[agent_idx].base_heads = vec![rid.clone()];
            replicas[actor_idx].agents[agent_idx].tree = rec.tree.clone();
            replicas[actor_idx].agents[agent_idx]
                .blobs
                .extend_from(&blobs);

            let mut marker_map: BTreeMap<String, Option<String>> = BTreeMap::new();
            for (p, m) in pending_markers {
                marker_map.insert(p, m);
            }
            for (p, m) in marker_map {
                if let Some(entry) = rec.tree.get(&p) {
                    tracked_edits.push(TrackedEdit {
                        record_id: rid.clone(),
                        path: p,
                        entry: entry.clone(),
                        line_marker: m,
                    });
                }
            }

            all_records.push((rec.clone(), blobs.clone()));
            for target in 0..replica_count {
                if target != actor_idx {
                    in_flight.push((target, rec.clone(), blobs.clone()));
                    if rng.chance(1, 4) {
                        in_flight.push((target, rec.clone(), blobs.clone()));
                    }
                }
            }
        }

        rng.shuffle(&mut in_flight);
        let budget = 1 + rng.range(in_flight.len().clamp(1, 6));
        let mut remaining = Vec::with_capacity(in_flight.len());
        let mut delivered = 0usize;
        for (target, rec, blobs) in in_flight.drain(..) {
            let sender_idx = replicas
                .iter()
                .position(|r| r.handle == rec.author)
                .expect("sender");
            let connected = replicas[sender_idx].partition == replicas[target].partition;
            if delivered < budget && connected && rng.chance(2, 3) {
                replicas[target].engine.blobs_mut().extend_from(&blobs);
                let _ = replicas[target].engine.import_record(rec);
                delivered += 1;
            } else {
                remaining.push((target, rec, blobs));
            }
        }
        in_flight = remaining;

        if !proof_flight.is_empty() && rng.chance(1, 2) {
            let (target, proof) = proof_flight.remove(0);
            let _ = replicas[target].engine.import_equivocation_proof(proof);
        }

        if let Some(ref cutoffs) = active_cutoffs {
            for idx in 1..replica_count {
                if replicas[idx].partition == replicas[0].partition
                    && replicas[idx]
                        .engine
                        .cutoffs()
                        .is_none_or(|c| c.epoch < cutoffs.epoch)
                    && rng.chance(1, 2)
                {
                    replicas[idx]
                        .engine
                        .apply_workspace_cutoffs(cutoffs.clone())
                        .expect("apply peer cutoffs");
                }
            }
        }

        if round % 9 == 4 {
            let idx = rng.range(replica_count);
            let before = replicas[idx].engine.head_state().expect("before restart");
            let raw = serde_json::to_vec(&replicas[idx].engine.snapshot()).expect("serialize");
            let snap: EngineSnapshot = serde_json::from_slice(&raw).expect("deserialize");
            replicas[idx].engine = WorkspaceEngine::from_snapshot(
                snap,
                DeleteGuardConfig {
                    min_files_for_ratio: 10,
                    max_delete_ratio_percent: 80,
                    max_delete_count: 100,
                },
            )
            .unwrap_or_else(|e| panic!("seed={seed} round={round}: restart failed: {e}"));
            let after = replicas[idx].engine.head_state().expect("after restart");
            assert_eq!(
                before.tree_hash, after.tree_hash,
                "seed={seed} round={round}: restart changed hash"
            );
            assert_eq!(
                before.conflicts, after.conflicts,
                "seed={seed} round={round}: restart changed conflicts"
            );
        }
    }

    // Heal all partitions and deliver all records, proofs, cutoffs, and voided headers.
    let mut all_proofs: Vec<EquivocationProof> = Vec::new();
    let mut all_voided: Vec<RecordHeader> = Vec::new();
    for r in &replicas {
        all_proofs.extend(r.engine.equivocation_proofs());
        all_voided.extend(r.engine.voided_headers());
    }
    for target in 0..replica_count {
        if let Some(ref cutoffs) = active_cutoffs
            && replicas[target]
                .engine
                .cutoffs()
                .is_none_or(|c| c.epoch < cutoffs.epoch)
        {
            replicas[target]
                .engine
                .apply_workspace_cutoffs(cutoffs.clone())
                .expect("final cutoffs");
        }
        let mut shuffled = all_records.clone();
        rng.shuffle(&mut shuffled);
        for (rec, blobs) in shuffled {
            replicas[target].engine.blobs_mut().extend_from(&blobs);
            match replicas[target].engine.import_record(rec) {
                Ok(_)
                | Err(WorkspaceError::AuthorPaused { .. })
                | Err(WorkspaceError::RemovedAuthor { .. }) => {}
                // A forked successor (seq=2 on branch A) can validly arrive before the
                // conflicting branch B's seq=1, producing BrokenChain until equivocation is seen.
                Err(WorkspaceError::BrokenChain { ref author, .. })
                    if did_equivocate
                        && equivocating_member
                            .is_some_and(|idx| replicas[idx].handle == *author) => {}
                Err(e) => panic!("seed={seed}: unexpected final import error on {target}: {e}"),
            }
        }
        for proof in &all_proofs {
            replicas[target]
                .engine
                .import_equivocation_proof(proof.clone())
                .expect("final proof");
        }
        for vh in &all_voided {
            let _ = replicas[target].engine.import_voided_header(vh.clone());
        }
        assert!(
            replicas[target].engine.waiting_records().is_empty(),
            "seed={seed}: replica {target} still has waiting records after full sync"
        );
    }

    // Late joiner check: a brand-new replica syncing ONLY what replica 0 still holds
    // (active records + proofs + cutoffs + voided headers + blobs) in shuffled order.
    let mut late_joiner = WorkspaceEngine::new(roster).expect("late joiner");
    late_joiner
        .blobs_mut()
        .extend_from(replicas[0].engine.blobs());
    if let Some(cutoffs) = replicas[0].engine.cutoffs().cloned() {
        late_joiner
            .apply_workspace_cutoffs(cutoffs)
            .expect("late cutoffs");
    }
    for proof in replicas[0].engine.equivocation_proofs() {
        late_joiner
            .import_equivocation_proof(proof)
            .expect("late proof");
    }
    let mut late_voided = replicas[0].engine.voided_headers();
    rng.shuffle(&mut late_voided);
    for vh in late_voided {
        late_joiner.import_voided_header(vh).expect("late voided");
    }
    let mut late_recs = replicas[0].engine.active_records();
    rng.shuffle(&mut late_recs);
    for rec in late_recs {
        late_joiner.import_record(rec).expect("late rec");
    }
    assert!(
        late_joiner.waiting_records().is_empty(),
        "seed={seed}: late joiner stuck waiting after syncing from existing peer"
    );

    // 1. Convergence assertions across all replicas + late joiner.
    let reference = replicas[0].engine.head_state().expect("ref state");
    assert!(
        validate_tree(&reference.tree).is_ok(),
        "seed={seed}: final main tree invalid"
    );
    for (path, entry) in &reference.tree {
        let bytes = replicas[0].engine.blobs().get(&entry.blob).expect("blob");
        if let Ok(text) = std::str::from_utf8(bytes) {
            assert!(
                !text.contains("<<<<<<<") && !text.contains(">>>>>>>"),
                "seed={seed}: conflict marker leaked at {path}"
            );
        }
    }

    let late_state = late_joiner.head_state().expect("late state");
    assert_eq!(
        late_state.heads, reference.heads,
        "seed={seed}: late joiner heads"
    );
    assert_eq!(
        late_state.tree_hash, reference.tree_hash,
        "seed={seed}: late joiner hash"
    );
    assert_eq!(
        late_state.tree, reference.tree,
        "seed={seed}: late joiner tree"
    );
    assert_eq!(
        late_state.conflicts, reference.conflicts,
        "seed={seed}: late joiner conflicts"
    );

    let active_blobs: BTreeSet<String> = replicas[0]
        .engine
        .active_records()
        .iter()
        .flat_map(|r| r.tree.values().map(|e| e.blob.clone()))
        .collect();

    for (idx, replica) in replicas.iter_mut().enumerate() {
        let state = replica.engine.head_state().expect("replica state");
        assert_eq!(
            state.heads, reference.heads,
            "seed={seed}: replica {idx} heads"
        );
        assert_eq!(
            state.tree_hash, reference.tree_hash,
            "seed={seed}: replica {idx} hash"
        );
        assert_eq!(
            state.tree, reference.tree,
            "seed={seed}: replica {idx} tree"
        );
        assert_eq!(
            state.conflicts, reference.conflicts,
            "seed={seed}: replica {idx} conflicts"
        );
        assert_eq!(
            state.paused_authors, reference.paused_authors,
            "seed={seed}: replica {idx} paused_authors"
        );
        for blob in &active_blobs {
            assert!(
                replica.engine.content_is_recoverable(blob).expect("rec"),
                "seed={seed}: replica {idx} lost active blob {blob}"
            );
        }
    }

    // 2. Attribution / no-silent-overwrite invariant on replica 0.
    let all_conflicts = replicas[0]
        .engine
        .all_produced_conflicts()
        .expect("all conflicts");
    let active_map: BTreeMap<String, SaveRecord> = replicas[0]
        .engine
        .active_records()
        .into_iter()
        .map(|r| (record_id(&r), r))
        .collect();

    let mut base_trees: BTreeMap<String, Tree> = BTreeMap::new();
    for (rid, rec) in &active_map {
        let base_tree = replicas[0]
            .engine
            .tree_at_heads(&rec.parents)
            .expect("base tree");
        base_trees.insert(rid.clone(), base_tree);
    }

    let final_by_canon: BTreeMap<String, (&String, &FileEntry)> = reference
        .tree
        .iter()
        .map(|(p, e)| (canonical_path_key(p), (p, e)))
        .collect();

    for edit in &tracked_edits {
        if !active_map.contains_key(&edit.record_id) {
            continue;
        }
        let base_entry = base_trees[&edit.record_id].get(&edit.path);
        let blob_changed = base_entry.map(|e| &e.blob) != Some(&edit.entry.blob);
        let exec_changed = base_entry.map(|e| e.executable) != Some(edit.entry.executable);
        if !blob_changed && !exec_changed {
            continue;
        }
        let edit_canon = canonical_path_key(&edit.path);
        // Check exact path OR directory-case-unified path with identical canonical key.
        let final_entry = reference
            .tree
            .get(&edit.path)
            .or_else(|| final_by_canon.get(&edit_canon).map(|(_, e)| *e));
        let blob_preserved = !blob_changed
            || final_entry.map(|e| &e.blob) == Some(&edit.entry.blob)
            || edit.line_marker.as_ref().is_some_and(|marker| {
                final_entry
                    .and_then(|e| replicas[0].engine.blobs().get(&e.blob))
                    .and_then(|b| std::str::from_utf8(b).ok())
                    .is_some_and(|text| text.contains(marker))
            });
        let exec_preserved =
            !exec_changed || final_entry.map(|e| e.executable) == Some(edit.entry.executable);
        if blob_preserved && exec_preserved {
            continue;
        }

        let edit_top_canon = canonical_segment_key(edit.path.split('/').next().unwrap_or(""));
        let superseded_by_descendant = active_map.iter().any(|(desc_id, desc_rec)| {
            if desc_id == &edit.record_id
                || !replicas[0]
                    .engine
                    .is_causal_ancestor(&edit.record_id, desc_id)
            {
                return false;
            }
            let desc_base = &base_trees[desc_id];
            if desc_rec.tree.get(&edit.path) != desc_base.get(&edit.path) {
                return true;
            }
            desc_rec.tree.keys().chain(desc_base.keys()).any(|p| {
                let p_canon = canonical_path_key(p);
                let p_top_canon = canonical_segment_key(p.split('/').next().unwrap_or(""));
                (p_canon == edit_canon || p_top_canon == edit_top_canon)
                    && desc_rec.tree.get(p) != desc_base.get(p)
            })
        });
        if superseded_by_descendant {
            continue;
        }

        let explained_by_conflict = all_conflicts.iter().any(|c| {
            let matches_side = |s: &ConflictSide| {
                s.origin.record_id == edit.record_id
                    || s.entry.as_ref().is_some_and(|e| e.blob == edit.entry.blob)
                    || canonical_path_key(&s.path) == edit_canon
            };
            matches_side(&c.chosen) || matches_side(&c.other)
        });
        if explained_by_conflict {
            continue;
        }

        panic!(
            "seed={seed}: SILENT OVERWRITE detected! edit={} path={:?} entry={:?} final_entry={:?} base_entry={:?}",
            &edit.record_id[..8],
            edit.path,
            edit.entry,
            final_entry,
            base_entry,
        );
    }
}

#[test]
fn randomized_convergence_3_to_5_replicas() {
    if let Ok(raw) = std::env::var("CCCC_WS_SEED") {
        let seed: u64 = raw.parse().expect("valid u64 seed in CCCC_WS_SEED");
        run_random_scenario(seed, 5, 45, true);
        return;
    }
    let cases = [
        (0x1196_0001u64, 3, 35, false),
        (0x1196_0002u64, 4, 35, true),
        (0x1196_0003u64, 5, 40, true),
        (0x1196_0004u64, 5, 40, true),
        (0x1196_0005u64, 4, 40, true),
        (0x1196_0006u64, 3, 45, false),
    ];
    for (seed, replicas, rounds, faults) in cases {
        run_random_scenario(seed, replicas, rounds, faults);
    }
}

#[test]
#[ignore = "long 120-seed randomized stress run; run with -- --ignored"]
fn randomized_convergence_stress() {
    let total_runs = std::env::var("CCCC_WS_STRESS_RUNS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(120);
    for i in 0..total_runs {
        let seed = 0x5752_0000_0000_0000u64 ^ (i.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let replicas = 3 + (i as usize % 3);
        let rounds = 45 + (i as usize % 20);
        run_random_scenario(seed, replicas, rounds, replicas >= 4);
    }
}
