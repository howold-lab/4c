//! Merge rules, conflict resolution persistence, scan_dir safety guards, and provenance
//! regression tests for Shared Workspace v2.
use super::tests::{make_roster, new_member, put_file, save_on, sync_all};
use super::*;

#[test]
fn three_way_merge_covers_all_auto_and_conflict_rules_including_nfc_and_parent_dirs() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let roster = make_roster(&alice, &[&bob]);

    let mut e_alice = WorkspaceEngine::new(roster.clone()).expect("alice");
    let mut e_bob = WorkspaceEngine::new(roster).expect("bob");

    let mut base = Tree::new();
    put_file(
        &mut e_alice,
        &mut base,
        "lines.txt",
        b"line1\nline2\nline3\nline4\nline5\n",
        false,
    );
    put_file(&mut e_alice, &mut base, "same.txt", b"hello\n", false);
    put_file(&mut e_alice, &mut base, "delmod.txt", b"original\n", false);
    put_file(&mut e_alice, &mut base, "bin.dat", &[0u8, 1, 2, 3], false);
    put_file(
        &mut e_alice,
        &mut base,
        "script.sh",
        b"#!/bin/sh\necho hi\n",
        false,
    );
    let r0_id = record_id(&save_on(
        &mut e_alice,
        &alice.identity,
        "alice",
        "dev",
        vec![],
        base,
        vec![],
    ));
    sync_all(&e_alice, &mut e_bob);

    let mut t_alice = e_alice.head_state().expect("a").tree;
    put_file(&mut e_alice, &mut t_alice, "alice_only.txt", b"a\n", false);
    put_file(
        &mut e_alice,
        &mut t_alice,
        "lines.txt",
        b"LINE1-ALICE\nline2\nline3\nline4\nline5\n",
        false,
    );
    let blob_same_a = put_file(
        &mut e_alice,
        &mut t_alice,
        "same.txt",
        b"from alice\n",
        false,
    );
    t_alice.remove("delmod.txt");
    let blob_bin_a = put_file(
        &mut e_alice,
        &mut t_alice,
        "bin.dat",
        &[0u8, 9, 9, 9],
        false,
    );
    t_alice.get_mut("script.sh").expect("script").executable = true;
    let blob_swap_file = put_file(&mut e_alice, &mut t_alice, "swap", b"i am a file\n", false);
    let blob_dir_a = put_file(&mut e_alice, &mut t_alice, "Docs/a.txt", b"dir A\n", false);
    let blob_nfc = put_file(
        &mut e_alice,
        &mut t_alice,
        "caf\u{00e9}.txt",
        b"nfc\n",
        false,
    );
    save_on(
        &mut e_alice,
        &alice.identity,
        "alice",
        "dev",
        vec![r0_id.clone()],
        t_alice,
        vec![],
    );

    let mut t_bob = e_bob.head_state().expect("b").tree;
    put_file(&mut e_bob, &mut t_bob, "bob_only.txt", b"b\n", false);
    put_file(
        &mut e_bob,
        &mut t_bob,
        "lines.txt",
        b"line1\nline2\nline3\nline4\nLINE5-BOB\n",
        false,
    );
    let blob_same_b = put_file(&mut e_bob, &mut t_bob, "same.txt", b"from bob\n", false);
    let blob_delmod_b = put_file(
        &mut e_bob,
        &mut t_bob,
        "delmod.txt",
        b"bob modified\n",
        false,
    );
    let blob_bin_b = put_file(&mut e_bob, &mut t_bob, "bin.dat", &[0u8, 7, 7, 7], false);
    put_file(
        &mut e_bob,
        &mut t_bob,
        "script.sh",
        b"#!/bin/sh\necho hello world\n",
        false,
    );
    let blob_swap_d1 = put_file(&mut e_bob, &mut t_bob, "swap/a.txt", b"dir file 1\n", false);
    let blob_swap_d2 = put_file(&mut e_bob, &mut t_bob, "swap/b.txt", b"dir file 2\n", false);
    let blob_dir_b = put_file(&mut e_bob, &mut t_bob, "docs/b.txt", b"dir B\n", false);
    let blob_nfd = put_file(&mut e_bob, &mut t_bob, "cafe\u{0301}.txt", b"nfd\n", false);
    save_on(
        &mut e_bob,
        &bob.identity,
        "bob",
        "bob-dev",
        vec![r0_id],
        t_bob,
        vec![],
    );

    sync_all(&e_alice, &mut e_bob);
    sync_all(&e_bob, &mut e_alice);

    let sa = e_alice.head_state().expect("merged a");
    let sb = e_bob.head_state().expect("merged b");
    assert_eq!(sa.tree_hash, sb.tree_hash);
    assert_eq!(sa.tree, sb.tree);
    assert_eq!(sa.conflicts, sb.conflicts);
    assert!(validate_tree(&sa.tree).is_ok());

    assert_eq!(
        e_alice
            .blobs()
            .get(&sa.tree["lines.txt"].blob)
            .expect("lines"),
        b"LINE1-ALICE\nline2\nline3\nline4\nLINE5-BOB\n"
    );
    assert!(sa.tree["script.sh"].executable);
    assert_eq!(
        e_alice
            .blobs()
            .get(&sa.tree["script.sh"].blob)
            .expect("script"),
        b"#!/bin/sh\necho hello world\n"
    );
    assert_eq!(sa.tree["delmod.txt"].blob, blob_delmod_b);
    let unified_has_both = (sa.tree.contains_key("Docs/a.txt")
        && sa.tree.contains_key("Docs/b.txt"))
        || (sa.tree.contains_key("docs/a.txt") && sa.tree.contains_key("docs/b.txt"));
    assert!(unified_has_both);
    assert_ne!(
        sa.tree.contains_key("caf\u{00e9}.txt"),
        sa.tree.contains_key("cafe\u{0301}.txt")
    );

    for blob in [
        blob_same_a,
        blob_same_b,
        blob_delmod_b,
        blob_bin_a,
        blob_bin_b,
        blob_swap_file,
        blob_swap_d1,
        blob_swap_d2,
        blob_dir_a,
        blob_dir_b,
        blob_nfc,
        blob_nfd,
    ] {
        assert!(e_alice.content_is_recoverable(&blob).expect("rec a"));
        assert!(e_bob.content_is_recoverable(&blob).expect("rec b"));
    }
}

#[test]
fn conflict_persists_across_unrelated_saves_and_clears_when_resolved() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let charlie = new_member("charlie");
    let roster = make_roster(&alice, &[&bob, &charlie]);

    let mut e_a = WorkspaceEngine::new(roster.clone()).expect("a");
    let mut e_b = WorkspaceEngine::new(roster.clone()).expect("b");
    let mut e_c = WorkspaceEngine::new(roster).expect("c");

    let mut base = Tree::new();
    put_file(&mut e_a, &mut base, "x.txt", b"v0\n", false);
    let r0_id = record_id(&save_on(
        &mut e_a,
        &alice.identity,
        "alice",
        "dev",
        vec![],
        base,
        vec![],
    ));
    sync_all(&e_a, &mut e_b);
    sync_all(&e_a, &mut e_c);

    let mut ta = e_a.head_state().expect("a").tree;
    put_file(&mut e_a, &mut ta, "x.txt", b"alice\n", false);
    save_on(
        &mut e_a,
        &alice.identity,
        "alice",
        "dev",
        vec![r0_id.clone()],
        ta,
        vec![],
    );

    let mut tb = e_b.head_state().expect("b").tree;
    put_file(&mut e_b, &mut tb, "x.txt", b"bob\n", false);
    save_on(
        &mut e_b,
        &bob.identity,
        "bob",
        "bob-dev",
        vec![r0_id],
        tb,
        vec![],
    );

    sync_all(&e_a, &mut e_c);
    sync_all(&e_b, &mut e_c);
    let c_before = e_c.head_state().expect("c merged");
    assert_eq!(c_before.conflicts.len(), 1);
    let cid = c_before.conflicts[0].id.clone();

    let mut tc = c_before.tree;
    put_file(&mut e_c, &mut tc, "other.txt", b"hi\n", false);
    save_on(
        &mut e_c,
        &charlie.identity,
        "charlie",
        "charlie-dev",
        c_before.heads,
        tc,
        vec![],
    );
    assert_eq!(e_c.head_state().expect("c after").conflicts.len(), 1);

    sync_all(&e_b, &mut e_a);
    sync_all(&e_c, &mut e_a);
    let a_merged = e_a.head_state().expect("a merged");
    let mut t_res = a_merged.tree;
    put_file(&mut e_a, &mut t_res, "x.txt", b"alice+bob\n", false);
    save_on(
        &mut e_a,
        &alice.identity,
        "alice",
        "dev",
        a_merged.heads,
        t_res,
        vec![cid],
    );

    sync_all(&e_a, &mut e_b);
    sync_all(&e_c, &mut e_b);
    sync_all(&e_a, &mut e_c);
    let sa = e_a.head_state().expect("sa");
    assert!(sa.conflicts.is_empty());
    assert_eq!(sa.tree_hash, e_b.head_state().expect("sb").tree_hash);
    assert_eq!(sa.tree_hash, e_c.head_state().expect("sc").tree_hash);
}

#[test]
fn scan_dir_guards_tracked_symlinks_non_utf8_and_non_unix_exec_inheritance() {
    let exec_true = FileEntry {
        blob: "0".repeat(64),
        executable: true,
    };
    let exec_false = FileEntry {
        blob: "0".repeat(64),
        executable: false,
    };
    assert!(resolve_scanned_executable(None, Some(&exec_true)));
    assert!(!resolve_scanned_executable(None, Some(&exec_false)));
    assert!(!resolve_scanned_executable(None, None));
    assert!(!resolve_scanned_executable(Some(false), Some(&exec_true)));

    let alice = new_member("alice");
    let bob = new_member("bob");
    let roster = make_roster(&alice, &[&bob]);
    let mut e_a = WorkspaceEngine::new(roster.clone()).expect("a");
    let mut e_b = WorkspaceEngine::new(roster).expect("b");

    let dir = tempfile::tempdir().expect("dir");
    for i in 0..10 {
        std::fs::write(
            dir.path().join(format!("f{i}.txt")),
            format!("content {i}\n"),
        )
        .expect("w");
    }
    let init_out = e_a
        .create_save_from_dir(
            &alice.identity,
            "alice",
            "dev",
            vec![],
            dir.path(),
            vec![],
            false,
        )
        .expect("init");
    let r0 = match init_out.decision {
        SaveDecision::Saved(r) => r,
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };
    let mut base_heads = vec![record_id(&r0)];
    let orig_f2_blob = e_a.head_state().expect("a").tree["f2.txt"].blob.clone();

    #[cfg(unix)]
    {
        std::fs::remove_file(dir.path().join("f2.txt")).expect("rm f2");
        std::os::unix::fs::symlink(dir.path().join("f0.txt"), dir.path().join("f2.txt"))
            .expect("sym f2");
        std::os::unix::fs::symlink(dir.path().join("f0.txt"), dir.path().join("untracked_link"))
            .expect("sym untracked");
        let sym_out = e_a
            .create_save_from_dir(
                &alice.identity,
                "alice",
                "dev",
                base_heads.clone(),
                dir.path(),
                vec![],
                false,
            )
            .expect("sym save");
        let r_sym = match sym_out.decision {
            SaveDecision::Saved(r) => r,
            SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
        };
        assert_eq!(r_sym.tree["f2.txt"].blob, orig_f2_blob);
        assert!(!r_sym.tree.contains_key("untracked_link"));
        assert_eq!(
            sym_out.skipped,
            vec![
                SkippedEntry {
                    path: "f2.txt".into(),
                    reason: SkipReason::Symlink
                },
                SkippedEntry {
                    path: "untracked_link".into(),
                    reason: SkipReason::Symlink
                },
            ]
        );
        base_heads = vec![record_id(&r_sym)];
        std::fs::remove_file(dir.path().join("f2.txt")).expect("rm sym");
        std::fs::remove_file(dir.path().join("untracked_link")).expect("rm sym2");
        std::fs::write(dir.path().join("f2.txt"), "content 2\n").expect("restore f2");
    }

    #[cfg(unix)]
    {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let bad_name = OsStr::from_bytes(b"non_utf8_\xff.txt");
        if std::fs::write(dir.path().join(bad_name), b"bad").is_ok() {
            let mut blobs = BlobStore::new();
            let scan = match scan_dir(dir.path(), None, &mut blobs).expect("scan") {
                SaveDecision::Saved(s) => s,
                SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
            };
            assert!(
                scan.skipped
                    .iter()
                    .any(|e| e.reason == SkipReason::InvalidUtf8Path)
            );
            assert!(!scan.tree.keys().any(|k| k.starts_with("non_utf8_")));
            let _ = std::fs::remove_file(dir.path().join(bad_name));
        }
    }

    std::fs::remove_file(dir.path().join("f0.txt")).expect("rm 0");
    std::fs::remove_file(dir.path().join("f1.txt")).expect("rm 1");
    let r1 = match e_a
        .create_save_from_dir(
            &alice.identity,
            "alice",
            "dev",
            base_heads.clone(),
            dir.path(),
            vec![],
            false,
        )
        .expect("small del")
        .decision
    {
        SaveDecision::Saved(r) => r,
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };
    base_heads = vec![record_id(&r1)];
    sync_all(&e_a, &mut e_b);
    assert_eq!(e_b.head_state().expect("b").tree.len(), 8);

    let before = e_a.active_records().len();
    assert!(matches!(
        e_a.create_save_from_dir(
            &alice.identity,
            "alice",
            "dev",
            base_heads.clone(),
            &dir.path().join("nope"),
            vec![],
            false
        )
        .expect("missing")
        .decision,
        SaveDecision::NeedsConfirmation(DeleteGuardReason::WorkspaceMissing { .. })
    ));
    for i in 2..7 {
        std::fs::remove_file(dir.path().join(format!("f{i}.txt"))).expect("rm");
    }
    assert!(matches!(
        e_a.create_save_from_dir(
            &alice.identity,
            "alice",
            "dev",
            base_heads.clone(),
            dir.path(),
            vec![],
            false
        )
        .expect("mass")
        .decision,
        SaveDecision::NeedsConfirmation(DeleteGuardReason::MassDelete {
            deleted_count: 5,
            previous_count: 8,
            ..
        })
    ));
    for i in 7..10 {
        std::fs::remove_file(dir.path().join(format!("f{i}.txt"))).expect("rm");
    }
    assert!(matches!(
        e_a.create_save_from_dir(
            &alice.identity,
            "alice",
            "dev",
            base_heads.clone(),
            dir.path(),
            vec![],
            false
        )
        .expect("all")
        .decision,
        SaveDecision::NeedsConfirmation(DeleteGuardReason::AllFilesDeleted { previous_count: 8 })
    ));
    assert_eq!(e_a.active_records().len(), before);

    assert!(matches!(
        e_a.create_save_from_dir(
            &alice.identity,
            "alice",
            "dev",
            base_heads,
            dir.path(),
            vec![],
            true
        )
        .expect("confirmed")
        .decision,
        SaveDecision::Saved(_)
    ));
    sync_all(&e_a, &mut e_b);
    assert!(e_b.head_state().expect("empty").tree.is_empty());
}

#[test]
fn provenance_prevents_silent_overwrite_on_revert_double_agree_and_orthogonal_exec_conflict() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let charlie = new_member("charlie");
    let roster = make_roster(&alice, &[&bob, &charlie]);

    // Case 1: two concurrent branches independently set executable=false, get merged together,
    // while one branch reverts only its own false->true without seeing the other branch.
    // Merging must emit a ModeConflict rather than silently dropping the unseen false edit.
    let mut e = WorkspaceEngine::new(roster.clone()).expect("e1");
    let mut t0 = Tree::new();
    put_file(
        &mut e,
        &mut t0,
        "scripts/run.sh",
        b"#!/bin/sh\necho ok\n",
        true,
    );
    let r0 = match e
        .create_save(
            &alice.identity,
            SaveRequest {
                author: "alice".into(),
                agent: "dev".into(),
                base_heads: vec![],
                tree: t0.clone(),
                resolved_conflicts: vec![],
                confirm_mass_delete: true,
            },
        )
        .expect("r0")
    {
        SaveDecision::Saved(r) => record_id(&r),
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };

    let mut t_false = t0.clone();
    put_file(
        &mut e,
        &mut t_false,
        "scripts/run.sh",
        b"#!/bin/sh\necho ok\n",
        false,
    );
    let bob_false = match e
        .create_save(
            &bob.identity,
            SaveRequest {
                author: "bob".into(),
                agent: "bob-a".into(),
                base_heads: vec![r0.clone()],
                tree: t_false.clone(),
                resolved_conflicts: vec![],
                confirm_mass_delete: true,
            },
        )
        .expect("bob false")
    {
        SaveDecision::Saved(r) => record_id(&r),
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };
    let charlie_false = match e
        .create_save(
            &charlie.identity,
            SaveRequest {
                author: "charlie".into(),
                agent: "charlie-a".into(),
                base_heads: vec![r0],
                tree: t_false.clone(),
                resolved_conflicts: vec![],
                confirm_mass_delete: true,
            },
        )
        .expect("charlie false")
    {
        SaveDecision::Saved(r) => record_id(&r),
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };

    let mut t_merged = t_false;
    put_file(&mut e, &mut t_merged, "note.txt", b"merged\n", false);
    let _merged_false = match e
        .create_save(
            &bob.identity,
            SaveRequest {
                author: "bob".into(),
                agent: "bob-a".into(),
                base_heads: vec![bob_false.clone(), charlie_false],
                tree: t_merged,
                resolved_conflicts: vec![],
                confirm_mass_delete: true,
            },
        )
        .expect("merged false")
    {
        SaveDecision::Saved(r) => record_id(&r),
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };

    let _bob_revert = match e
        .create_save(
            &bob.identity,
            SaveRequest {
                author: "bob".into(),
                agent: "bob-b".into(),
                base_heads: vec![bob_false],
                tree: t0,
                resolved_conflicts: vec![],
                confirm_mass_delete: true,
            },
        )
        .expect("bob revert")
    {
        SaveDecision::Saved(r) => record_id(&r),
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };

    let st1 = e.head_state().expect("st1");
    assert!(
        st1.conflicts
            .iter()
            .any(|c| c.path == "scripts/run.sh" && c.kind == ConflictKind::ModeConflict),
        "must report ModeConflict instead of silently overwriting unseen concurrent false edit"
    );

    // Case 2: orthogonal content edit + conflicting executable toggle under multi-LCA base.
    let mut e2 = WorkspaceEngine::new(roster).expect("e2");
    let mut s0 = Tree::new();
    put_file(
        &mut e2,
        &mut s0,
        "src/main.rs",
        b"line1\nline2\nline3\n",
        false,
    );
    let base_id = match e2
        .create_save(
            &alice.identity,
            SaveRequest {
                author: "alice".into(),
                agent: "dev".into(),
                base_heads: vec![],
                tree: s0.clone(),
                resolved_conflicts: vec![],
                confirm_mass_delete: true,
            },
        )
        .expect("s0")
    {
        SaveDecision::Saved(r) => record_id(&r),
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };

    let mut s_true = s0.clone();
    put_file(
        &mut e2,
        &mut s_true,
        "src/main.rs",
        b"line1\nline2\nline3\n",
        true,
    );
    let bob_true = match e2
        .create_save(
            &bob.identity,
            SaveRequest {
                author: "bob".into(),
                agent: "bob-a".into(),
                base_heads: vec![base_id.clone()],
                tree: s_true.clone(),
                resolved_conflicts: vec![],
                confirm_mass_delete: true,
            },
        )
        .expect("bob true")
    {
        SaveDecision::Saved(r) => record_id(&r),
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };
    let mut s_charlie = s0;
    put_file(
        &mut e2,
        &mut s_charlie,
        "src/main.rs",
        b"line1-c\nline2\nline3\n",
        false,
    );
    let _charlie_edit = match e2
        .create_save(
            &charlie.identity,
            SaveRequest {
                author: "charlie".into(),
                agent: "charlie-a".into(),
                base_heads: vec![bob_true],
                tree: s_charlie,
                resolved_conflicts: vec![],
                confirm_mass_delete: true,
            },
        )
        .expect("charlie edit")
    {
        SaveDecision::Saved(r) => record_id(&r),
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };
    let _alice_true = match e2
        .create_save(
            &alice.identity,
            SaveRequest {
                author: "alice".into(),
                agent: "dev".into(),
                base_heads: vec![base_id],
                tree: s_true,
                resolved_conflicts: vec![],
                confirm_mass_delete: true,
            },
        )
        .expect("alice true")
    {
        SaveDecision::Saved(r) => record_id(&r),
        SaveDecision::NeedsConfirmation(_) => panic!("unexpected"),
    };

    let st2 = e2.head_state().expect("st2");
    assert_eq!(
        e2.blobs().get(&st2.tree["src/main.rs"].blob).expect("blob"),
        b"line1-c\nline2\nline3\n"
    );
    assert!(
        st2.conflicts
            .iter()
            .any(|c| c.path == "src/main.rs" && c.kind == ConflictKind::ModeConflict),
        "must preserve ModeConflict when content merges cleanly alongside conflicting exec edits"
    );
}
