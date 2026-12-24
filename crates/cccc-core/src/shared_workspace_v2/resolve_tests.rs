use super::checkout::{Deletions, Options, Report, Step, step};
use super::checkout_tests::{Side, exchange, pair};
use super::resolve::{Keep, Merged, OpenConflict, compare, merge, open_conflicts, resolve};
use super::types::{ConflictKind, WorkspaceError};
use std::fs;
use std::time::Duration;

fn open(side: &mut Side) -> Vec<OpenConflict> {
    open_conflicts(side.store.as_mut().unwrap()).unwrap()
}

fn settle(side: &mut Side, conflict: &OpenConflict, keep: Keep) -> Result<(), WorkspaceError> {
    let (identity, author) = (&side.member.identity, &side.member.handle);
    let seen = conflict.seen();
    let store = side.store.as_mut().unwrap();
    resolve(
        store,
        identity,
        author,
        &conflict.record.id,
        seen.as_deref(),
        keep,
    )
}

/// Both change `file` without knowing of each other.
fn clash(file: &str) -> (Side, Side) {
    let (mut a, mut b) = pair();
    a.write(file, "start\n");
    exchange(&mut a, &mut b);
    a.write(file, "from alice\n");
    b.write(file, "from bob\n");
    exchange(&mut a, &mut b);
    exchange(&mut a, &mut b);
    assert_eq!(a.read(file), b.read(file));
    (a, b)
}

#[test]
fn either_member_settles_a_conflict_for_both() {
    for keep in [Keep::Current, Keep::Other, Keep::Both] {
        let (mut a, mut b) = clash("docs/notes.md");
        let conflict = open(&mut b).remove(0);
        assert_eq!(open(&mut a), std::slice::from_ref(&conflict));
        let now = b.read("docs/notes.md").unwrap();
        let other = if now == "from bob\n" {
            "from alice\n"
        } else {
            "from bob\n"
        };
        let diff = compare(b.store.as_mut().unwrap(), &conflict.record.id)
            .unwrap()
            .1
            .unwrap();
        assert!(
            diff.contains(&format!("-{now}")) && diff.contains(&format!("+{other}")),
            "{diff}"
        );

        settle(&mut b, &conflict, keep).unwrap();
        exchange(&mut a, &mut b);
        exchange(&mut a, &mut b);
        let author = &conflict.record.other.origin.author;
        for side in [&mut a, &mut b] {
            assert_eq!(open(side), []);
            let kept = if keep == Keep::Other { other } else { &now };
            assert_eq!(side.read("docs/notes.md").as_deref(), Some(kept));
            let second = side.read(&format!("docs/notes ({author}).md"));
            assert_eq!(second.as_deref(), (keep == Keep::Both).then_some(other));
        }
    }
}

#[test]
fn a_file_that_changed_since_the_person_looked_is_not_replaced() {
    let (mut a, mut b) = clash("notes.md");
    let conflict = open(&mut b).remove(0);
    b.write("notes.md", "newer\n");
    b.run(false);
    let result = settle(&mut b, &conflict, Keep::Other);
    assert!(matches!(result, Err(WorkspaceError::Changed)), "{result:?}");
    exchange(&mut a, &mut b);
    assert_eq!(a.read("notes.md").as_deref(), Some("newer\n"));
}

#[test]
fn the_same_choice_at_once_is_one_choice() {
    for keep in [Keep::Both, Keep::Current, Keep::Other] {
        let (mut a, mut b) = clash("notes.md");
        let conflict = open(&mut a).remove(0);
        settle(&mut a, &conflict, keep).unwrap();
        settle(&mut b, &conflict, keep).unwrap();
        exchange(&mut a, &mut b);
        exchange(&mut a, &mut b);
        assert_eq!((open(&mut a), open(&mut b)), (vec![], vec![]));
        assert_eq!(a.read("notes.md"), b.read("notes.md"));
        let files = |side: &Side| fs::read_dir(&side.checkout.root).unwrap().count();
        assert_eq!(files(&a), files(&b));
        assert_eq!(files(&a), if keep == Keep::Both { 2 } else { 1 });
    }
}

#[test]
fn a_deletion_against_an_edit_offers_both_ways_out() {
    for keep in [Keep::Current, Keep::Other] {
        let (mut a, mut b) = pair();
        a.write("a", "1");
        a.write("b", "1");
        exchange(&mut a, &mut b);
        fs::remove_file(a.path("a")).unwrap();
        b.write("a", "2");
        exchange(&mut a, &mut b);
        exchange(&mut a, &mut b);
        let conflict = open(&mut a).remove(0);
        assert_eq!(conflict.record.kind, ConflictKind::DeleteModify);
        assert!(!conflict.can_keep_both());
        let other = conflict.record.other.entry.is_some();
        settle(&mut a, &conflict, keep).unwrap();
        exchange(&mut a, &mut b);
        exchange(&mut a, &mut b);
        let there = if keep == Keep::Other {
            other
        } else {
            conflict.now.is_some()
        };
        for side in [&mut a, &mut b] {
            assert_eq!(open(side), []);
            assert_eq!(side.read("a").is_some(), there);
        }
    }
}

#[test]
fn a_file_and_a_folder_of_one_name_can_both_stay() {
    let (mut a, mut b) = pair();
    a.write("start", "1");
    exchange(&mut a, &mut b);
    a.write("x", "file");
    b.write("x/one.md", "folder 1");
    b.write("x/two.md", "folder 2");
    exchange(&mut a, &mut b);
    exchange(&mut a, &mut b);
    assert!(!open(&mut a).is_empty());
    while let Some(conflict) = open(&mut a).pop() {
        let refused = settle(&mut a, &conflict, Keep::Other);
        assert!(matches!(refused, Err(WorkspaceError::Malformed(_))));
        settle(&mut a, &conflict, Keep::Both).unwrap();
    }
    exchange(&mut a, &mut b);
    exchange(&mut a, &mut b);
    for side in [&a, &b] {
        let mut found = Vec::new();
        let mut dirs = vec![side.checkout.root.clone()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    found.push(fs::read_to_string(path).unwrap());
                }
            }
        }
        found.sort();
        assert_eq!(found, ["1", "file", "folder 1", "folder 2"]);
    }
}

fn run(side: &mut Side, deletions: Deletions<'_>) -> Step {
    report(side, deletions).step
}

fn report(side: &mut Side, deletions: Deletions<'_>) -> Report {
    let options = Options {
        quiet: Duration::ZERO,
        deletions,
    };
    step(
        side.store.as_mut().unwrap(),
        &side.member.identity,
        &side.member.handle,
        &mut side.checkout,
        &mut side.watch,
        &options,
    )
    .unwrap()
}

#[test]
fn held_deletions_can_be_undone() {
    // Most files, all of them, and the folder itself.
    for gone in 0..3 {
        let (mut a, mut b) = pair();
        for i in 0..10 {
            a.write(&format!("dir/{i}"), &format!("{i}"));
        }
        exchange(&mut a, &mut b);
        match gone {
            0 => (0..8).for_each(|i| fs::remove_file(b.path(&format!("dir/{i}"))).unwrap()),
            1 => fs::remove_dir_all(b.path("dir")).unwrap(),
            _ => fs::remove_dir_all(&b.checkout.root).unwrap(),
        }
        if gone == 0 {
            b.write("dir/9", "edited");
        }
        assert!(matches!(run(&mut b, Deletions::Hold), Step::Held(_)));
        run(&mut b, Deletions::Restore);
        assert_eq!(run(&mut b, Deletions::Hold), Step::Current);
        exchange(&mut a, &mut b);
        for side in [&a, &b] {
            for i in 0..9 {
                assert_eq!(side.read(&format!("dir/{i}")), Some(format!("{i}")));
            }
            let last = if gone == 0 { "edited" } else { "9" };
            assert_eq!(side.read("dir/9").as_deref(), Some(last));
        }
    }
}

#[test]
fn only_the_deletions_the_person_agreed_to_go() {
    let (mut a, mut b) = pair();
    for i in 0..10 {
        a.write(&format!("{i}"), &format!("{i}"));
    }
    exchange(&mut a, &mut b);
    (0..6).for_each(|i| fs::remove_file(b.path(&format!("{i}"))).unwrap());
    let held = report(&mut b, Deletions::Hold);
    assert!(matches!(held.step, Step::Held(_)));
    let agreed = Deletions::Confirm(held.missing.as_deref());
    // As many files, but not the same ones.
    b.write("5", "5");
    fs::remove_file(b.path("6")).unwrap();
    assert!(matches!(run(&mut b, agreed), Step::Held(_)));
    b.write("6", "6");
    fs::remove_file(b.path("5")).unwrap();
    assert_eq!(run(&mut b, agreed), Step::Current);
    exchange(&mut a, &mut b);
    assert_eq!((a.read("5"), a.read("6").as_deref()), (None, Some("6")));
}

#[test]
fn opposite_choices_at_once_never_drop_a_version() {
    // Text, or a deletion against an edit.
    for deletion in [false, true] {
        for (one, two) in [
            (Keep::Other, Keep::Current),
            (Keep::Other, Keep::Both),
            (Keep::Current, Keep::Other),
        ] {
            if deletion && two == Keep::Both {
                continue;
            }
            let (mut a, mut b) = pair();
            a.write("notes.md", "start");
            a.write("rest", "1");
            exchange(&mut a, &mut b);
            a.write("notes.md", "from alice");
            if deletion {
                fs::remove_file(b.path("notes.md")).unwrap();
            } else {
                b.write("notes.md", "from bob");
            }
            exchange(&mut a, &mut b);
            exchange(&mut a, &mut b);
            let conflict = open(&mut a).remove(0);
            settle(&mut a, &conflict, one).unwrap();
            settle(&mut b, &conflict, two).unwrap();
            exchange(&mut a, &mut b);
            exchange(&mut a, &mut b);
            let left = open(&mut a);
            assert_eq!(left, open(&mut b));
            assert_eq!(left.len(), 1, "{deletion} {one:?} {two:?}");
            // The next choice ends it.
            settle(&mut b, &left[0], Keep::Current).unwrap();
            exchange(&mut a, &mut b);
            assert_eq!((open(&mut a), open(&mut b)), (vec![], vec![]));
            assert_eq!(a.read("notes.md"), b.read("notes.md"));
            assert!(a.read("notes.md").is_some());
        }
    }
}

#[test]
fn keeping_a_version_does_not_clash_with_work_that_goes_on() {
    let (mut a, mut b) = clash("notes.md");
    let conflict = open(&mut a).remove(0);
    settle(&mut a, &conflict, Keep::Current).unwrap();
    b.write("notes.md", "bob goes on");
    exchange(&mut a, &mut b);
    exchange(&mut a, &mut b);
    assert_eq!((open(&mut a), open(&mut b)), (vec![], vec![]));
    assert_eq!(a.read("notes.md").as_deref(), Some("bob goes on"));
}

#[test]
fn a_version_can_be_kept_after_a_folder_took_its_name() {
    let (mut a, mut b) = clash("notes");
    fs::remove_file(b.path("notes")).unwrap();
    b.write("notes/one.md", "folder");
    exchange(&mut a, &mut b);
    let conflict = open(&mut a).remove(0);
    let other = conflict.record.other.origin.author.clone();
    assert!(!conflict.can_swap() && conflict.can_keep_both());
    settle(&mut a, &conflict, Keep::Both).unwrap();
    exchange(&mut a, &mut b);
    exchange(&mut a, &mut b);
    assert_eq!(open(&mut b), []);
    let kept = b.read(&format!("notes ({other})"));
    assert_eq!(kept, Some(format!("from {other}\n")));
    assert_eq!(b.read("notes/one.md").as_deref(), Some("folder"));
}

#[test]
fn taking_the_other_version_by_hand_settles_the_conflict_for_good() {
    for deletion in [false, true] {
        let (mut a, mut b) = pair();
        a.write("notes.md", "start");
        a.write("rest", "1");
        exchange(&mut a, &mut b);
        a.write("notes.md", "from alice");
        if deletion {
            fs::remove_file(b.path("notes.md")).unwrap();
        } else {
            b.write("notes.md", "from bob");
        }
        exchange(&mut a, &mut b);
        exchange(&mut a, &mut b);
        if deletion {
            fs::remove_file(a.path("notes.md")).unwrap();
        } else if a.read("notes.md").as_deref() == Some("from bob") {
            a.write("notes.md", "from alice");
        } else {
            a.write("notes.md", "from bob");
        }
        exchange(&mut a, &mut b);
        assert_eq!((open(&mut a), open(&mut b)), (vec![], vec![]));
        b.write("notes.md", "something new");
        exchange(&mut a, &mut b);
        assert_eq!((open(&mut a), open(&mut b)), (vec![], vec![]));
    }
}

#[test]
fn an_agent_merges_both_versions_while_others_go_on() {
    let (mut a, mut b) = clash("f");
    let conflict = open(&mut b).remove(0);
    let heads = b.store.as_ref().unwrap().engine().heads().to_vec();
    // Saved after the agent got its copies.
    a.write("later", "alice goes on\n");
    exchange(&mut a, &mut b);
    exchange(&mut a, &mut b);
    let result = Merged::File(b"from alice and bob\n".to_vec());
    let (identity, author) = (&b.member.identity, &b.member.handle);
    let store = b.store.as_mut().unwrap();
    let id = &conflict.record.id;
    merge(
        store,
        identity,
        author,
        "bob-dev",
        &heads,
        id,
        result.clone(),
    )
    .unwrap();
    let again = merge(store, identity, author, "bob-dev", &heads, id, result);
    assert!(matches!(again, Err(WorkspaceError::Changed)));
    exchange(&mut a, &mut b);
    exchange(&mut a, &mut b);
    for side in [&mut a, &mut b] {
        assert_eq!(side.read("f").as_deref(), Some("from alice and bob\n"));
        assert_eq!(side.read("later").as_deref(), Some("alice goes on\n"));
        assert!(open(side).is_empty());
    }
}
