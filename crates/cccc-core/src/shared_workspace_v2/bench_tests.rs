//! Incremental merge, criss-cross, restart persistence, golden algo v1 vectors,
//! large-file ceilings, and 1000x1000 incremental benchmark tests.
use super::tests::{make_roster, new_member, put_file, sync_all};
use super::*;
use std::collections::BTreeMap;
use std::time::Instant;

#[test]
fn late_arriving_old_record_updates_main_deterministically_and_reuses_cache() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let roster = make_roster(&alice, &[&bob]);

    let mut e_fast = WorkspaceEngine::new(roster.clone()).expect("fast");
    let mut e_late = WorkspaceEngine::new(roster).expect("late");

    let mut base = Tree::new();
    put_file(&mut e_fast, &mut base, "doc.txt", b"a\nb\nc\n", false);
    let r0 = match e_fast
        .create_save(
            &alice.identity,
            SaveRequest {
                author: "alice".into(),
                agent: "dev".into(),
                base_heads: vec![],
                tree: base,
                resolved_conflicts: vec![],
                confirm_mass_delete: false,
            },
        )
        .expect("r0")
    {
        SaveDecision::Saved(r) => r,
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };
    sync_all(&e_fast, &mut e_late);

    // Bob goes offline and creates an old edit on line 1 based on r0.
    let mut t_bob = e_late.head_state().expect("b0").tree;
    put_file(
        &mut e_late,
        &mut t_bob,
        "doc.txt",
        b"A-OLD-BOB\nb\nc\n",
        false,
    );
    let r_bob_old = match e_late
        .create_save(
            &bob.identity,
            SaveRequest {
                author: "bob".into(),
                agent: "bob-a".into(),
                base_heads: vec![record_id(&r0)],
                tree: t_bob,
                resolved_conflicts: vec![],
                confirm_mass_delete: false,
            },
        )
        .expect("bob old")
    {
        SaveDecision::Saved(r) => r,
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };

    // Meanwhile Alice advances 5 sequential saves editing line 3 and adding files.
    let mut alice_recs = Vec::new();
    for step in 1..=5 {
        let cur = e_fast.head_state().expect("a");
        let mut t = cur.tree;
        put_file(
            &mut e_fast,
            &mut t,
            "doc.txt",
            format!("a\nb\nC-ALICE-{step}\n").as_bytes(),
            false,
        );
        put_file(
            &mut e_fast,
            &mut t,
            &format!("extra_{step}.txt"),
            format!("step {step}\n").as_bytes(),
            false,
        );
        let rec = match e_fast
            .create_save(
                &alice.identity,
                SaveRequest {
                    author: "alice".into(),
                    agent: "dev".into(),
                    base_heads: cur.heads,
                    tree: t,
                    resolved_conflicts: vec![],
                    confirm_mass_delete: false,
                },
            )
            .expect("alice step")
        {
            SaveDecision::Saved(r) => r,
            SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
        };
        alice_recs.push(rec);
    }

    assert_eq!(e_fast.stats().three_way_merges, 0);

    // Bob's old record arrives late at e_fast -> single incremental 3-way merge.
    e_fast.blobs_mut().extend_from(e_late.blobs());
    e_fast.import_record(r_bob_old).expect("import late");
    let fast_after = e_fast.head_state().expect("fast merged");
    assert_eq!(e_fast.stats().three_way_merges, 1);
    assert_eq!(e_fast.stats().full_rebuilds, 0);

    // e_late receives Alice's 5 records in reverse order.
    e_late.blobs_mut().extend_from(e_fast.blobs());
    for rec in alice_recs.into_iter().rev() {
        e_late.import_record(rec).expect("reverse import");
    }
    let late_after = e_late.head_state().expect("late merged");

    assert_eq!(fast_after.tree_hash, late_after.tree_hash);
    assert_eq!(fast_after.conflicts, late_after.conflicts);
    assert_eq!(
        e_fast
            .blobs()
            .get(&fast_after.tree["doc.txt"].blob)
            .expect("doc"),
        b"A-OLD-BOB\nb\nC-ALICE-5\n"
    );
}

#[test]
fn benchmark_1000_files_1000_records_incremental_merge() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let roster = make_roster(&alice, &[&bob]);

    let mut e_alice = WorkspaceEngine::new(roster.clone()).expect("alice");
    let mut e_bob = WorkspaceEngine::new(roster).expect("bob");

    let mut tree = Tree::new();
    for i in 0..1000 {
        let dir = i / 50;
        let path = format!("pkg_{dir:02}/file_{i:04}.txt");
        let content = format!("header {i}\nline 2\nline 3\nline 4\nline 5\nfooter {i}\n");
        put_file(
            &mut e_alice,
            &mut tree,
            &path,
            content.as_bytes(),
            i % 10 == 0,
        );
    }
    let seed_rec = match e_alice
        .create_save(
            &alice.identity,
            SaveRequest {
                author: "alice".into(),
                agent: "dev".into(),
                base_heads: vec![],
                tree,
                resolved_conflicts: vec![],
                confirm_mass_delete: false,
            },
        )
        .expect("seed")
    {
        SaveDecision::Saved(r) => r,
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };
    e_bob.blobs_mut().extend_from(e_alice.blobs());
    e_bob.import_record(seed_rec).expect("bob seed");

    let mut alice_pending: Vec<(SaveRecord, String, Vec<u8>)> = Vec::new();
    let mut bob_pending: Vec<(SaveRecord, String, Vec<u8>)> = Vec::new();

    let total_start = Instant::now();
    let mut inc_merge_durations = Vec::new();

    for step in 1..1000usize {
        let file_idx = step % 1000;
        let dir = file_idx / 50;
        let path = format!("pkg_{dir:02}/file_{file_idx:04}.txt");

        if step % 2 == 1 {
            let cur = e_alice.head_state().expect("a");
            let mut t = cur.tree;
            let content = format!(
                "header {file_idx} alice-{step}\nline 2\nline 3\nline 4\nline 5\nfooter {file_idx}\n"
            )
            .into_bytes();
            let blob = put_file(&mut e_alice, &mut t, &path, &content, file_idx % 10 == 0);
            let rec = match e_alice
                .create_save(
                    &alice.identity,
                    SaveRequest {
                        author: "alice".into(),
                        agent: "dev".into(),
                        base_heads: cur.heads,
                        tree: t,
                        resolved_conflicts: vec![],
                        confirm_mass_delete: false,
                    },
                )
                .expect("a save")
            {
                SaveDecision::Saved(r) => r,
                SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
            };
            alice_pending.push((rec, blob, content));
        } else {
            let b_idx = (step + 7) % 1000;
            let b_dir = b_idx / 50;
            let b_path = format!("pkg_{b_dir:02}/file_{b_idx:04}.txt");
            let cur = e_bob.head_state().expect("b");
            let mut t = cur.tree;
            let content = format!(
                "header {b_idx}\nline 2\nline 3\nline 4\nline 5\nfooter {b_idx} bob-{step}\n"
            )
            .into_bytes();
            let blob = put_file(&mut e_bob, &mut t, &b_path, &content, b_idx % 10 == 0);
            let rec = match e_bob
                .create_save(
                    &bob.identity,
                    SaveRequest {
                        author: "bob".into(),
                        agent: "bob-dev".into(),
                        base_heads: cur.heads,
                        tree: t,
                        resolved_conflicts: vec![],
                        confirm_mass_delete: false,
                    },
                )
                .expect("b save")
            {
                SaveDecision::Saved(r) => r,
                SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
            };
            bob_pending.push((rec, blob, content));
        }

        if step % 10 == 0 {
            let t0 = Instant::now();
            for (rec, blob, bytes) in bob_pending.drain(..) {
                e_alice.blobs_mut().put_verified(&blob, bytes).expect("put");
                e_alice.import_record(rec).expect("a import");
            }
            let _ = e_alice.head_state().expect("a merge");
            inc_merge_durations.push(t0.elapsed());

            for (rec, blob, bytes) in alice_pending.drain(..) {
                e_bob.blobs_mut().put_verified(&blob, bytes).expect("put");
                e_bob.import_record(rec).expect("b import");
            }
            let _ = e_bob.head_state().expect("b merge");
        }
    }

    let final_t0 = Instant::now();
    for (rec, blob, bytes) in bob_pending.drain(..) {
        e_alice.blobs_mut().put_verified(&blob, bytes).expect("put");
        e_alice.import_record(rec).expect("a final import");
    }
    let sa = e_alice.head_state().expect("sa");
    let final_inc = final_t0.elapsed();
    for (rec, blob, bytes) in alice_pending.drain(..) {
        e_bob.blobs_mut().put_verified(&blob, bytes).expect("put");
        e_bob.import_record(rec).expect("b final import");
    }
    let sb = e_bob.head_state().expect("sb");
    let total_elapsed = total_start.elapsed();

    assert_eq!(e_alice.active_records().len(), 1000);
    assert_eq!(e_bob.active_records().len(), 1000);
    assert_eq!(sa.tree.len(), 1000);
    assert_eq!(sa.tree_hash, sb.tree_hash);
    assert_eq!(sa.conflicts, sb.conflicts);

    let avg_inc_us = inc_merge_durations
        .iter()
        .map(|d| d.as_micros())
        .sum::<u128>()
        / inc_merge_durations.len().max(1) as u128;
    let max_inc_us = inc_merge_durations
        .iter()
        .map(|d| d.as_micros())
        .max()
        .unwrap_or(0);
    let stats = e_alice.stats();
    eprintln!(
        "[T1196 bench 1000 files x 1000 records] total={total_elapsed:?}, final_inc={final_inc:?}, avg_batch_inc={avg_inc_us}us, max_batch_inc={max_inc_us}us, three_way_merges={}, cache_hits={}, full_rebuilds={}",
        stats.three_way_merges, stats.cache_hits, stats.full_rebuilds
    );
    assert_eq!(stats.full_rebuilds, 0);
}

#[test]
fn snapshot_restart_preserves_state_and_waiting_records() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let roster = make_roster(&alice, &[&bob]);

    let mut e_a = WorkspaceEngine::new(roster.clone()).expect("a");
    let mut e_b = WorkspaceEngine::new(roster).expect("b");

    let mut t1 = Tree::new();
    put_file(&mut e_a, &mut t1, "k.txt", b"one\n", false);
    let r1 = match e_a
        .create_save(
            &alice.identity,
            SaveRequest {
                author: "alice".into(),
                agent: "dev".into(),
                base_heads: vec![],
                tree: t1.clone(),
                resolved_conflicts: vec![],
                confirm_mass_delete: false,
            },
        )
        .expect("r1")
    {
        SaveDecision::Saved(r) => r,
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };
    let mut t2 = t1;
    put_file(&mut e_a, &mut t2, "k.txt", b"two\n", false);
    let r2 = match e_a
        .create_save(
            &alice.identity,
            SaveRequest {
                author: "alice".into(),
                agent: "dev".into(),
                base_heads: vec![record_id(&r1)],
                tree: t2,
                resolved_conflicts: vec![],
                confirm_mass_delete: false,
            },
        )
        .expect("r2")
    {
        SaveDecision::Saved(r) => r,
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };

    e_b.blobs_mut().extend_from(e_a.blobs());
    assert!(matches!(
        e_b.import_record(r2).expect("wait"),
        ImportOutcome::Waiting { .. }
    ));

    let raw = serde_json::to_vec(&e_b.snapshot()).expect("serialize");
    let restored_snap: EngineSnapshot = serde_json::from_slice(&raw).expect("deserialize");
    let mut e_b2 =
        WorkspaceEngine::from_snapshot(restored_snap, DeleteGuardConfig::default()).expect("load");
    assert_eq!(e_b2.waiting_records().len(), 1);

    let outcome = e_b2.import_record(r1).expect("release");
    match outcome {
        ImportOutcome::Accepted { released, .. } => assert_eq!(released.len(), 1),
        other => panic!("expected accepted + released, got {other:?}"),
    }
    assert_eq!(
        e_a.head_state().expect("sa").tree_hash,
        e_b2.head_state().expect("sb").tree_hash
    );
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    map.insert("ok".into(), e_b2.head_state().expect("ok").tree_hash);
    assert!(!map.is_empty());
}

#[test]
fn criss_cross_merge_and_three_way_same_line_conflict_converge_without_data_loss() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let charlie = new_member("charlie");
    let roster = make_roster(&alice, &[&bob, &charlie]);

    let mut e_a = WorkspaceEngine::new(roster.clone()).expect("a");
    let mut e_b = WorkspaceEngine::new(roster.clone()).expect("b");
    let mut e_c = WorkspaceEngine::new(roster).expect("c");

    let mut t0 = Tree::new();
    put_file(&mut e_a, &mut t0, "f.txt", b"base\n", false);
    let r0 = match e_a
        .create_save(
            &alice.identity,
            SaveRequest {
                author: "alice".into(),
                agent: "dev".into(),
                base_heads: vec![],
                tree: t0,
                resolved_conflicts: vec![],
                confirm_mass_delete: false,
            },
        )
        .expect("r0")
    {
        SaveDecision::Saved(r) => r,
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };
    let r0_id = record_id(&r0);
    sync_all(&e_a, &mut e_b);
    sync_all(&e_a, &mut e_c);

    let mut ta1 = e_a.head_state().expect("a0").tree;
    let blob_a1 = put_file(&mut e_a, &mut ta1, "f.txt", b"alice-1\n", false);
    e_a.create_save(
        &alice.identity,
        SaveRequest {
            author: "alice".into(),
            agent: "dev".into(),
            base_heads: vec![r0_id.clone()],
            tree: ta1,
            resolved_conflicts: vec![],
            confirm_mass_delete: false,
        },
    )
    .expect("a1");

    let mut tb1 = e_b.head_state().expect("b0").tree;
    let blob_b1 = put_file(&mut e_b, &mut tb1, "f.txt", b"bob-1\n", false);
    e_b.create_save(
        &bob.identity,
        SaveRequest {
            author: "bob".into(),
            agent: "bob-dev".into(),
            base_heads: vec![r0_id.clone()],
            tree: tb1,
            resolved_conflicts: vec![],
            confirm_mass_delete: false,
        },
    )
    .expect("b1");

    let mut tc1 = e_c.head_state().expect("c0").tree;
    let blob_c1 = put_file(&mut e_c, &mut tc1, "f.txt", b"charlie-1\n", false);
    e_c.create_save(
        &charlie.identity,
        SaveRequest {
            author: "charlie".into(),
            agent: "charlie-dev".into(),
            base_heads: vec![r0_id],
            tree: tc1,
            resolved_conflicts: vec![],
            confirm_mass_delete: false,
        },
    )
    .expect("c1");

    sync_all(&e_b, &mut e_a);
    sync_all(&e_a, &mut e_b);

    let a_cur = e_a.head_state().expect("a merged");
    let mut ta2 = a_cur.tree;
    put_file(&mut e_a, &mut ta2, "only_a2.txt", b"a2\n", false);
    e_a.create_save(
        &alice.identity,
        SaveRequest {
            author: "alice".into(),
            agent: "dev".into(),
            base_heads: a_cur.heads,
            tree: ta2,
            resolved_conflicts: vec![],
            confirm_mass_delete: false,
        },
    )
    .expect("a2");

    let b_cur = e_b.head_state().expect("b merged");
    let mut tb2 = b_cur.tree;
    put_file(&mut e_b, &mut tb2, "only_b2.txt", b"b2\n", false);
    e_b.create_save(
        &bob.identity,
        SaveRequest {
            author: "bob".into(),
            agent: "bob-dev".into(),
            base_heads: b_cur.heads,
            tree: tb2,
            resolved_conflicts: vec![],
            confirm_mass_delete: false,
        },
    )
    .expect("b2");

    sync_all(&e_c, &mut e_a);
    sync_all(&e_b, &mut e_a);
    sync_all(&e_a, &mut e_b);
    sync_all(&e_c, &mut e_b);
    sync_all(&e_b, &mut e_c);
    sync_all(&e_a, &mut e_c);

    let sa = e_a.head_state().expect("sa");
    let sb = e_b.head_state().expect("sb");
    let sc = e_c.head_state().expect("sc");
    assert_eq!(sa.tree_hash, sb.tree_hash);
    assert_eq!(sb.tree_hash, sc.tree_hash);
    assert_eq!(sa.conflicts, sb.conflicts);
    assert_eq!(sb.conflicts, sc.conflicts);
    assert!(sa.tree.contains_key("only_a2.txt"));
    assert!(sa.tree.contains_key("only_b2.txt"));

    for blob in [blob_a1, blob_b1, blob_c1] {
        assert!(e_a.content_is_recoverable(&blob).expect("rec a"));
        assert!(e_b.content_is_recoverable(&blob).expect("rec b"));
        assert!(e_c.content_is_recoverable(&blob).expect("rec c"));
    }
}

#[test]
fn golden_algo_v1_vectors_pin_exact_tree_hashes() {
    use super::merge::MergeSide;

    let origin_a = EntryOrigin {
        record_id: "1".repeat(64),
        author: "alice".into(),
        agent: "dev".into(),
    };
    let origin_b = EntryOrigin {
        record_id: "2".repeat(64),
        author: "bob".into(),
        agent: "bob-dev".into(),
    };

    let mut blobs = BlobStore::new();
    let mut base = Tree::new();
    let mut left = Tree::new();
    let mut right = Tree::new();
    let origin_base = EntryOrigin {
        record_id: "0".repeat(64),
        author: "alice".into(),
        agent: "dev".into(),
    };
    let mut base_origins = BTreeMap::new();
    let mut left_origins = BTreeMap::new();
    let mut right_origins = BTreeMap::new();

    let mut add_case = |path: &str, b: &[u8], l: &[u8], r: &[u8]| {
        base.insert(
            path.into(),
            FileEntry {
                blob: blobs.put(b.to_vec()),
                executable: false,
            },
        );
        base_origins.insert(path.into(), origin_base.clone());
        left.insert(
            path.into(),
            FileEntry {
                blob: blobs.put(l.to_vec()),
                executable: false,
            },
        );
        right.insert(
            path.into(),
            FileEntry {
                blob: blobs.put(r.to_vec()),
                executable: false,
            },
        );
        left_origins.insert(path.into(), origin_a.clone());
        right_origins.insert(path.into(), origin_b.clone());
    };

    // 1. CRLF line endings edited at top and bottom.
    add_case(
        "crlf.txt",
        b"one\r\ntwo\r\nthree\r\nfour\r\n",
        b"ONE-A\r\ntwo\r\nthree\r\nfour\r\n",
        b"one\r\ntwo\r\nthree\r\nFOUR-B\r\n",
    );
    // 2. No trailing newline at EOF.
    add_case(
        "no_eof_nl.txt",
        b"head\nmid1\nmid2\ntail",
        b"HEAD-A\nmid1\nmid2\ntail",
        b"head\nmid1\nmid2\nTAIL-B",
    );
    // 3. Repeated identical lines in the middle.
    add_case(
        "repeated.txt",
        b"start\n---\n---\n---\nend\n",
        b"start-a\n---\n---\n---\nend\n",
        b"start\n---\n---\n---\nend-b\n",
    );
    // 4. Chinese (UTF-8 CJK) non-overlapping edits and overlapping conflict.
    add_case(
        "zh_auto.txt",
        "第一章\n第二章\n第三章\n第四章\n".as_bytes(),
        "第一章（甲修订）\n第二章\n第三章\n第四章\n".as_bytes(),
        "第一章\n第二章\n第三章\n第四章（乙修订）\n".as_bytes(),
    );
    add_case(
        "zh_conflict.txt",
        "标题\n正文原稿\n落款\n".as_bytes(),
        "标题\n正文甲版\n落款\n".as_bytes(),
        "标题\n正文乙版\n落款\n".as_bytes(),
    );
    // 5. Adjacent line edits (line 2 vs line 3 right next to each other).
    add_case(
        "adjacent.txt",
        b"l1\nl2\nl3\nl4\n",
        b"l1\nl2-alice\nl3\nl4\n",
        b"l1\nl2\nl3-bob\nl4\n",
    );
    // 6. Directory case unification (`Docs/a.txt` + `docs/b.txt` merge cleanly under `Docs/`,
    //    while `Docs/dup.txt` vs `docs/dup.txt` with different content records CaseCollision)
    //    plus macOS NFC vs NFD collision (`café.txt` vs `cafe\u{301}.txt`).
    left.insert(
        "Docs/a.txt".into(),
        FileEntry {
            blob: blobs.put(b"a\n".to_vec()),
            executable: false,
        },
    );
    left_origins.insert("Docs/a.txt".into(), origin_a.clone());
    left.insert(
        "Docs/dup.txt".into(),
        FileEntry {
            blob: blobs.put(b"dup-a\n".to_vec()),
            executable: false,
        },
    );
    left_origins.insert("Docs/dup.txt".into(), origin_a.clone());
    right.insert(
        "docs/b.txt".into(),
        FileEntry {
            blob: blobs.put(b"b\n".to_vec()),
            executable: false,
        },
    );
    right_origins.insert("docs/b.txt".into(), origin_b.clone());
    right.insert(
        "docs/dup.txt".into(),
        FileEntry {
            blob: blobs.put(b"dup-b\n".to_vec()),
            executable: false,
        },
    );
    right_origins.insert("docs/dup.txt".into(), origin_b.clone());

    left.insert(
        "caf\u{00e9}.txt".into(),
        FileEntry {
            blob: blobs.put(b"nfc\n".to_vec()),
            executable: false,
        },
    );
    left_origins.insert("caf\u{00e9}.txt".into(), origin_a.clone());
    right.insert(
        "cafe\u{0301}.txt".into(),
        FileEntry {
            blob: blobs.put(b"nfd\n".to_vec()),
            executable: false,
        },
    );
    right_origins.insert("cafe\u{0301}.txt".into(), origin_b.clone());

    let out_ab = merge_trees(
        MergeSide {
            tree: &base,
            origins: &base_origins,
            provenance: None,
            tip_origin: &origin_base,
        },
        MergeSide {
            tree: &left,
            origins: &left_origins,
            provenance: None,
            tip_origin: &origin_a,
        },
        MergeSide {
            tree: &right,
            origins: &right_origins,
            provenance: None,
            tip_origin: &origin_b,
        },
        &mut blobs,
    )
    .expect("merge ab");

    let out_ba = merge_trees(
        MergeSide {
            tree: &base,
            origins: &base_origins,
            provenance: None,
            tip_origin: &origin_base,
        },
        MergeSide {
            tree: &right,
            origins: &right_origins,
            provenance: None,
            tip_origin: &origin_b,
        },
        MergeSide {
            tree: &left,
            origins: &left_origins,
            provenance: None,
            tip_origin: &origin_a,
        },
        &mut blobs,
    )
    .expect("merge ba");

    assert_eq!(out_ab.tree_hash, out_ba.tree_hash);
    assert_eq!(out_ab.conflicts, out_ba.conflicts);
    assert!(validate_tree(&out_ab.tree).is_ok());

    assert_eq!(
        blobs.get(&out_ab.tree["crlf.txt"].blob).expect("crlf"),
        b"ONE-A\r\ntwo\r\nthree\r\nFOUR-B\r\n"
    );
    assert_eq!(
        blobs.get(&out_ab.tree["no_eof_nl.txt"].blob).expect("eof"),
        b"HEAD-A\nmid1\nmid2\nTAIL-B"
    );
    assert_eq!(
        blobs.get(&out_ab.tree["repeated.txt"].blob).expect("rep"),
        b"start-a\n---\n---\n---\nend-b\n"
    );
    assert_eq!(
        blobs.get(&out_ab.tree["zh_auto.txt"].blob).expect("zh"),
        "第一章（甲修订）\n第二章\n第三章\n第四章（乙修订）\n".as_bytes()
    );
    assert_eq!(
        blobs.get(&out_ab.tree["adjacent.txt"].blob).expect("adj"),
        b"l1\nl2-alice\nl3\nl4\n"
    );
    assert!(out_ab.tree.contains_key("Docs/a.txt"));
    assert!(out_ab.tree.contains_key("Docs/b.txt"));
    assert!(out_ab.tree.contains_key("Docs/dup.txt"));
    assert!(!out_ab.tree.contains_key("docs/b.txt"));
    assert!(out_ab.tree.contains_key("caf\u{00e9}.txt"));
    assert!(!out_ab.tree.contains_key("cafe\u{0301}.txt"));

    // Pinned MERGE_ALGO_V1 golden hashes (including CRLF, no-EOF-NL, repeated lines,
    // CJK, adjacent edits, directory case unification + same-path collision, and macOS NFC vs NFD).
    assert_eq!(MERGE_ALGO_V1, 1);
    assert_eq!(
        out_ab.tree_hash,
        "81263b6004a3ee5f7f3636c3e8380c57e026db9bde8ae76c04fbd9b45eef8564"
    );
    assert_eq!(out_ab.conflicts.len(), 4);
    assert_eq!(
        out_ab
            .conflicts
            .iter()
            .map(|c| (c.path.as_str(), c.kind, c.id.as_str()))
            .collect::<Vec<_>>(),
        vec![
            (
                "Docs/dup.txt",
                ConflictKind::CaseCollision,
                "066ddefd3859edaca9dc1fe9bc4417820fccf60c8dd935bee0e55d8799ed4b27",
            ),
            (
                "zh_conflict.txt",
                ConflictKind::TextConflict,
                "1992e19a5dbaabfbb1d422152f5d53ca9ab0155857be9a980495494492b7f43b",
            ),
            (
                "caf\u{00e9}.txt",
                ConflictKind::CaseCollision,
                "a5d081d2c0bed8275692f5d50b6cfef4caddad4f936567d3a814f7bf4b90d23a",
            ),
            (
                "adjacent.txt",
                ConflictKind::TextConflict,
                "f6bb1111c317c7b7b73e12f716f2326a9b05d9237ad41703a7617fd582b343cb",
            ),
        ]
    );
}

#[test]
fn large_text_exceeding_byte_or_line_limit_falls_back_deterministically_to_conflict() {
    use super::merge::MergeSide;

    let origin_a = EntryOrigin {
        record_id: "a".repeat(64),
        author: "alice".into(),
        agent: "dev".into(),
    };
    let origin_b = EntryOrigin {
        record_id: "b".repeat(64),
        author: "bob".into(),
        agent: "bob-dev".into(),
    };
    let mut blobs = BlobStore::new();

    let pad = "x".repeat(MAX_TEXT_MERGE_BYTES);
    let base_big = format!("top\n{pad}\nbot\n").into_bytes();
    let left_big = format!("TOP-A\n{pad}\nbot\n").into_bytes();
    let right_big = format!("top\n{pad}\nBOT-B\n").into_bytes();

    let mid_lines = "m\n".repeat(MAX_TEXT_MERGE_LINES - 1);
    let base_many = format!("top\n{mid_lines}bot\n").into_bytes();
    let left_many = format!("TOP-A\n{mid_lines}bot\n").into_bytes();
    let right_many = format!("top\n{mid_lines}BOT-B\n").into_bytes();

    let origin_base = EntryOrigin {
        record_id: "0".repeat(64),
        author: "alice".into(),
        agent: "dev".into(),
    };
    let mut base = Tree::new();
    let mut left = Tree::new();
    let mut right = Tree::new();
    let mut bo = BTreeMap::new();
    let mut lo = BTreeMap::new();
    let mut ro = BTreeMap::new();

    for (path, b, l, r) in [
        ("big_bytes.txt", base_big, left_big, right_big),
        ("many_lines.txt", base_many, left_many, right_many),
    ] {
        base.insert(
            path.into(),
            FileEntry {
                blob: blobs.put(b),
                executable: false,
            },
        );
        bo.insert(path.into(), origin_base.clone());
        left.insert(
            path.into(),
            FileEntry {
                blob: blobs.put(l),
                executable: false,
            },
        );
        right.insert(
            path.into(),
            FileEntry {
                blob: blobs.put(r),
                executable: false,
            },
        );
        lo.insert(path.into(), origin_a.clone());
        ro.insert(path.into(), origin_b.clone());
    }

    let out_ab = merge_trees(
        MergeSide {
            tree: &base,
            origins: &bo,
            provenance: None,
            tip_origin: &origin_base,
        },
        MergeSide {
            tree: &left,
            origins: &lo,
            provenance: None,
            tip_origin: &origin_a,
        },
        MergeSide {
            tree: &right,
            origins: &ro,
            provenance: None,
            tip_origin: &origin_b,
        },
        &mut blobs,
    )
    .expect("merge large");
    let out_ba = merge_trees(
        MergeSide {
            tree: &base,
            origins: &bo,
            provenance: None,
            tip_origin: &origin_base,
        },
        MergeSide {
            tree: &right,
            origins: &ro,
            provenance: None,
            tip_origin: &origin_b,
        },
        MergeSide {
            tree: &left,
            origins: &lo,
            provenance: None,
            tip_origin: &origin_a,
        },
        &mut blobs,
    )
    .expect("merge large rev");

    assert_eq!(out_ab.tree_hash, out_ba.tree_hash);
    assert_eq!(out_ab.conflicts, out_ba.conflicts);
    assert_eq!(out_ab.conflicts.len(), 2);
    for path in ["big_bytes.txt", "many_lines.txt"] {
        assert_eq!(out_ab.tree[path].blob, left[path].blob);
        let c = out_ab
            .conflicts
            .iter()
            .find(|c| c.path == path && c.kind == ConflictKind::TextConflict)
            .expect("whole-file text conflict");
        assert_eq!(
            c.other.entry.as_ref().map(|e| &e.blob),
            Some(&right[path].blob)
        );
    }
}
