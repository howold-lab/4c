use super::*;
use crate::HomeLayout;
use crate::instance_identity::InstanceIdentity;
use crate::shared_group::Roster;

pub(super) struct TestMember {
    pub(super) handle: String,
    pub(super) identity: InstanceIdentity,
    _dir: tempfile::TempDir,
}

pub(super) fn new_member(name: &str) -> TestMember {
    let dir = tempfile::tempdir().expect("tempdir");
    let home = HomeLayout::from_path(dir.path().to_path_buf()).expect("home");
    let identity = InstanceIdentity::load_or_create(&home).expect("identity");
    TestMember {
        handle: name.to_owned(),
        identity,
        _dir: dir,
    }
}

pub(super) fn make_roster(owner: &TestMember, peers: &[&TestMember]) -> Roster {
    let mut roster = Roster::create(
        "g_ws_test",
        &owner.identity.public_key_b64,
        &owner.handle,
        "d",
    );
    for peer in peers {
        let (handle, _) = roster
            .admit(&peer.identity.public_key_b64, &peer.handle)
            .expect("admit");
        assert_eq!(handle, peer.handle);
    }
    roster.sign(&owner.identity).expect("sign roster");
    roster
}

pub(super) fn put_file(
    engine: &mut WorkspaceEngine,
    tree: &mut Tree,
    path: &str,
    bytes: &[u8],
    exec: bool,
) -> String {
    let blob = engine.blobs_mut().put(bytes.to_vec());
    tree.insert(
        path.to_owned(),
        FileEntry {
            blob: blob.clone(),
            executable: exec,
        },
    );
    blob
}

pub(super) fn sync_all(src: &WorkspaceEngine, dst: &mut WorkspaceEngine) {
    dst.blobs_mut().extend_from(src.blobs());
    for proof in src.equivocation_proofs() {
        let _ = dst.import_equivocation_proof(proof).expect("import proof");
    }
    if let Some(cutoffs) = src.cutoffs().cloned()
        && dst.cutoffs().is_none_or(|cur| cutoffs.epoch > cur.epoch)
    {
        dst.apply_workspace_cutoffs(cutoffs).expect("apply cutoffs");
    }
    for header in src.voided_headers() {
        let _ = dst
            .import_voided_header(header)
            .expect("import voided header");
    }
    for rec in src.active_records() {
        let _ = dst.import_record(rec);
    }
}

pub(super) fn save_on(
    engine: &mut WorkspaceEngine,
    identity: &InstanceIdentity,
    author: &str,
    agent: &str,
    base_heads: Vec<String>,
    tree: Tree,
    resolved_conflicts: Vec<String>,
) -> SaveRecord {
    match engine
        .create_save(
            identity,
            SaveRequest {
                author: author.into(),
                agent: agent.into(),
                base_heads,
                tree,
                resolved_conflicts,
                confirm_mass_delete: false,
            },
        )
        .expect("create_save")
    {
        SaveDecision::Saved(r) => r,
        SaveDecision::NeedsConfirmation(reason) => panic!("unexpected guard: {reason:?}"),
    }
}

#[test]
fn counterexamples_1_2_3_stale_dir_siblings_and_double_sign() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let roster = make_roster(&alice, &[&bob]);

    // Counterexample 1: stale working dir saves without overwriting newer peer changes.
    {
        let mut e_alice = WorkspaceEngine::new(roster.clone()).expect("alice");
        let mut e_bob = WorkspaceEngine::new(roster.clone()).expect("bob");
        let mut t0 = Tree::new();
        for (p, c) in [("a", "1"), ("b", "1"), ("c", "1"), ("d", "1")] {
            put_file(&mut e_alice, &mut t0, p, c.as_bytes(), false);
        }
        let r0_id = record_id(&save_on(
            &mut e_alice,
            &alice.identity,
            "alice",
            "lead",
            vec![],
            t0,
            vec![],
        ));
        sync_all(&e_alice, &mut e_bob);

        let mut tb = e_bob.head_state().expect("bob").tree;
        put_file(&mut e_bob, &mut tb, "a", b"BOB", false);
        put_file(&mut e_bob, &mut tb, "new", b"BOB", false);
        let rb = save_on(
            &mut e_bob,
            &bob.identity,
            "bob",
            "bob-dev",
            vec![r0_id.clone()],
            tb,
            vec![],
        );

        let dir = tempfile::tempdir().expect("dir");
        for (p, c) in [("a", "1"), ("b", "ALICE"), ("c", "1"), ("d", "1")] {
            std::fs::write(dir.path().join(p), c).expect("write");
        }
        e_alice.blobs_mut().extend_from(e_bob.blobs());
        e_alice.import_record(rb).expect("import bob");
        let out = e_alice
            .create_save_from_dir(
                &alice.identity,
                "alice",
                "lead",
                vec![r0_id],
                dir.path(),
                vec![],
                false,
            )
            .expect("stale dir save");
        assert!(matches!(out.decision, SaveDecision::Saved(_)));
        let merged = e_alice.head_state().expect("merged");
        assert!(merged.conflicts.is_empty());
        assert_eq!(
            e_alice.blobs().get(&merged.tree["a"].blob).expect("a"),
            b"BOB"
        );
        assert_eq!(
            e_alice.blobs().get(&merged.tree["b"].blob).expect("b"),
            b"ALICE"
        );
        assert_eq!(
            e_alice.blobs().get(&merged.tree["new"].blob).expect("new"),
            b"BOB"
        );
    }

    // Counterexample 2: sibling agents of same member do not overwrite each other.
    {
        let mut e = WorkspaceEngine::new(roster.clone()).expect("engine");
        let mut t0 = Tree::new();
        put_file(&mut e, &mut t0, "a", b"1", false);
        put_file(&mut e, &mut t0, "b", b"1", false);
        let bid = record_id(&save_on(
            &mut e,
            &alice.identity,
            "alice",
            "lead",
            vec![],
            t0,
            vec![],
        ));
        let mut t1 = e.tree_at_heads(std::slice::from_ref(&bid)).expect("base");
        put_file(&mut e, &mut t1, "a", b"AGENT1", false);
        let r1 = save_on(
            &mut e,
            &alice.identity,
            "alice",
            "lead",
            vec![bid.clone()],
            t1,
            vec![],
        );
        let mut t2 = e.tree_at_heads(std::slice::from_ref(&bid)).expect("base");
        put_file(&mut e, &mut t2, "b", b"AGENT2", false);
        let r2 = save_on(
            &mut e,
            &alice.identity,
            "alice",
            "helper",
            vec![bid],
            t2,
            vec![],
        );
        assert_eq!(r2.prev, record_id(&r1));
        assert!(!e.is_causal_ancestor(&record_id(&r1), &record_id(&r2)));
        let state = e.head_state().expect("merged");
        assert!(state.conflicts.is_empty());
        assert_eq!(e.blobs().get(&state.tree["a"].blob).expect("a"), b"AGENT1");
        assert_eq!(e.blobs().get(&state.tree["b"].blob).expect("b"), b"AGENT2");
    }

    // Counterexample 3: double sign with third-party child converges in all arrival orders.
    {
        let mut x = WorkspaceEngine::new(roster.clone()).expect("x");
        let mut y = WorkspaceEngine::new(roster.clone()).expect("y");
        let mut z = WorkspaceEngine::new(roster).expect("z");
        let mut ta1 = Tree::new();
        put_file(&mut x, &mut ta1, "a", b"one", false);
        let a1 = seal_record(
            &alice.identity,
            record::SealParams {
                group_id: "g_ws_test",
                author: "alice",
                agent: "lead",
                seq: 1,
                prev: "",
                parents: vec![],
                tree: ta1,
                resolved_conflicts: vec![],
            },
        )
        .expect("a1");
        let mut ta2 = Tree::new();
        put_file(&mut x, &mut ta2, "a", b"two", false);
        let a2 = seal_record(
            &alice.identity,
            record::SealParams {
                group_id: "g_ws_test",
                author: "alice",
                agent: "lead",
                seq: 1,
                prev: "",
                parents: vec![],
                tree: ta2,
                resolved_conflicts: vec![],
            },
        )
        .expect("a2");
        x.import_record(a1.clone()).expect("x a1");
        let mut tb1 = x.head_state().expect("x").tree;
        put_file(&mut x, &mut tb1, "bob", b"work", false);
        let b1 = save_on(
            &mut x,
            &bob.identity,
            "bob",
            "bob-dev",
            vec![record_id(&a1)],
            tb1,
            vec![],
        );
        assert!(matches!(
            x.import_record(a2.clone()).expect("x a2"),
            ImportOutcome::Equivocated(_)
        ));

        let bl = x.blobs().clone();
        y.blobs_mut().extend_from(&bl);
        z.blobs_mut().extend_from(&bl);
        y.import_record(a1.clone()).expect("y a1");
        assert!(matches!(
            y.import_record(a2.clone()).expect("y a2"),
            ImportOutcome::Equivocated(_)
        ));
        assert!(matches!(
            y.import_record(b1.clone()).expect("y b1"),
            ImportOutcome::Accepted { .. }
        ));
        assert!(matches!(
            z.import_record(b1).expect("z b1"),
            ImportOutcome::Waiting { .. }
        ));
        z.import_record(a1).expect("z a1");
        assert!(matches!(
            z.import_record(a2).expect("z a2"),
            ImportOutcome::Equivocated(_)
        ));

        let sx = x.head_state().expect("sx");
        assert_eq!(sx.tree_hash, y.head_state().expect("sy").tree_hash);
        assert_eq!(sx.tree_hash, z.head_state().expect("sz").tree_hash);
        assert!(y.waiting_records().is_empty());
        assert!(z.waiting_records().is_empty());
    }
}

#[test]
fn counterexample_4_late_joiner_syncs_voided_successor_without_stalling() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let roster = make_roster(&alice, &[&bob]);

    // Case A: Equivocation at alice#1 voids alice#2; bob built on alice#2.
    let mut x = WorkspaceEngine::new(roster.clone()).expect("x");
    let mut y = WorkspaceEngine::new(roster.clone()).expect("y");
    let mut ta1 = Tree::new();
    put_file(&mut x, &mut ta1, "a", b"one", false);
    let a1 = seal_record(
        &alice.identity,
        record::SealParams {
            group_id: "g_ws_test",
            author: "alice",
            agent: "lead",
            seq: 1,
            prev: "",
            parents: vec![],
            tree: ta1,
            resolved_conflicts: vec![],
        },
    )
    .expect("a1");
    let mut ta2 = Tree::new();
    put_file(&mut x, &mut ta2, "a", b"two", false);
    let a2 = seal_record(
        &alice.identity,
        record::SealParams {
            group_id: "g_ws_test",
            author: "alice",
            agent: "lead",
            seq: 1,
            prev: "",
            parents: vec![],
            tree: ta2,
            resolved_conflicts: vec![],
        },
    )
    .expect("a2");

    x.import_record(a1.clone()).expect("x a1");
    let mut t_s2 = x.head_state().expect("x").tree;
    put_file(&mut x, &mut t_s2, "n", b"2", false);
    let s2 = save_on(
        &mut x,
        &alice.identity,
        "alice",
        "lead",
        vec![record_id(&a1)],
        t_s2,
        vec![],
    );
    let mut t_b1 = x.head_state().expect("x").tree;
    put_file(&mut x, &mut t_b1, "bob", b"work", false);
    let _b1 = save_on(
        &mut x,
        &bob.identity,
        "bob",
        "bob-dev",
        vec![record_id(&s2)],
        t_b1,
        vec![],
    );
    assert!(matches!(
        x.import_record(a2).expect("x a2"),
        ImportOutcome::Equivocated(_)
    ));

    // Late joiner `y` receives ONLY what `x` still holds (proofs + voided headers + active records).
    sync_all(&x, &mut y);
    assert!(y.waiting_records().is_empty());
    let sx = x.head_state().expect("sx");
    let sy = y.head_state().expect("sy");
    assert_eq!(sx.tree_hash, sy.tree_hash);
    assert_eq!(sx.tree, sy.tree);
    assert_eq!(sx.conflicts, sy.conflicts);

    // Also verify forged/non-voided header cannot be injected as a voided header.
    let mut clean = WorkspaceEngine::new(roster.clone()).expect("clean");
    let mut tc = Tree::new();
    put_file(&mut clean, &mut tc, "ok.txt", b"ok\n", false);
    let r_ok = save_on(
        &mut clean,
        &alice.identity,
        "alice",
        "lead",
        vec![],
        tc,
        vec![],
    );
    assert!(matches!(
        clean.import_voided_header(header_of(&r_ok)),
        Err(WorkspaceError::InvalidProof(_))
    ));

    // Case B: Cutoff voids bob#1 and bob#2; alice built on bob#2; late joiner syncs from x.
    let mut cx = WorkspaceEngine::new(roster.clone()).expect("cx");
    let mut cy = WorkspaceEngine::new(roster.clone()).expect("cy");
    let mut t0 = Tree::new();
    put_file(&mut cx, &mut t0, "base.txt", b"v0\n", false);
    let r0 = save_on(
        &mut cx,
        &alice.identity,
        "alice",
        "lead",
        vec![],
        t0,
        vec![],
    );
    let mut tb1 = cx.head_state().expect("cx").tree;
    put_file(&mut cx, &mut tb1, "b1.txt", b"1\n", false);
    let b1 = save_on(
        &mut cx,
        &bob.identity,
        "bob",
        "bob-dev",
        vec![record_id(&r0)],
        tb1,
        vec![],
    );
    let mut tb2 = cx.head_state().expect("cx").tree;
    put_file(&mut cx, &mut tb2, "b2.txt", b"2\n", false);
    let b2 = save_on(
        &mut cx,
        &bob.identity,
        "bob",
        "bob-dev",
        vec![record_id(&b1)],
        tb2,
        vec![],
    );
    let mut ta_after = cx.head_state().expect("cx").tree;
    put_file(&mut cx, &mut ta_after, "a_after.txt", b"ok\n", false);
    save_on(
        &mut cx,
        &alice.identity,
        "alice",
        "lead",
        vec![record_id(&b2)],
        ta_after,
        vec![],
    );

    let mut cutoffs = WorkspaceCutoffs::create(&roster, 1, [("bob".to_owned(), 0u64)].into());
    cutoffs.sign(&alice.identity).expect("sign cutoffs");
    cx.apply_workspace_cutoffs(cutoffs).expect("apply cutoffs");

    sync_all(&cx, &mut cy);
    assert!(cy.waiting_records().is_empty());
    assert_eq!(
        cx.head_state().expect("scx").tree_hash,
        cy.head_state().expect("scy").tree_hash
    );
}

#[test]
fn counterexample_5_folder_case_rename_unifies_directory_without_dropping_files() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let roster = make_roster(&alice, &[&bob]);

    // 40 iterations with distinct record_ids: renaming docs/ (20 files) -> Docs/ while bob adds
    // docs/new MUST keep all 21 files under one unified directory with 0 conflicts every time!
    for k in 0..40usize {
        let mut e = WorkspaceEngine::new(roster.clone()).expect("engine");
        let mut base = Tree::new();
        for i in 0..20 {
            put_file(
                &mut e,
                &mut base,
                &format!("docs/{i:02}"),
                format!("v{i}").as_bytes(),
                false,
            );
        }
        let r0 = record_id(&save_on(
            &mut e,
            &alice.identity,
            "alice",
            "lead",
            vec![],
            base.clone(),
            vec![],
        ));

        let mut renamed = Tree::new();
        for i in 0..20 {
            put_file(
                &mut e,
                &mut renamed,
                &format!("Docs/{i:02}"),
                format!("v{i}").as_bytes(),
                false,
            );
        }
        match e
            .create_save(
                &alice.identity,
                SaveRequest {
                    author: "alice".into(),
                    agent: "lead".into(),
                    base_heads: vec![r0.clone()],
                    tree: renamed,
                    resolved_conflicts: vec![],
                    confirm_mass_delete: true,
                },
            )
            .expect("rename save")
        {
            SaveDecision::Saved(_) => {}
            SaveDecision::NeedsConfirmation(r) => panic!("unexpected: {r:?}"),
        }

        let mut added = base;
        put_file(
            &mut e,
            &mut added,
            "docs/new",
            format!("n{k}").as_bytes(),
            false,
        );
        save_on(
            &mut e,
            &bob.identity,
            "bob",
            "bob-dev",
            vec![r0],
            added,
            vec![],
        );

        let st = e.head_state().expect("merged");
        assert_eq!(st.tree.len(), 21, "run {k} dropped files");
        assert!(st.conflicts.is_empty(), "run {k} had unexpected conflicts");
        assert!(st.tree.contains_key("Docs/new"));
        assert!(validate_tree(&st.tree).is_ok());
    }

    // When two DIFFERENT files land on the exact same unified path (`Docs/dup` vs `docs/dup`),
    // only that single colliding file produces a CaseCollision conflict; sibling files stay intact.
    let mut e = WorkspaceEngine::new(roster).expect("engine");
    let mut base = Tree::new();
    put_file(&mut e, &mut base, "docs/keep.txt", b"k\n", false);
    let r0 = record_id(&save_on(
        &mut e,
        &alice.identity,
        "alice",
        "lead",
        vec![],
        base,
        vec![],
    ));

    let mut ta = Tree::new();
    put_file(&mut e, &mut ta, "Docs/keep.txt", b"k\n", false);
    put_file(&mut e, &mut ta, "Docs/only_a.txt", b"a\n", false);
    put_file(&mut e, &mut ta, "Docs/dup.txt", b"from-a\n", false);
    save_on(
        &mut e,
        &alice.identity,
        "alice",
        "lead",
        vec![r0.clone()],
        ta,
        vec![],
    );

    let mut tb = Tree::new();
    put_file(&mut e, &mut tb, "docs/keep.txt", b"k\n", false);
    put_file(&mut e, &mut tb, "docs/only_b.txt", b"b\n", false);
    put_file(&mut e, &mut tb, "docs/dup.txt", b"from-b\n", false);
    save_on(
        &mut e,
        &bob.identity,
        "bob",
        "bob-dev",
        vec![r0],
        tb,
        vec![],
    );

    let st = e.head_state().expect("merged dup");
    assert_eq!(st.tree.len(), 4);
    assert_eq!(st.conflicts.len(), 1);
    assert_eq!(st.conflicts[0].kind, ConflictKind::CaseCollision);
    assert!(validate_tree(&st.tree).is_ok());
}

#[test]
fn counterexample_6_cutoff_bridges_ancestors_without_undoing_downstream_saves() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let roster = make_roster(&alice, &[&bob]);

    // 40 runs: r1 (alice) -> b1 (bob) -> r2 (alice edits `f` and deletes `gone`).
    // Cutting off bob at 0 must bridge r2 -> r1 so r2 stays descendant of r1 every single time!
    for k in 0..40usize {
        let mut e = WorkspaceEngine::new(roster.clone()).expect("engine");
        let mut t1 = Tree::new();
        put_file(&mut e, &mut t1, "f", b"old", false);
        put_file(&mut e, &mut t1, "gone", b"x", false);
        put_file(&mut e, &mut t1, "k", b"1", false);
        let r1 = record_id(&save_on(
            &mut e,
            &alice.identity,
            "alice",
            "lead",
            vec![],
            t1,
            vec![],
        ));

        let mut tb = e.head_state().expect("e").tree;
        put_file(&mut e, &mut tb, "z", b"z", false);
        let b1 = record_id(&save_on(
            &mut e,
            &bob.identity,
            "bob",
            "bob-dev",
            vec![r1.clone()],
            tb,
            vec![],
        ));

        let v2 = format!("alice v2 {k}");
        let mut t2 = Tree::new();
        put_file(&mut e, &mut t2, "f", v2.as_bytes(), false);
        put_file(&mut e, &mut t2, "k", b"1", false);
        put_file(&mut e, &mut t2, "z", b"z", false);
        let r2 = record_id(&save_on(
            &mut e,
            &alice.identity,
            "alice",
            "lead",
            vec![b1],
            t2,
            vec![],
        ));

        let mut cutoffs = WorkspaceCutoffs::create(&roster, 1, [("bob".to_owned(), 0u64)].into());
        cutoffs.sign(&alice.identity).expect("sign cutoffs");
        e.apply_workspace_cutoffs(cutoffs).expect("apply cutoffs");

        assert!(e.is_causal_ancestor(&r1, &r2));
        let st = e.head_state().expect("st");
        assert!(st.conflicts.is_empty(), "run {k} unexpected conflicts");
        assert_eq!(st.heads, vec![r2]);
        assert_eq!(e.blobs().get(&st.tree["f"].blob).expect("f"), v2.as_bytes());
        assert!(
            !st.tree.contains_key("gone"),
            "run {k} resurrected deleted file"
        );
    }
}

#[test]
fn signed_records_and_independent_workspace_cutoffs() {
    let alice = new_member("alice");
    let bob = new_member("bob");
    let charlie = new_member("charlie");
    let roster = make_roster(&alice, &[&bob]);

    let mut e_alice = WorkspaceEngine::new(roster.clone()).expect("alice");
    let mut e_bob = WorkspaceEngine::new(roster.clone()).expect("bob");

    let mut tree1 = Tree::new();
    put_file(&mut e_alice, &mut tree1, "a.txt", b"v1\n", false);
    let rec1 = save_on(
        &mut e_alice,
        &alice.identity,
        "alice",
        "dev",
        vec![],
        tree1.clone(),
        vec![],
    );
    e_bob.blobs_mut().extend_from(e_alice.blobs());

    let mut tampered = rec1.clone();
    tampered.agent = "other".into();
    assert!(matches!(
        e_bob.import_record(tampered),
        Err(WorkspaceError::BadSignature { .. })
    ));

    let mut wrong_group = rec1.clone();
    wrong_group.group_id = "g_other".into();
    assert!(matches!(
        e_bob.import_record(wrong_group),
        Err(WorkspaceError::WrongGroup { .. })
    ));

    let mut wrong_algo = rec1.clone();
    wrong_algo.algo = 99;
    assert!(matches!(
        e_bob.import_record(wrong_algo),
        Err(WorkspaceError::UnsupportedAlgorithm(99))
    ));

    for (id, author, agent, check) in [
        (&charlie.identity, "charlie", "user", "unknown"),
        (&charlie.identity, "alice", "user", "impersonation"),
        (&bob.identity, "bob", "dev", "bad_agent"),
    ] {
        let rec = seal_record(
            id,
            record::SealParams {
                group_id: "g_ws_test",
                author,
                agent,
                seq: 1,
                prev: "",
                parents: vec![],
                tree: tree1.clone(),
                resolved_conflicts: vec![],
            },
        )
        .expect("seal");
        let err = e_bob.import_record(rec).expect_err(check);
        match check {
            "unknown" => assert!(matches!(err, WorkspaceError::UnknownAuthor(_))),
            "impersonation" => assert!(matches!(err, WorkspaceError::Impersonation(_))),
            _ => assert!(matches!(err, WorkspaceError::UnauthorizedAgent { .. })),
        }
    }

    let mut tree2 = tree1.clone();
    put_file(&mut e_alice, &mut tree2, "a.txt", b"v2\n", false);
    let rec2 = save_on(
        &mut e_alice,
        &alice.identity,
        "alice",
        "dev",
        vec![record_id(&rec1)],
        tree2,
        vec![],
    );
    e_bob.blobs_mut().extend_from(e_alice.blobs());
    assert!(matches!(
        e_bob.import_record_strict(rec2),
        Err(WorkspaceError::Gap {
            seq: 2,
            expected: 1,
            ..
        })
    ));
    e_bob.import_record(rec1.clone()).expect("rec1");

    let broken_prev = seal_record(
        &alice.identity,
        record::SealParams {
            group_id: "g_ws_test",
            author: "alice",
            agent: "dev",
            seq: 2,
            prev: &"0".repeat(64),
            parents: vec![record_id(&rec1)],
            tree: tree1.clone(),
            resolved_conflicts: vec![],
        },
    )
    .expect("broken prev");
    assert!(matches!(
        e_bob.import_record(broken_prev),
        Err(WorkspaceError::BrokenChain { .. })
    ));

    // Chat `roster.remove(bob, final_seq=0)` does NOT truncate workspace records.
    let mut chat_removed_roster = roster;
    chat_removed_roster
        .remove("bob", 0)
        .expect("remove bob chat");
    chat_removed_roster
        .sign(&alice.identity)
        .expect("sign roster");
    e_alice
        .apply_roster(chat_removed_roster.clone())
        .expect("apply roster");

    let bob_r1 = save_on(
        &mut e_bob,
        &bob.identity,
        "bob",
        "bob-coder",
        vec![record_id(&rec1)],
        tree1.clone(),
        vec![],
    );
    let mut tree_b2 = tree1;
    put_file(&mut e_bob, &mut tree_b2, "b.txt", b"seq2\n", false);
    let bob_r2 = save_on(
        &mut e_bob,
        &bob.identity,
        "bob",
        "bob-coder",
        vec![record_id(&bob_r1)],
        tree_b2,
        vec![],
    );

    let mut cutoffs =
        WorkspaceCutoffs::create(&chat_removed_roster, 1, [("bob".into(), 1u64)].into());
    assert!(cutoffs.sign(&bob.identity).is_err());
    cutoffs.sign(&alice.identity).expect("owner signs");
    e_alice
        .apply_workspace_cutoffs(cutoffs.clone())
        .expect("cutoffs alice");
    e_alice.blobs_mut().extend_from(e_bob.blobs());
    assert!(matches!(
        e_alice.import_record(bob_r1).expect("b1"),
        ImportOutcome::Accepted { .. }
    ));
    assert!(matches!(
        e_alice.import_record(bob_r2.clone()),
        Err(WorkspaceError::RemovedAuthor {
            seq: 2,
            final_seq: 1,
            ..
        })
    ));

    e_bob.apply_roster(chat_removed_roster).expect("bob roster");
    e_bob.apply_workspace_cutoffs(cutoffs).expect("bob cutoffs");
    sync_all(&e_alice, &mut e_bob);
    assert_eq!(
        e_alice.head_state().expect("a").tree_hash,
        e_bob.head_state().expect("b").tree_hash
    );
    assert!(e_alice.voided_record_ids().contains(&record_id(&bob_r2)));
}
