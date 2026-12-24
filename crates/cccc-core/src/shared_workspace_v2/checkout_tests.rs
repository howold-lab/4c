//! Real folders on disk, exchanged between separate stores.
use super::checkout::{Checkout, Deletions, Options, Report, Step, Watch, step};
use super::place::tests_hook;
use super::store::WorkspaceStore;
use super::tests::{TestMember, make_roster, new_member};
use super::*;
use crate::shared_group::Roster;
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

pub(super) struct Side {
    pub(super) member: TestMember,
    dir: tempfile::TempDir,
    pub(super) store: Option<WorkspaceStore>,
    pub(super) checkout: Checkout,
    pub(super) watch: Watch,
}

impl Side {
    pub(super) fn new(member: TestMember, roster: &Roster) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("project");
        fs::create_dir(&root).unwrap();
        Self {
            store: Some(WorkspaceStore::open(&dir.path().join("history"), roster.clone()).unwrap()),
            member,
            checkout: Checkout {
                agent: "user".into(),
                root,
                base_heads: vec![],
            },
            watch: Watch::default(),
            dir,
        }
    }
    pub(super) fn run(&mut self, confirm: bool) -> Report {
        self.quiet(confirm, Duration::ZERO)
    }
    pub(super) fn quiet(&mut self, confirm: bool, quiet: Duration) -> Report {
        step(
            self.store.as_mut().unwrap(),
            &self.member.identity,
            &self.member.handle,
            &mut self.checkout,
            &mut self.watch,
            &Options {
                quiet,
                deletions: if confirm {
                    Deletions::Confirm(None)
                } else {
                    Deletions::Hold
                },
            },
        )
        .unwrap()
    }
    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.checkout.root.join(name)
    }
    pub(super) fn write(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    pub(super) fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.path(name)).ok()
    }
    pub(super) fn pull(&mut self, from: &Side) {
        let store = self.store.as_mut().unwrap();
        let other = from.store.as_ref().unwrap().engine();
        for (author, _) in other.author_seqs() {
            let from = store
                .engine()
                .author_seqs()
                .get(&author)
                .map_or(1, |s| s + 1);
            for record in other
                .author_records(&author, from)
                .cloned()
                .collect::<Vec<_>>()
            {
                for entry in record.tree.values() {
                    let bytes = other.blobs().load(&entry.blob).unwrap().to_vec();
                    store.engine_mut().blobs_mut().put(bytes);
                }
                store.engine_mut().import_record(record).unwrap();
            }
        }
        store.persist().unwrap();
    }
    pub(super) fn reopen(&mut self) {
        let roster = self.store.take().unwrap().engine().roster().clone();
        self.store = Some(WorkspaceStore::open(&self.dir.path().join("history"), roster).unwrap());
        self.watch = Watch::default();
    }
}

pub(super) fn pair() -> (Side, Side) {
    let (a, b) = (new_member("alice"), new_member("bob"));
    let roster = make_roster(&a, &[&b]);
    (Side::new(a, &roster), Side::new(b, &roster))
}

pub(super) fn exchange(a: &mut Side, b: &mut Side) {
    a.run(false);
    b.run(false);
    a.pull(b);
    b.pull(a);
    a.run(false);
    b.run(false);
}

#[test]
fn edits_deletions_and_renames_reach_the_other_folder() {
    let (mut a, mut b) = pair();
    for i in 0..60 {
        a.write(&format!("old/{i}.txt"), &format!("file {i}"));
    }
    a.write("README.md", "one\ntwo\nthree\nfour\nfive\n");
    a.write("gone.txt", "bye");
    a.write("Case.txt", "same");
    exchange(&mut a, &mut b);
    assert_eq!(b.read("old/7.txt").as_deref(), Some("file 7"));

    // Both sides change different places. A whole folder rename is not a mass deletion.
    fs::rename(a.path("old"), a.path("new")).unwrap();
    fs::remove_file(a.path("gone.txt")).unwrap();
    fs::rename(a.path("Case.txt"), a.path("case.txt")).unwrap();
    a.write("README.md", "ONE\ntwo\nthree\nfour\nfive\n");
    b.write("README.md", "one\ntwo\nthree\nfour\nFIVE\n");
    b.write("b.txt", "from b");
    exchange(&mut a, &mut b);
    for side in [&a, &b] {
        assert_eq!(
            side.read("README.md").as_deref(),
            Some("ONE\ntwo\nthree\nfour\nFIVE\n")
        );
        assert_eq!(side.read("new/7.txt").as_deref(), Some("file 7"));
        assert_eq!(side.read("b.txt").as_deref(), Some("from b"));
        assert!(!side.path("old").exists() && !side.path("gone.txt").exists());
        let names: Vec<_> = fs::read_dir(&side.checkout.root)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.contains(&"case.txt".to_owned()) && !names.contains(&"Case.txt".to_owned()));
    }
    // Settled: nothing bounces back and forth.
    let heads = a.store.as_ref().unwrap().engine().heads().to_vec();
    exchange(&mut a, &mut b);
    assert_eq!(a.store.as_ref().unwrap().engine().heads(), heads);
}

#[test]
fn a_file_and_a_folder_can_swap_places() {
    let (mut a, mut b) = pair();
    a.write("x", "file");
    a.write("y/one", "1");
    a.write("keep", "k");
    exchange(&mut a, &mut b);
    fs::remove_file(a.path("x")).unwrap();
    a.write("x/inner", "folder now");
    fs::remove_dir_all(a.path("y")).unwrap();
    a.write("y", "file now");
    exchange(&mut a, &mut b);
    assert_eq!(b.read("x/inner").as_deref(), Some("folder now"));
    assert_eq!(b.read("y").as_deref(), Some("file now"));
}

#[test]
fn an_emptied_or_missing_folder_waits_and_a_confirmed_deletion_goes_through() {
    let (mut a, mut b) = pair();
    for i in 0..10 {
        a.write(&format!("{i}"), &format!("{i}"));
    }
    exchange(&mut a, &mut b);
    for i in 0..6 {
        fs::remove_file(b.path(&format!("{i}"))).unwrap();
    }
    assert!(matches!(
        b.run(false).step,
        Step::Held(DeleteGuardReason::MassDelete { .. })
    ));
    a.write("0", "changed meanwhile");
    exchange(&mut a, &mut b);
    assert!(a.path("5").exists() && !b.path("5").exists());
    assert!(b.run(true).saved.is_some());
    exchange(&mut a, &mut b);
    assert!(!a.path("5").exists() && a.path("9").exists());
    // Deleted on one side, edited on the other: the edit survives.
    assert_eq!(a.read("0").as_deref(), Some("changed meanwhile"));
    fs::rename(&b.checkout.root, b.dir.path().join("moved")).unwrap();
    assert!(matches!(
        b.run(false).step,
        Step::Held(DeleteGuardReason::WorkspaceMissing { .. })
    ));
    assert!(!b.checkout.root.exists());
}

#[test]
fn unfinished_edits_stay_local_and_are_never_overwritten() {
    let (mut a, mut b) = pair();
    a.write("f", "1\n2\n3\n4\n5\n");
    exchange(&mut a, &mut b);
    a.write("f", "A\n2\n3\n4\n5\n");
    a.run(false);
    b.write("f", "1\n2\n3\n4\nB\n");
    b.pull(&a);
    let report = b.quiet(false, Duration::from_secs(60));
    assert_eq!((report.step, report.saved), (Step::Editing, None));
    assert_eq!(b.read("f").as_deref(), Some("1\n2\n3\n4\nB\n"));
    b.run(false);
    assert_eq!(b.read("f").as_deref(), Some("A\n2\n3\n4\nB\n"));
}

#[test]
fn private_and_generated_files_stay_local_and_a_peer_cannot_write_them() {
    let (mut a, mut b) = pair();
    for name in [
        ".env",
        "id_rsa",
        "server.pem",
        "node_modules/x/i.js",
        "target/o",
        ".git/config",
    ] {
        a.write(name, "private");
    }
    a.write("ok", "ok");
    exchange(&mut a, &mut b);
    assert!(b.path("ok").exists());
    assert_eq!(fs::read_dir(&b.checkout.root).unwrap().count(), 1);

    // A modified client signs a save that carries a hook.
    let store = a.store.as_mut().unwrap();
    let mut tree = store.engine_mut().head_state().unwrap().tree;
    let blob = store.engine_mut().blobs_mut().put(b"#!/bin/sh\n".to_vec());
    tree.insert(
        ".git/hooks/pre-commit".into(),
        FileEntry {
            blob,
            executable: true,
        },
    );
    let request = SaveRequest {
        author: "alice".into(),
        agent: "user".into(),
        base_heads: store.engine().heads().to_vec(),
        tree,
        resolved_conflicts: vec![],
        confirm_mass_delete: false,
    };
    store
        .engine_mut()
        .create_save(&a.member.identity, request)
        .unwrap();
    b.pull(&a);
    b.run(false);
    assert!(!b.path(".git").exists());
    assert_eq!(b.run(false).saved, None, "not a deletion either");
}

#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_link() {
    let (mut a, mut b) = pair();
    a.write("dir/f", "1");
    a.write("k", "1");
    exchange(&mut a, &mut b);
    let outside = b.dir.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("f"), "mine").unwrap();
    fs::remove_dir_all(b.path("dir")).unwrap();
    std::os::unix::fs::symlink(&outside, b.path("dir")).unwrap();
    a.write("dir/f", "2");
    a.write("dir/g", "2");
    exchange(&mut a, &mut b);
    exchange(&mut a, &mut b);
    assert_eq!(fs::read_to_string(outside.join("f")).unwrap(), "mine");
    assert!(!outside.join("g").exists());
    assert_eq!(a.read("dir/f").as_deref(), Some("2"));
}

#[test]
fn history_survives_a_restart_and_unchanged_files_are_stored_once() {
    let (mut a, mut b) = pair();
    for i in 0..200 {
        a.write(&format!("d{}/{i}", i % 20), &format!("{i}"));
    }
    a.run(false);
    let count = |dir: &str| walk(&a.dir.path().join("history").join(dir));
    let (blobs, dirs) = (count("blobs"), count("dirs"));
    assert_eq!((blobs, dirs), (200, 21));
    a.write("d3/3", "edited");
    a.run(false);
    let count = |dir: &str| walk(&a.dir.path().join("history").join(dir));
    assert_eq!((count("blobs"), count("dirs")), (201, 23));
    let before = a.store.as_mut().unwrap().engine_mut().head_state().unwrap();
    a.reopen();
    assert_eq!(
        a.store.as_mut().unwrap().engine_mut().head_state().unwrap(),
        before
    );
    assert_eq!(a.run(false).saved, None);
    exchange(&mut a, &mut b);
    assert_eq!(b.read("d3/3").as_deref(), Some("edited"));
}

fn walk(dir: &std::path::Path) -> usize {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| fs::read_dir(e.unwrap().path()).unwrap().count())
        .sum()
}

#[test]
fn gitignored_files_stay_local_but_shared_ones_are_not_deleted() {
    let (mut a, mut b) = pair();
    a.write("out/kept.txt", "shared before");
    exchange(&mut a, &mut b);
    a.write(".gitignore", "*.log\n!keep.log\n/out/\ncache/\n");
    a.write("sub/.gitignore", "/local.txt\n!b.log\n");
    for name in [
        "a.log",
        "out/new.txt",
        "x/cache/deep/f",
        "sub/local.txt",
        "sub/x/a.log",
    ] {
        a.write(name, "ignored");
    }
    for name in ["keep.log", "sub/b.log", "local.txt", "sub/x/local.txt"] {
        a.write(name, "shared");
    }
    exchange(&mut a, &mut b);
    for name in ["a.log", "out/new.txt", "x", "sub/local.txt", "sub/x/a.log"] {
        assert!(!b.path(name).exists(), "{name}");
    }
    for name in [
        "keep.log",
        "sub/b.log",
        "local.txt",
        "sub/x/local.txt",
        ".gitignore",
    ] {
        assert!(b.path(name).exists(), "{name}");
    }
    assert_eq!(b.read("out/kept.txt").as_deref(), Some("shared before"));
    a.write("out/kept.txt", "still followed");
    exchange(&mut a, &mut b);
    assert_eq!(b.read("out/kept.txt").as_deref(), Some("still followed"));
}

#[test]
fn an_unshared_local_file_is_kept_when_another_member_adds_the_same_name() {
    let (mut a, mut b) = pair();
    b.write(".gitignore", "notes.txt\n");
    b.write("notes.txt", "mine");
    exchange(&mut a, &mut b);
    fs::remove_file(a.path(".gitignore")).unwrap();
    a.write("notes.txt", "theirs");
    a.run(false);
    b.write("other", "x");
    b.pull(&a);
    // The rule and the file go in the same save, so the name is taken here.
    assert_eq!(b.run(false).step, Step::Blocked("notes.txt".into()));
    assert_eq!(b.read("notes.txt").as_deref(), Some("mine"));
}

/// Files of ours that must never stay behind.
fn leftovers(side: &Side) -> Vec<PathBuf> {
    fn walk(dir: &std::path::Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, found);
            } else if path.to_string_lossy().contains(".cccc-") {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    walk(&side.checkout.root, &mut found);
    found
}

#[test]
fn a_save_at_the_last_instant_survives_an_incoming_change() {
    for (deleted, plain) in [(false, false), (false, true), (true, false)] {
        tests_hook::without_exchange(plain);
        let (mut a, mut b) = pair();
        a.write("a.txt", "1\n2\n3\n4\n5\n");
        a.write("keep.txt", "keep");
        exchange(&mut a, &mut b);
        if deleted {
            fs::remove_file(a.path("a.txt")).unwrap();
        } else {
            a.write("a.txt", "ALICE\n2\n3\n4\n5\n");
        }
        a.run(false);
        b.pull(&a);
        // Editors replace the file, after every check that could still notice it.
        let draft = b.dir.path().join("draft");
        fs::write(&draft, "1\n2\n3\n4\nBOB\n").unwrap();
        tests_hook::set(move |file| {
            if draft.exists() {
                fs::rename(&draft, file).unwrap();
            }
        });
        let report = b.run(false);
        tests_hook::clear();
        assert_eq!(report.step, Step::Editing);
        assert_eq!(b.read("a.txt").as_deref(), Some("1\n2\n3\n4\nBOB\n"));
        assert!(leftovers(&b).is_empty());
        exchange(&mut a, &mut b);
        for side in [&a, &b] {
            let expected = if deleted {
                "1\n2\n3\n4\nBOB\n"
            } else {
                "ALICE\n2\n3\n4\nBOB\n"
            };
            assert_eq!(side.read("a.txt").as_deref(), Some(expected));
        }
    }
}

#[test]
fn a_save_that_was_aside_when_the_process_died_returns() {
    for plain in [false, true] {
        tests_hook::without_exchange(plain);
        let (mut a, mut b) = pair();
        a.write("a.txt", "1\n2\n3\n4\n5\n");
        exchange(&mut a, &mut b);
        a.write("a.txt", "ALICE\n2\n3\n4\n5\n");
        a.run(false);
        b.pull(&a);
        let draft = b.dir.path().join("draft");
        fs::write(&draft, "1\n2\n3\n4\nBOB\n").unwrap();
        interrupt(&mut b, move |file| {
            assert!(draft.exists(), "stopped on purpose");
            fs::rename(&draft, file).unwrap();
        });
        exchange(&mut a, &mut b);
        for side in [&a, &b] {
            assert_eq!(side.read("a.txt").as_deref(), Some("ALICE\n2\n3\n4\nBOB\n"));
            assert!(leftovers(side).is_empty());
        }
    }
}

/// Stops the write after `count` steps, four for each file, like a killed process, then restarts.
pub(super) fn stop_after(side: &mut Side, count: usize) {
    let mut left = count;
    interrupt(side, move |_| {
        assert!(left > 0, "stopped on purpose");
        left -= 1;
    });
}

/// Catches a panic without printing it. The panic hook belongs to the whole process, so only
/// this thread goes quiet; other tests still say why they failed.
fn quietly<T>(run: impl FnOnce() -> T) -> std::thread::Result<T> {
    thread_local!(static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let print = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !QUIET.get() {
                print(info);
            }
        }));
    });
    QUIET.set(true);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(run));
    QUIET.set(false);
    result
}

fn interrupt(side: &mut Side, hook: impl FnMut(&std::path::Path) + 'static) {
    tests_hook::set(hook);
    let base = side.checkout.base_heads.clone();
    let run = quietly(|| side.run(false));
    tests_hook::clear();
    assert!(run.is_err(), "the write was not interrupted");
    side.checkout.base_heads = base;
    side.reopen();
}

#[test]
fn an_interrupted_update_is_not_taken_for_local_edits() {
    for (count, plain) in (0..32).step_by(3).flat_map(|n| [(n, false), (n, true)]) {
        tests_hook::without_exchange(plain);
        let (mut a, mut b) = pair();
        for i in 0..3 {
            a.write(&format!("old/{i}"), &format!("moved {i}"));
            a.write(&format!("edit{i}"), "v0");
        }
        a.write("mine.txt", "v0");
        exchange(&mut a, &mut b);
        fs::rename(a.path("old"), a.path("new")).unwrap();
        for i in 0..3 {
            a.write(&format!("edit{i}"), "v1");
        }
        a.run(false);
        b.pull(&a);
        stop_after(&mut b, count);
        // Meanwhile both go on: Alice to a newer version, Bob with an edit of his own.
        for i in 0..3 {
            a.write(&format!("edit{i}"), "v2");
        }
        a.run(false);
        b.write("mine.txt", "bob");
        b.pull(&a);
        assert_eq!(b.run(false).step, Step::Current, "stopped after {count}");
        exchange(&mut a, &mut b);
        for side in [&mut a, &mut b] {
            for i in 0..3 {
                assert_eq!(side.read(&format!("edit{i}")).as_deref(), Some("v2"));
                assert_eq!(side.read(&format!("new/{i}")), Some(format!("moved {i}")));
            }
            assert_eq!(side.read("mine.txt").as_deref(), Some("bob"));
            assert!(!side.path("old").exists());
            assert!(leftovers(side).is_empty(), "{:?}", leftovers(side));
            let main = side.store.as_mut().unwrap().engine_mut().head_state();
            assert!(main.unwrap().conflicts.is_empty());
        }
    }
}

#[test]
fn a_private_file_in_the_way_of_a_folder_stops_the_update_before_it_starts() {
    let (mut a, mut b) = pair();
    a.write(".gitignore", "blocked\n");
    for i in 0..20 {
        a.write(&format!("old{i}"), &format!("{i}"));
    }
    exchange(&mut a, &mut b);
    b.write("blocked", "private");
    a.write(".gitignore", "");
    for i in 0..20 {
        fs::rename(a.path(&format!("old{i}")), a.path(&format!("new{i}"))).unwrap();
    }
    a.write("blocked/child.txt", "x");
    a.run(false);
    b.pull(&a);
    for _ in 0..2 {
        assert_eq!(b.run(false).step, Step::Blocked("blocked".into()));
        assert_eq!(b.read("old19").as_deref(), Some("19"));
        assert_eq!(b.read("blocked").as_deref(), Some("private"));
    }
    fs::remove_file(b.path("blocked")).unwrap();
    exchange(&mut a, &mut b);
    assert_eq!(b.read("blocked/child.txt").as_deref(), Some("x"));
    assert_eq!(b.read("new19").as_deref(), Some("19"));
    assert_eq!(b.read("old19"), None);
}

#[test]
fn deleting_slowly_is_held_like_deleting_at_once() {
    let (mut a, _) = pair();
    for i in 0..100 {
        a.write(&format!("{i}"), &format!("{i}"));
    }
    a.run(false);
    let mut gone = 0;
    let held = loop {
        for i in gone..gone + 20 {
            fs::remove_file(a.path(&format!("{i}"))).unwrap();
        }
        gone += 20;
        if matches!(a.run(false).step, Step::Held(_)) {
            break gone;
        }
        a.reopen();
    };
    assert_eq!(held, 60, "the third batch crosses the limit");
    assert!(a.run(true).saved.is_some());
    // The confirmation covers what was deleted so far, not what follows.
    for i in 60..70 {
        fs::remove_file(a.path(&format!("{i}"))).unwrap();
    }
    assert_eq!(a.run(false).step, Step::Current);
    // Moving files in two rounds is no deletion.
    for i in 70..90 {
        fs::copy(a.path(&format!("{i}")), a.path(&format!("moved{i}"))).unwrap();
    }
    a.run(false);
    for i in 70..90 {
        fs::remove_file(a.path(&format!("{i}"))).unwrap();
    }
    assert_eq!(a.run(false).step, Step::Current);
}

#[test]
fn an_interrupted_store_write_leaves_no_gap_in_the_own_history() {
    let (mut a, _) = pair();
    for i in 0..6 {
        a.write("a.txt", &format!("{i}"));
        a.run(false);
    }
    let records = a.dir.path().join("history/records");
    let engine = a.store.as_ref().unwrap().engine();
    let second = engine.author_save("alice", 2).unwrap().to_owned();
    fs::rename(
        records.join(format!("{second}.json")),
        a.dir.path().join("kept"),
    )
    .unwrap();
    a.reopen();
    a.write("a.txt", "later");
    let refused = step(
        a.store.as_mut().unwrap(),
        &a.member.identity,
        "alice",
        &mut a.checkout,
        &mut a.watch,
        &Options {
            quiet: Duration::ZERO,
            deletions: Deletions::Hold,
        },
    );
    assert_eq!(refused, Err(WorkspaceError::Incomplete));
    fs::rename(
        a.dir.path().join("kept"),
        records.join(format!("{second}.json")),
    )
    .unwrap();
    a.reopen();
    assert!(a.run(false).saved.is_some());
}

#[test]
fn hidden_project_files_travel_and_credentials_stay() {
    let (mut a, mut b) = pair();
    a.write(".eslintrc", "rules");
    a.write(".vscode/settings.json", "{}");
    a.write(".env", "TOKEN=1");
    exchange(&mut a, &mut b);
    assert_eq!(b.read(".eslintrc").as_deref(), Some("rules"));
    assert_eq!(b.read(".vscode/settings.json").as_deref(), Some("{}"));
    assert_eq!(b.read(".env"), None);
    fs::remove_file(a.path(".eslintrc")).unwrap();
    exchange(&mut a, &mut b);
    assert_eq!(b.read(".eslintrc"), None);
}

#[test]
fn going_back_to_an_earlier_content_after_an_interruption_is_an_edit() {
    // Both files were written before the second stop, `z.txt` was not.
    for back in ["v0", "v1", "own"] {
        let (mut a, mut b) = pair();
        for name in ["a.txt", "b.txt", "z.txt"] {
            a.write(name, "v0");
        }
        exchange(&mut a, &mut b);
        for (version, count) in [("v1", 4), ("v2", 8)] {
            for name in ["a.txt", "b.txt", "z.txt"] {
                a.write(name, version);
            }
            a.run(false);
            b.pull(&a);
            stop_after(&mut b, count);
        }
        assert_eq!(b.read("a.txt").as_deref(), Some("v2"));
        assert_eq!(b.read("b.txt").as_deref(), Some("v2"));
        b.write("a.txt", back);
        assert_eq!(b.run(false).step, Step::Current);
        exchange(&mut a, &mut b);
        for side in [&mut a, &mut b] {
            assert_eq!(side.read("a.txt").as_deref(), Some(back));
            assert_eq!(side.read("b.txt").as_deref(), Some("v2"));
            assert_eq!(side.read("z.txt").as_deref(), Some("v2"));
            let main = side.store.as_mut().unwrap().engine_mut().head_state();
            assert!(main.unwrap().conflicts.is_empty());
        }
    }
}

#[test]
fn a_finished_update_is_known_even_if_its_version_was_not_stored() {
    let (mut a, mut b) = pair();
    a.write("a.txt", "v0");
    exchange(&mut a, &mut b);
    a.write("a.txt", "v1");
    a.run(false);
    b.pull(&a);
    let before = b.checkout.base_heads.clone();
    b.run(false);
    b.checkout.base_heads = before;
    b.reopen();
    a.write("a.txt", "v2");
    a.run(false);
    b.pull(&a);
    for _ in 0..2 {
        assert_eq!(b.run(false).saved, None);
    }
    assert_eq!(b.read("a.txt").as_deref(), Some("v2"));
}

#[test]
fn deleting_equal_files_slowly_is_held_too() {
    let (mut a, _) = pair();
    for i in 0..60 {
        a.write(&format!("{i}/__init__.py"), "");
    }
    a.run(false);
    let held = (0..5).any(|batch| {
        for i in batch * 12..(batch + 1) * 12 - 1 {
            fs::remove_file(a.path(&format!("{i}/__init__.py"))).unwrap();
        }
        matches!(a.run(false).step, Step::Held(_))
    });
    assert!(held);
}

#[cfg(unix)]
#[test]
fn recovery_keeps_a_changed_mode_and_both_of_two_saves() {
    use super::place;
    use std::os::unix::fs::PermissionsExt;
    let entry = |text: &str| FileEntry {
        blob: BlobStore::new().put(text.as_bytes()),
        executable: false,
    };
    let (old, new) = (entry("old"), entry("new"));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("run.sh");
    fs::write(&file, "old").unwrap();
    // The process dies once the old file is aside.
    let stop = |file: &std::path::Path| {
        let mut calls = 0;
        tests_hook::set(move |_| {
            calls += 1;
            assert!(calls < 2, "stopped on purpose");
        });
        let temp = place::prepare(dir.path(), b"new", false).unwrap();
        let run = std::panic::AssertUnwindSafe(|| {
            place::replace(file, &old, &new, temp, &mut tempfile::tempfile().unwrap())
        });
        assert!(std::panic::catch_unwind(run).is_err());
        tests_hook::clear();
    };
    fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    stop(&file);
    place::recover(&file, &[&old, &new], false).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), "old");
    assert_ne!(fs::metadata(&file).unwrap().permissions().mode() & 0o111, 0);

    fs::write(&file, "first save").unwrap();
    stop(&file);
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&file, "second save").unwrap();
    place::recover(&file, &[&old, &new], false).unwrap();
    let mut found: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    found.sort();
    assert_eq!(found, ["first save", "second save"]);
    assert_eq!(fs::read_to_string(&file).unwrap(), "second save");
}

/// Runs a step that may be stopped after `left` hook calls. True if it was.
fn may_stop(side: &mut Side, mut left: usize) -> bool {
    tests_hook::set(move |_| {
        if left == 0 {
            std::panic::panic_any("stopped on purpose");
        }
        left -= 1;
    });
    let base = side.checkout.base_heads.clone();
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| side.run(false)));
    tests_hook::clear();
    let Err(reason) = run else { return false };
    if reason.downcast_ref::<&str>() != Some(&"stopped on purpose") {
        std::panic::resume_unwind(reason);
    }
    side.checkout.base_heads = base;
    side.reopen();
    true
}

fn conflicts(side: &mut Side) -> Vec<ConflictRecord> {
    let engine = side.store.as_mut().unwrap().engine_mut();
    engine.head_state().unwrap().conflicts
}

#[test]
fn a_save_is_not_repeated_after_a_stop_right_behind_it() {
    // Before and after the history is written.
    for left in 0..2 {
        let (mut a, mut b) = pair();
        a.write("a.txt", "v0");
        exchange(&mut a, &mut b);
        b.write("a.txt", "bob");
        assert!(may_stop(&mut b, left));
        a.pull(&b);
        a.run(false);
        assert_eq!(a.read("a.txt").as_deref(), Some(["v0", "bob"][left]));
        if left == 1 {
            a.write("a.txt", "alice builds on it");
        }
        exchange(&mut a, &mut b);
        exchange(&mut a, &mut b);
        for side in [&mut a, &mut b] {
            let expected = ["bob", "alice builds on it"][left];
            assert_eq!(side.read("a.txt").as_deref(), Some(expected));
            assert!(conflicts(side).is_empty());
        }
    }
}

#[test]
fn a_file_can_become_a_folder_or_change_case_between_two_interruptions() {
    for new in ["x/child", "X", "x"] {
        let (mut a, mut b) = pair();
        for name in ["a", "x", "y", "z"] {
            a.write(name, "v0");
        }
        exchange(&mut a, &mut b);
        // `x` comes from the first update, `a` from the second, `z` from none.
        for (version, count, names) in [("v1", 8, &["a", "x", "z"][..]), ("v2", 4, &["a", "z"])] {
            for name in names {
                a.write(name, version);
            }
            a.run(false);
            b.pull(&a);
            stop_after(&mut b, count);
        }
        assert_eq!(b.read("x").as_deref(), Some("v1"));
        fs::remove_file(b.path("x")).unwrap();
        b.write(new, "bob");
        assert_eq!(b.run(false).step, Step::Current, "{new}");
        exchange(&mut a, &mut b);
        for side in [&mut a, &mut b] {
            assert_eq!(side.read(new).as_deref(), Some("bob"), "{new}");
            assert_eq!(side.read("z").as_deref(), Some("v2"));
            assert!(conflicts(side).is_empty(), "{new}");
        }
    }
}

#[test]
fn an_edit_right_after_a_file_arrives_makes_no_copy() {
    // Stopped at each step while the new file has two names.
    for stop in 0..4 {
        let (mut a, mut b) = pair();
        a.write("first", "1");
        exchange(&mut a, &mut b);
        a.write("new.txt", "alice");
        a.run(false);
        b.pull(&a);
        let mut calls = 0;
        interrupt(&mut b, move |_| {
            calls += 1;
            assert!(calls <= stop, "stopped on purpose");
        });
        if b.read("new.txt").is_some() {
            // Into the same file, as many editors do.
            fs::write(b.path("new.txt"), "bob").unwrap();
            exchange(&mut a, &mut b);
            // Before the arrival was noted, the edit counts as made without knowing of it.
            let open = conflicts(&mut a);
            let kept = open.iter().any(|c| {
                let other = c.other.entry.as_ref().expect("nobody deleted it");
                let blobs = a.store.as_ref().unwrap().engine().blobs();
                blobs.load(&other.blob).unwrap().to_vec() == b"bob"
            });
            assert!(stop < 3 || open.is_empty(), "stopped at {stop}");
            assert!(kept || a.read("new.txt").as_deref() == Some("bob"));
        } else {
            exchange(&mut a, &mut b);
        }
        exchange(&mut a, &mut b);
        for side in [&a, &b] {
            let count = fs::read_dir(&side.checkout.root).unwrap().count();
            assert_eq!(count, 2, "stopped at {stop}");
        }
    }
}

#[test]
fn a_file_in_the_place_of_an_unfinished_folder_is_saved_once_and_can_go_again() {
    let (mut a, mut b) = pair();
    a.write("x", "v0");
    for i in 0..8 {
        a.write(&format!("other{i}"), &format!("{i}"));
    }
    exchange(&mut a, &mut b);
    fs::remove_file(a.path("x")).unwrap();
    a.write("x/a", "alice");
    a.write("x/b", "alice");
    a.write("later", "alice");
    a.run(false);
    b.pull(&a);
    // `x` is gone, the folder is not there yet.
    while b.read("x").is_some() {
        let mut calls = 0;
        interrupt(&mut b, move |file| {
            calls += usize::from(!file.ends_with("x"));
            assert!(calls == 0, "stopped on purpose");
        });
    }
    b.write("x", "bob");
    // Something private keeps the update from going on.
    b.write(".gitignore", "later/\n");
    b.write("later/private", "bob");
    let step = b.run(false);
    assert!(matches!(step.step, Step::Blocked(_)), "{step:?}");
    assert!(step.saved.is_some());
    for _ in 0..3 {
        assert_eq!(b.run(false).saved, None, "nothing was edited");
    }
    fs::remove_file(b.path("x")).unwrap();
    assert!(b.run(false).saved.is_some(), "the deletion counts");
    fs::remove_dir_all(b.path("later")).unwrap();
    exchange(&mut a, &mut b);
    exchange(&mut a, &mut b);
    for side in [&a, &b] {
        assert_eq!(side.read("x"), None);
        assert_eq!(side.read("later").as_deref(), Some("alice"));
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 33) as usize % limit
    }
}

type Content = Option<String>;

fn set(side: &Side, name: &str, text: &Content) {
    match text {
        Some(text) => side.write(name, text),
        None => drop(fs::remove_file(side.path(name))),
    }
}

/// Any mix of stops and edits, also between two stops: the latest edit wins or stays in a
/// conflict, there is no conflict without two edits at once, and a file nobody edited here
/// ends up as the newest version.
fn random_interruptions(seed: u64) {
    let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    tests_hook::without_exchange(random.below(2) == 0);
    let names = ["a", "b", "d/c", "d/e", "f"];
    let (mut a, mut b) = pair();
    for i in 0..12 {
        a.write(&format!("other{i}"), &format!("{i}"));
    }
    let mut history = std::collections::BTreeMap::from(names.map(|n| (n, vec![None])));
    for round in 0..2 {
        exchange(&mut a, &mut b);
        // Bob's latest edit, and whether Alice's newest version is behind it.
        let mut edited = std::collections::BTreeMap::<&str, (Content, bool)>::new();
        // Files that both changed without knowing of the other's change.
        let mut clashed = std::collections::BTreeSet::new();
        // Files that both changed in the same way, each on their own. If the update is stopped
        // then, a later edit may be reported as a conflict too much.
        let mut twins = std::collections::BTreeSet::new();
        // What Bob's edits started from. Going back to it is no edit, as in Git.
        let mut started = std::collections::BTreeMap::<&str, Content>::new();
        for stop in 0..=random.below(3) {
            for name in names {
                if random.below(3) > 0 {
                    let text =
                        (random.below(5) > 0).then(|| format!("alice {round} {stop} {name}"));
                    if a.read(name) == text {
                        continue;
                    }
                    let knew = edited
                        .get(name)
                        .is_some_and(|(mine, _)| *mine == a.read(name));
                    history.get_mut(name).unwrap().push(text.clone());
                    set(&a, name, &text);
                    if !knew && edited.get(name).is_some_and(|(mine, _)| *mine == text) {
                        twins.insert(name);
                    }
                    if knew {
                        edited.remove(name);
                        started.remove(name);
                        if !conflicts(&mut a).iter().any(|c| c.path == name) {
                            clashed.remove(name);
                        }
                    } else if let Some((_, follows)) = edited.get_mut(name) {
                        *follows = false;
                        clashed.insert(name);
                    }
                }
            }
            a.run(false);
            b.pull(&a);
            if may_stop(&mut b, random.below(11)) && !leftovers(&b).is_empty() {
                // Stopped in the middle of one file: let the restart settle that one
                // before anyone edits it.
                b.quiet(false, Duration::from_secs(60));
            }
            for name in names {
                if random.below(3) == 0 {
                    let known = &history[name];
                    let text = match random.below(4) {
                        0 => Some(format!("bob {round} {stop} {name}")),
                        _ => known[known.len() - 1 - random.below(known.len().min(4))].clone(),
                    };
                    let before = b.read(name);
                    if before != text {
                        set(&b, name, &text);
                        let newest = before == a.read(name)
                            || edited
                                .get(name)
                                .is_some_and(|(mine, follows)| *follows && *mine == before);
                        if !newest && a.read(name) == text {
                            twins.insert(name);
                        }
                        let untouched = edited.get(name).is_some_and(|(mine, _)| *mine == before);
                        if !untouched {
                            // Never edited, or replaced by Alice's version since.
                            started.insert(name, before);
                        }
                        edited.insert(name, (text, newest));
                        if !newest {
                            clashed.insert(name);
                        }
                    }
                }
            }
            if random.below(2) == 0 {
                // The save may be stopped too, and Alice goes on from what it left.
                may_stop(&mut b, random.below(3));
                a.pull(&b);
                a.run(false);
                for (name, (mine, _)) in &edited {
                    if a.read(name) == *mine {
                        // Both have it, so going further back is an edit again.
                        started.insert(name, mine.clone());
                    }
                }
            }
        }
        let newest: Vec<_> = names.iter().map(|name| a.read(name)).collect();
        for _ in 0..3 {
            exchange(&mut a, &mut b);
        }
        let open = conflicts(&mut a);
        for (name, newest) in names.iter().zip(newest) {
            let found = a.read(name);
            assert_eq!(found, b.read(name), "seed {seed}: {name}");
            let conflict = open.iter().any(|c| c.path == *name);
            assert!(
                !conflict || clashed.contains(name) || twins.contains(name),
                "seed {seed}: conflict in {name}"
            );
            match edited.get(name) {
                Some((text, _)) => assert!(
                    found == *text || conflict || started[name] == *text && found == newest,
                    "seed {seed}: the edit {text:?} of {name} became {found:?}"
                ),
                None => assert_eq!(found, newest, "seed {seed}: {name} was not edited"),
            }
        }
        assert!(leftovers(&b).is_empty());
        if !open.is_empty() {
            // An open conflict stays until somebody settles it.
            return;
        }
    }
}

/// Files that become folders, change case or mode, on both sides, between stops. Nobody
/// gets stuck and both folders end up equal.
fn random_structure(seed: u64) {
    let mut random = Random(seed.wrapping_mul(0xd134_2543_de82_ef95) | 1);
    let (mut a, mut b) = pair();
    for i in 0..12 {
        a.write(&format!("other{i}"), &format!("{i}"));
    }
    let shapes = [
        "x",
        "X",
        "x/child",
        "x/child/deep",
        "x/Child",
        "d/e",
        "D/e",
        "d",
    ];
    exchange(&mut a, &mut b);
    for step in 0..6 {
        for bob in [false, true] {
            let side = if bob { &mut b } else { &mut a };
            if random.below(3) > 0 {
                let name = shapes[random.below(shapes.len())];
                for part in ["x", "d"] {
                    if name.to_lowercase().starts_with(part) {
                        let _ = fs::remove_file(side.path(part));
                        let _ = fs::remove_dir_all(side.path(part));
                    }
                }
                side.write(name, &format!("{step} {bob}"));
                #[cfg(unix)]
                if random.below(3) == 0 {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(side.path(name), fs::Permissions::from_mode(0o755))
                        .unwrap();
                }
            }
            may_stop(side, random.below(8));
        }
        b.pull(&a);
        may_stop(&mut b, random.below(8));
        if random.below(2) == 0 {
            a.pull(&b);
        }
    }
    for _ in 0..4 {
        exchange(&mut a, &mut b);
    }
    let files = |side: &mut Side| {
        assert_eq!(side.run(false).step, Step::Current, "seed {seed}");
        assert!(leftovers(side).is_empty(), "seed {seed}");
        let scan = scan_dir(&side.checkout.root, None, &mut BlobStore::new()).unwrap();
        let SaveDecision::Saved(scan) = scan else {
            unreachable!()
        };
        scan.tree
    };
    assert_eq!(files(&mut a), files(&mut b), "seed {seed}");
}

fn seeds() -> std::ops::Range<u64> {
    let first = std::env::var("CHECKOUT_SEED").map_or(1, |s| s.parse().unwrap());
    first..first + 4
}

#[test]
fn no_interruption_loses_an_edit() {
    seeds().for_each(random_interruptions);
}

#[test]
fn no_change_of_structure_gets_a_folder_stuck() {
    seeds().for_each(random_structure);
}

#[test]
fn a_local_file_that_equals_the_shared_one_does_not_stop_the_folder() {
    for (name, text, waits) in [
        ("gen.txt", "shared", false),
        ("gen.txt", "mine", true),
        ("GEN.txt", "shared", cfg!(any(target_os = "macos", windows))),
    ] {
        let (mut a, mut b) = pair();
        let seed = tempfile::tempdir().unwrap();
        fs::create_dir_all(seed.path().join("vendor/pkg")).unwrap();
        for (file, text) in [
            (".gitignore", "gen.txt\nGEN.txt\n"),
            ("gen.txt", "shared"),
            ("vendor/pkg/lib", "lib"),
            ("main", "main"),
        ] {
            fs::write(seed.path().join(file), text).unwrap();
        }
        let store = a.store.as_mut().unwrap();
        store
            .engine_mut()
            .create_save_from_tracked(&a.member.identity, &a.member.handle, vec![], seed.path())
            .unwrap();
        b.pull(&a);
        b.write(".gitignore", "gen.txt\nGEN.txt\n");
        b.write("vendor/pkg/lib", "lib");
        b.write(name, text);
        let options = Options {
            quiet: Duration::ZERO,
            deletions: Deletions::Hold,
        };
        for _ in 0..2 {
            let report = step(
                b.store.as_mut().unwrap(),
                &b.member.identity,
                &b.member.handle,
                &mut b.checkout,
                &mut b.watch,
                &options,
            )
            .unwrap();
            let blocked = matches!(report.step, Step::Blocked(_));
            assert_eq!(blocked, waits, "{name} {text}: {:?}", report.step);
        }
        assert_eq!(b.read(name).as_deref(), Some(text));
        assert_eq!(b.read("main").is_some(), !waits);
        let tree = b
            .store
            .as_mut()
            .unwrap()
            .engine_mut()
            .head_state()
            .unwrap()
            .tree;
        assert_eq!(tree.len(), 4, "nothing was deleted or added for the others");
    }
}
