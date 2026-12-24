use super::checkout_tests::{Side, exchange, pair};
use super::history::{Change, Detail, Kind, Page, To, change, history, restore};
use super::resolve::{Keep, Merged, merge, open_conflicts, resolve};
use super::types::{WorkspaceCutoffs, WorkspaceError};
use std::collections::BTreeMap;
use std::fs;

fn page(side: &mut Side) -> Page {
    history(side.store.as_mut().unwrap(), None, false, 50).unwrap()
}

fn detail(side: &mut Side, id: &str, path: &str) -> Detail {
    change(side.store.as_mut().unwrap(), id, path).unwrap()
}

fn back(
    side: &mut Side,
    id: &str,
    path: Option<&str>,
    to: To,
    now: Option<&str>,
) -> Result<usize, WorkspaceError> {
    let (identity, author) = (&side.member.identity, &side.member.handle);
    let result = restore(
        side.store.as_mut().unwrap(),
        identity,
        author,
        id,
        path,
        to,
        now,
    );
    side.store.as_mut().unwrap().persist().unwrap();
    result
}

fn names(change: &Change) -> Vec<(&str, Kind, bool)> {
    let files = change.files.iter();
    files.map(|f| (f.path.as_str(), f.kind, f.latest)).collect()
}

/// Every file and the open conflicts, as everyone has them.
fn state(side: &mut Side) -> (BTreeMap<String, super::FileEntry>, usize) {
    let main = side
        .store
        .as_mut()
        .unwrap()
        .engine_mut()
        .head_state()
        .unwrap();
    (main.tree, main.conflicts.len())
}

#[test]
fn a_change_can_be_taken_back_for_everyone_and_that_too() {
    let (mut a, mut b) = pair();
    a.write("a.txt", "one\n");
    a.write("b.txt", "one\n");
    exchange(&mut a, &mut b);
    b.write("a.txt", "two\n");
    b.write("new.txt", "new\n");
    fs::remove_file(b.path("b.txt")).unwrap();
    exchange(&mut a, &mut b);

    let seen = page(&mut a);
    let [latest, first] = &seen.changes[..] else {
        panic!("{seen:?}")
    };
    assert_eq!((latest.author.as_str(), latest.merged), ("bob", false));
    assert_eq!(
        names(latest),
        [
            ("a.txt", Kind::Changed, true),
            ("b.txt", Kind::Deleted, true),
            ("new.txt", Kind::Added, true)
        ]
    );
    assert_eq!(first.author, "alice");
    assert!(
        names(first)
            .iter()
            .all(|(_, kind, latest)| *kind == Kind::Added && !latest)
    );
    assert!(latest.received_at.is_some());

    let id = latest.id.clone();
    let shown = detail(&mut a, &id, "a.txt");
    let diff = shown.diff.unwrap();
    assert!(diff.contains("-one") && diff.contains("+two"), "{diff}");
    // Meanwhile someone goes on with the file.
    b.write("a.txt", "three\n");
    exchange(&mut a, &mut b);
    let stale = back(&mut a, &id, Some("a.txt"), To::Before, shown.now.as_deref());
    assert_eq!(stale, Err(WorkspaceError::Changed));
    let stale = back(&mut a, &id, None, To::Before, Some(&seen.version));
    assert_eq!(stale, Err(WorkspaceError::Changed));
    let again = detail(&mut a, &id, "a.txt");
    assert!(!again.file.latest);

    let version = page(&mut a).version;
    assert_eq!(back(&mut a, &id, None, To::Before, Some(&version)), Ok(3));
    exchange(&mut a, &mut b);
    for side in [&a, &b] {
        assert_eq!(side.read("a.txt").as_deref(), Some("one\n"));
        assert_eq!(side.read("b.txt").as_deref(), Some("one\n"));
        assert_eq!(side.read("new.txt"), None);
    }
    // Taking it back is a change like any other.
    let undo = page(&mut b).changes[0].clone();
    assert_eq!(
        (undo.author.as_str(), undo.agent.as_str()),
        ("alice", "user")
    );
    let version = page(&mut b).version;
    assert_eq!(
        back(&mut b, &undo.id, None, To::Before, Some(&version)),
        Ok(3)
    );
    exchange(&mut a, &mut b);
    for side in [&a, &b] {
        assert_eq!(side.read("a.txt").as_deref(), Some("three\n"));
        assert_eq!(side.read("new.txt").as_deref(), Some("new\n"));
    }
    // Nothing to do makes no empty save.
    let id = page(&mut a).changes[0].id.clone();
    let (now, count) = (
        detail(&mut a, &undo.id, "a.txt").now,
        page(&mut a).changes.len(),
    );
    let _ = now;
    let version = page(&mut a).version;
    assert_eq!(
        back(&mut a, &undo.id, None, To::Before, Some(&version)),
        Ok(0)
    );
    assert_eq!(
        (page(&mut a).changes.len(), &page(&mut a).changes[0].id),
        (count, &id)
    );
}

#[test]
fn a_merge_shows_both_versions_and_either_can_come_back() {
    for keep in [false, true] {
        let (mut a, mut b) = pair();
        a.write("f", "start\n");
        exchange(&mut a, &mut b);
        a.write("f", "from alice\n");
        b.write("f", "from bob\n");
        exchange(&mut a, &mut b);
        exchange(&mut a, &mut b);
        let current = a.read("f").unwrap();
        let store = a.store.as_mut().unwrap();
        let conflict = open_conflicts(store).unwrap().remove(0);
        let heads = store.engine().heads().to_vec();
        let (identity, id) = (&a.member.identity, &conflict.record.id);
        if keep {
            let seen = conflict.seen();
            resolve(store, identity, "alice", id, seen.as_deref(), Keep::Current).unwrap();
        } else {
            let both = Merged::File(b"both\n".to_vec());
            merge(store, identity, "alice", "user", &heads, id, both).unwrap();
        }
        store.persist().unwrap();
        exchange(&mut a, &mut b);

        let found = history(b.store.as_mut().unwrap(), None, true, 50).unwrap();
        let [merged] = &found.changes[..] else {
            panic!("only the merge: {found:?}")
        };
        let kind = if keep { Kind::Kept } else { Kind::Changed };
        assert!(merged.merged);
        assert_eq!(names(merged), [("f", kind, true)]);
        let shown = detail(&mut b, &merged.id, "f");
        let other = shown.other.unwrap();
        assert_ne!(other.author, conflict.record.chosen.origin.author);
        let theirs = format!("from {}\n", other.author);
        assert!(other.diff.unwrap().contains(&format!("+{theirs}")));

        let now = shown.now.as_deref();
        assert_eq!(back(&mut b, &merged.id, Some("f"), To::Other, now), Ok(1));
        exchange(&mut a, &mut b);
        assert_eq!(a.read("f").as_deref(), Some(theirs.as_str()));
        let now = detail(&mut a, &merged.id, "f").now;
        assert_eq!(
            back(&mut a, &merged.id, Some("f"), To::Before, now.as_deref()),
            Ok(1)
        );
        exchange(&mut a, &mut b);
        assert_eq!(b.read("f"), Some(current));
        assert_eq!((state(&mut a), state(&mut a).1), (state(&mut b), 0));
    }
}

#[test]
fn pages_hold_every_change_once_and_children_come_before_parents() {
    let (mut a, mut b) = pair();
    for n in 0..6 {
        a.write("a", &format!("{n}\n"));
        b.write("b", &format!("{n}\n"));
        exchange(&mut a, &mut b);
    }
    let all = page(&mut b).changes;
    let (mut found, mut before) = (Vec::new(), None);
    loop {
        let store = b.store.as_mut().unwrap();
        let page = history(store, before.as_deref(), false, 5).unwrap();
        found.extend(page.changes);
        before = page.next;
        if before.is_none() {
            break;
        }
    }
    assert_eq!(found, all);
    assert_eq!(all.len(), 12);
    let engine = b.store.as_ref().unwrap().engine();
    for (at, change) in all.iter().enumerate() {
        for later in &all[at + 1..] {
            assert!(!engine.is_causal_ancestor(&change.id, &later.id));
        }
    }
}

#[test]
fn a_file_does_not_come_back_where_a_folder_is_now() {
    let (mut a, mut b) = pair();
    a.write("x", "file\n");
    a.write("other", "1\n");
    exchange(&mut a, &mut b);
    fs::remove_file(a.path("x")).unwrap();
    exchange(&mut a, &mut b);
    let id = page(&mut a).changes[0].id.clone();
    a.write("x/inside", "kept\n");
    exchange(&mut a, &mut b);
    let result = back(&mut a, &id, Some("x"), To::Before, None);
    assert!(
        matches!(result, Err(WorkspaceError::Malformed(_))),
        "{result:?}"
    );
    exchange(&mut a, &mut b);
    assert_eq!(b.read("x/inside").as_deref(), Some("kept\n"));
}

/// The late saves are only on disk after a restart, and one file holds both members' edits.
#[test]
fn a_folder_gives_up_late_saves_of_a_removed_member_but_keeps_its_own_edits() {
    for restart in [false, true] {
        let (mut a, mut b) = pair();
        let lines = |first: &str, last: &str| format!("{first}\n2\n3\n4\n5\n{last}\n");
        a.write("f", &lines("1", "6"));
        a.write("gone", "kept\n");
        exchange(&mut a, &mut b);
        let last = b.store.as_ref().unwrap().engine().author_seqs();
        let last = last.get("bob").copied().unwrap_or(0);
        a.write("f", &lines("alice", "6"));
        b.write("f", &lines("1", "late"));
        b.write("late", "late\n");
        fs::remove_file(b.path("gone")).unwrap();
        exchange(&mut a, &mut b);
        assert_eq!(a.read("f"), Some(lines("alice", "late")));
        a.write("own", "not saved yet\n");

        let store = a.store.as_mut().unwrap();
        let ends = [("bob".to_owned(), last)].into();
        let mut cutoffs = WorkspaceCutoffs::create(store.engine().roster(), 1, ends);
        cutoffs.sign(&a.member.identity).unwrap();
        store.engine_mut().apply_workspace_cutoffs(cutoffs).unwrap();
        store.persist().unwrap();
        if restart {
            a.reopen();
        }
        for _ in 0..2 {
            a.run(false);
            assert_eq!(a.read("f"), Some(lines("alice", "6")));
            assert_eq!(a.read("late"), None);
            assert_eq!(a.read("gone").as_deref(), Some("kept\n"));
            assert_eq!(a.read("own").as_deref(), Some("not saved yet\n"));
        }
        let latest = page(&mut a).changes[0].clone();
        assert_eq!(names(&latest), [("own", Kind::Added, true)]);
    }
}

/// A long history opens fast. Run with `--release -- --ignored --nocapture`.
#[test]
#[ignore = "measures 1,000 saves of 1,000 files"]
fn a_long_history_opens_fast() {
    let (mut a, _) = pair();
    let mut tree = super::Tree::new();
    let store = a.store.as_mut().unwrap();
    for n in 0..1000 {
        let blob = store
            .engine_mut()
            .blobs_mut()
            .put(format!("{n}").into_bytes());
        let entry = super::FileEntry {
            blob,
            executable: false,
        };
        tree.insert(format!("src/{}/f{n}", n % 20), entry);
    }
    for n in 0..1000 {
        let blob = store
            .engine_mut()
            .blobs_mut()
            .put(format!("v{n}").into_bytes());
        tree.get_mut(&format!("src/{}/f{n}", n % 20)).unwrap().blob = blob;
        let request = super::SaveRequest {
            author: "alice".into(),
            agent: "user".into(),
            base_heads: store.engine().heads().to_vec(),
            tree: tree.clone(),
            resolved_conflicts: Vec::new(),
            confirm_mass_delete: true,
        };
        store
            .engine_mut()
            .create_save(&a.member.identity, request)
            .unwrap();
    }
    store.persist().unwrap();
    for (name, merges) in [("all", false), ("merges", true)] {
        let time = std::time::Instant::now();
        let page = history(store, None, merges, 20).unwrap();
        println!(
            "{name}: {} changes in {:?}",
            page.changes.len(),
            time.elapsed()
        );
    }
}

#[test]
fn an_earlier_removal_that_never_arrived_here_does_not_confuse_the_next() {
    use super::tests::{make_roster, new_member};

    let (alice, bob, carol, dave) = (
        new_member("alice"),
        new_member("bob"),
        new_member("carol"),
        new_member("dave"),
    );
    let roster = make_roster(&alice, &[&bob, &carol, &dave]);
    let (mut a, mut b, mut c, mut d) = (
        Side::new(alice, &roster),
        Side::new(bob, &roster),
        Side::new(carol, &roster),
        Side::new(dave, &roster),
    );
    a.write("f", "start\n");
    a.write("deleted_by_alice", "old content\n");
    a.write("a_edit", "v0\n");
    a.run(false);
    for side in [&mut b, &mut c, &mut d] {
        side.pull(&a);
        side.run(false);
    }

    // 1. Dave makes a late save; Alice sees it and builds alice#2 on top of it
    //    (deleting `deleted_by_alice` and editing `a_edit`), then cuts Dave off at seq 0.
    d.write("dave_late", "from dave\n");
    d.run(false);
    a.pull(&d);
    a.run(false);
    fs::remove_file(a.path("deleted_by_alice")).unwrap();
    a.write("a_edit", "v1 by alice\n");
    a.write("a_after_dave", "ok\n");
    a.run(false);
    let mut c1 = WorkspaceCutoffs::create(
        a.store.as_ref().unwrap().engine().roster(),
        1,
        [("dave".to_owned(), 0)].into(),
    );
    c1.sign(&a.member.identity).unwrap();
    a.store
        .as_mut()
        .unwrap()
        .engine_mut()
        .apply_workspace_cutoffs(c1.clone())
        .unwrap();
    a.store.as_mut().unwrap().persist().unwrap();

    // 2. Carol syncs from Alice AFTER Dave's cutoff: Carol gets epoch-1 cutoffs,
    //    dave#1's voided header, and alice#2 — Carol NEVER has records/<dave#1>.json on disk.
    {
        let c_store = c.store.as_mut().unwrap();
        let a_eng = a.store.as_ref().unwrap().engine();
        c_store.engine_mut().apply_workspace_cutoffs(c1).unwrap();
        for header in a_eng.voided_headers() {
            c_store.engine_mut().import_voided_header(header).unwrap();
        }
        c_store.persist().unwrap();
    }
    c.pull(&a);
    c.run(false);
    assert_eq!(c.read("deleted_by_alice"), None);
    assert_eq!(c.read("a_edit").as_deref(), Some("v1 by alice\n"));

    // 3. Bob makes a late save (from alice#1); Carol receives and checks it out before Bob's cutoff.
    b.write("f", "bob late\n");
    b.write("bob_late", "secret late\n");
    b.run(false);
    c.pull(&b);
    c.run(false);
    assert_eq!(c.read("f").as_deref(), Some("bob late\n"));
    assert_eq!(c.read("bob_late").as_deref(), Some("secret late\n"));
    assert_eq!(c.read("deleted_by_alice"), None);
    assert_eq!(c.read("a_edit").as_deref(), Some("v1 by alice\n"));

    // 4. Alice cuts Bob off at seq 0 (epoch 2) and sends cutoffs to Carol.
    let mut c2 = WorkspaceCutoffs::create(
        a.store.as_ref().unwrap().engine().roster(),
        2,
        [("dave".to_owned(), 0), ("bob".to_owned(), 0)].into(),
    );
    c2.sign(&a.member.identity).unwrap();
    c.store
        .as_mut()
        .unwrap()
        .engine_mut()
        .apply_workspace_cutoffs(c2)
        .unwrap();
    c.store.as_mut().unwrap().persist().unwrap();

    // 5. Carol runs checkout::step — she made NO local edit!
    //    Expected: bob_late disappears, f returns to "start\n", and Carol signs NO save.
    let report = c.run(false);
    assert_eq!(
        report.saved,
        None,
        "Carol edited nothing: f={:?}, bob_late={:?}, deleted_by_alice={:?}, a_edit={:?}",
        c.read("f"),
        c.read("bob_late"),
        c.read("deleted_by_alice"),
        c.read("a_edit")
    );
    assert_eq!(c.read("f").as_deref(), Some("start\n"));
    assert_eq!(c.read("bob_late"), None);
    assert_eq!(c.read("deleted_by_alice"), None);
    assert_eq!(c.read("a_edit").as_deref(), Some("v1 by alice\n"));
}

#[test]
fn an_interrupted_update_and_a_removal_keep_unsaved_edits() {
    use super::checkout_tests::stop_after;

    // 2A: Interrupt while writing Bob's late save into Alice's folder, then apply cutoff + local edit.
    for cut in 0..14 {
        let (mut a, mut b) = pair();
        a.write("f", "1\n2\n3\n4\n5\n6\n");
        a.write("gone", "kept\n");
        exchange(&mut a, &mut b);

        b.write("f", "1\n2\n3\n4\n5\nlate\n");
        b.write("late1", "l1\n");
        b.write("late2", "l2\n");
        fs::remove_file(b.path("gone")).unwrap();
        b.run(false);
        a.pull(&b);

        // Try stopping at step `cut`; if fewer steps exist, break.
        let before_base = a.checkout.base_heads.clone();
        let mut hit = true;
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            stop_after(&mut a, cut);
        }));
        if run.is_err() {
            hit = false;
            a.checkout.base_heads = before_base;
            a.reopen();
        }
        if !hit {
            break;
        }

        // Now cutoff Bob at seq 0, and Alice makes an unsaved local edit.
        let store = a.store.as_mut().unwrap();
        let mut cutoffs =
            WorkspaceCutoffs::create(store.engine().roster(), 1, [("bob".to_owned(), 0)].into());
        cutoffs.sign(&a.member.identity).unwrap();
        store.engine_mut().apply_workspace_cutoffs(cutoffs).unwrap();
        store.persist().unwrap();
        a.reopen();

        a.write("own", "alice unsaved\n");
        for _ in 0..3 {
            a.run(false);
        }
        assert_eq!(
            a.read("own").as_deref(),
            Some("alice unsaved\n"),
            "cut={cut} lost own edit"
        );
        assert_eq!(
            a.read("f").as_deref(),
            Some("1\n2\n3\n4\n5\n6\n"),
            "cut={cut} kept late f"
        );
        assert_eq!(
            a.read("gone").as_deref(),
            Some("kept\n"),
            "cut={cut} lost gone"
        );
        assert_eq!(a.read("late1"), None, "cut={cut} kept late1");
        assert_eq!(a.read("late2"), None, "cut={cut} kept late2");
    }

    // 2B: Alice already holds [bob#1], starts writing [alice#2/carol#1 + bob#1], crashes mid-way,
    //     then receives Bob cutoff + makes unsaved edit.
    for cut in 0..14 {
        use super::tests::{make_roster, new_member};
        let (alice, bob, carol) = (new_member("alice"), new_member("bob"), new_member("carol"));
        let roster = make_roster(&alice, &[&bob, &carol]);
        let (mut a, mut b, mut c) = (
            Side::new(alice, &roster),
            Side::new(bob, &roster),
            Side::new(carol, &roster),
        );
        a.write("f", "1\n2\n3\n4\n5\n6\n");
        a.write("gone", "kept\n");
        a.run(false);
        b.pull(&a);
        b.run(false);
        c.pull(&a);
        c.run(false);

        // Bob makes late save; Carol checks it out.
        b.write("f", "1\n2\n3\n4\n5\nlate\n");
        b.write("late1", "l1\n");
        fs::remove_file(b.path("gone")).unwrap();
        b.run(false);
        c.pull(&b);
        c.run(false);

        // Alice makes a normal save; Carol pulls it and crashes mid write-back.
        a.write("f", "alice\n2\n3\n4\n5\n6\n");
        a.write("from_a", "a\n");
        a.run(false);
        c.pull(&a);
        let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            stop_after(&mut c, cut);
        }));
        if run.is_err() {
            break;
        }

        // Apply cutoff on Carol + restart + unsaved edit.
        let mut cutoffs = WorkspaceCutoffs::create(
            a.store.as_ref().unwrap().engine().roster(),
            1,
            [("bob".to_owned(), 0)].into(),
        );
        cutoffs.sign(&a.member.identity).unwrap();
        c.store
            .as_mut()
            .unwrap()
            .engine_mut()
            .apply_workspace_cutoffs(cutoffs)
            .unwrap();
        c.store.as_mut().unwrap().persist().unwrap();
        c.reopen();

        c.write("own", "carol unsaved\n");
        for _ in 0..3 {
            c.run(false);
        }
        assert_eq!(
            c.read("own").as_deref(),
            Some("carol unsaved\n"),
            "2B cut={cut} lost own"
        );
        assert_eq!(
            c.read("f").as_deref(),
            Some("alice\n2\n3\n4\n5\n6\n"),
            "2B cut={cut} wrong f"
        );
        assert_eq!(
            c.read("from_a").as_deref(),
            Some("a\n"),
            "2B cut={cut} lost from_a"
        );
        assert_eq!(
            c.read("gone").as_deref(),
            Some("kept\n"),
            "2B cut={cut} lost gone"
        );
        assert_eq!(c.read("late1"), None, "2B cut={cut} kept late1");
    }
}

#[test]
fn unsaved_edits_of_late_files_stay() {
    // 3A: User edits a file that Bob deleted in his late save, AND replaces Bob's late file with a folder.
    let (mut a, mut b) = pair();
    a.write("gone", "kept\n");
    a.write("f", "1\n2\n3\n4\n5\n6\n");
    exchange(&mut a, &mut b);

    b.write("f", "1\n2\n3\n4\n5\nlate\n");
    b.write("late", "bob file\n");
    fs::remove_file(b.path("gone")).unwrap();
    b.run(false);
    a.pull(&b);
    a.run(false);
    assert_eq!(a.read("gone"), None);
    assert_eq!(a.read("late").as_deref(), Some("bob file\n"));

    // Before cutoff arrives, Alice recreates `gone` with her own content, edits `f` line 1,
    // and replaces `late` file with folder `late/mine`.
    a.write("gone", "alice brand new\n");
    a.write("f", "alice\n2\n3\n4\n5\nlate\n");
    fs::remove_file(a.path("late")).unwrap();
    a.write("late/mine", "inside folder\n");

    let mut cutoffs = WorkspaceCutoffs::create(
        a.store.as_ref().unwrap().engine().roster(),
        1,
        [("bob".to_owned(), 0)].into(),
    );
    cutoffs.sign(&a.member.identity).unwrap();
    a.store
        .as_mut()
        .unwrap()
        .engine_mut()
        .apply_workspace_cutoffs(cutoffs)
        .unwrap();
    a.store.as_mut().unwrap().persist().unwrap();

    for _ in 0..3 {
        a.run(false);
    }
    assert_eq!(a.read("gone").as_deref(), Some("alice brand new\n"));
    assert_eq!(a.read("late/mine").as_deref(), Some("inside folder\n"));
    assert_eq!(a.read("f").as_deref(), Some("alice\n2\n3\n4\n5\nlate\n"));
}

#[test]
fn going_back_never_overwrites_other_names_or_open_conflicts() {
    // 4A: Case collision on restore (notes.md deleted, Notes.md created, restore notes.md).
    let (mut a, mut b) = pair();
    a.write("notes.md", "v1\n");
    a.write("keep.txt", "k\n");
    exchange(&mut a, &mut b);
    fs::remove_file(a.path("notes.md")).unwrap();
    exchange(&mut a, &mut b);
    let del_id = page(&mut a).changes[0].id.clone();
    a.write("Notes.md", "upper\n");
    exchange(&mut a, &mut b);
    let now = detail(&mut a, &del_id, "notes.md").now;
    let res = back(
        &mut a,
        &del_id,
        Some("notes.md"),
        To::Before,
        now.as_deref(),
    );
    assert!(
        matches!(res, Err(WorkspaceError::Malformed(_))),
        "case collision should be rejected: {res:?}"
    );
    assert_eq!(a.read("Notes.md").as_deref(), Some("upper\n"));

    // 4B: Whole-change restore when 1 of 2 files collides with an existing folder -> atomic reject.
    let (mut a, mut b) = pair();
    a.write("x", "old_x\n");
    a.write("y", "old_y\n");
    exchange(&mut a, &mut b);
    fs::remove_file(a.path("x")).unwrap();
    a.write("y", "new_y\n");
    exchange(&mut a, &mut b);
    let id = page(&mut a).changes[0].id.clone();
    a.write("x/child", "dir\n");
    exchange(&mut a, &mut b);
    let version = page(&mut a).version;
    let res = back(&mut a, &id, None, To::Before, Some(&version));
    assert!(matches!(res, Err(WorkspaceError::Malformed(_))), "{res:?}");
    exchange(&mut a, &mut b);
    assert_eq!(
        b.read("y").as_deref(),
        Some("new_y\n"),
        "y must not be partially restored"
    );
    assert_eq!(b.read("x/child").as_deref(), Some("dir\n"));

    // 4C: Restore a file while it has an OPEN conflict, then resolve the open conflict.
    let (mut a, mut b) = pair();
    a.write("f", "v0\n");
    exchange(&mut a, &mut b);
    a.write("f", "v1\n");
    exchange(&mut a, &mut b);
    let v1_id = page(&mut a).changes[0].id.clone();
    a.write("f", "alice\n");
    b.write("f", "bob\n");
    exchange(&mut a, &mut b);
    exchange(&mut a, &mut b);
    assert_eq!(open_conflicts(a.store.as_mut().unwrap()).unwrap().len(), 1);
    let now = detail(&mut a, &v1_id, "f").now;
    assert_eq!(
        back(&mut a, &v1_id, Some("f"), To::Before, now.as_deref()),
        Ok(1)
    );
    exchange(&mut a, &mut b);
    assert_eq!(a.read("f").as_deref(), Some("v0\n"));
    assert_eq!(b.read("f").as_deref(), Some("v0\n"));
    // Check whether the open conflict is still open and both sides agree on state.
    let c_a = open_conflicts(a.store.as_mut().unwrap()).unwrap();
    let c_b = open_conflicts(b.store.as_mut().unwrap()).unwrap();
    assert_eq!(c_a.len(), c_b.len());
    assert_eq!(state(&mut a), state(&mut b));
}
