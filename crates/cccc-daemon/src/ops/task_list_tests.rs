use super::*;
use cccc_contracts::DaemonRequest;
use cccc_core::{GroupStore, HomeLayout};
use serde_json::{Map, Value, json};

fn request(group_id: &str, args: Value) -> DaemonRequest {
    let mut args = args.as_object().cloned().expect("args");
    args.insert("group_id".into(), json!(group_id));
    DaemonRequest {
        v: 1,
        op: "task_list".into(),
        args,
    }
}

fn seeded() -> (tempfile::TempDir, HomeLayout, String) {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
    let store = GroupStore::new(home.clone()).expect("store");
    let group = store.create("tasks", "").expect("group");
    let contexts = ContextStore::new(home.clone()).expect("contexts");
    let ops =
        (1..=35)
            .map(|index| {
                json!({
            "op":"task.create",
            "title":format!("planned {index:02}"),
            "assignee":if index % 2 == 0 { Value::String("peer".into()) } else { Value::Null },
        }).as_object().cloned().expect("op")
            })
            .collect::<Vec<Map<String, Value>>>();
    contexts
        .sync(&group.group_id, &ops, None, "user", false)
        .expect("seed");
    (temp, home, group.group_id)
}

#[test]
fn task_pages_apply_filters_before_limiting_and_report_facets_and_batch_counts() {
    let (_temp, home, group_id) = seeded();
    let list = |query| run(&home, &request(&group_id, query)).expect("task list");
    let first = list(json!({"status":"planned","offset":"0","limit":"30"}));
    let second = list(json!({"status":"planned","offset":"30","limit":"30"}));
    assert_eq!(first["count"], 30);
    assert_eq!(first["total_count"], 35);
    assert_eq!(first["has_more"], true);
    assert_eq!(second["count"], 5);
    assert_eq!(second["has_more"], false);
    assert_eq!(first["facets"]["status_counts"]["planned"], 35);
    assert_eq!(first["facets"]["unassigned"], 18);
    assert_eq!(first["tasks"][0]["id"], "T035");
}

#[test]
fn checklist_matches_filter_whole_tasks_before_paging() {
    let (_temp, home, group_id) = seeded();
    let store = ContextStore::new(home.clone()).expect("store");
    let ops = [
        json!({"op":"task.update","task_id":"T001","checklist":[
            {"text":"First Δelta","status":"done"},{"text":"Second Δelta"}
        ]}),
        json!({"op":"task.update","task_id":"T002","checklist":[
            {"id":"internal-key","text":"Review Δelta","status":"waiting_review"}
        ]}),
        json!({"op":"task.update","task_id":"T003","checklist":[{"text":"Δelta"}]}),
        json!({"op":"task.move","task_id":"T003","status":"done"}),
    ]
    .map(|v| v.as_object().expect("op").clone());
    store
        .sync(&group_id, &ops, None, "user", false)
        .expect("seed checklists");
    let read = |args| run(&home, &request(&group_id, args)).expect("read");
    let first = read(json!({"query":"  ΔELTA ", "statuses":"planned,done","limit":1}));
    let planned = &first["pages"]["planned"];
    assert_eq!(planned["total_count"], 2);
    assert_eq!(planned["tasks"][0]["id"], "T002");
    assert_eq!(first["pages"]["done"]["tasks"][0]["id"], "T003");
    let next = read(json!({"query":"δelta","status":"planned","offset":1,"limit":1}));
    assert_eq!(next["tasks"][0]["id"], "T001");
    assert_eq!(next["tasks_version"], first["tasks_version"]);
    let peer = read(json!({"query":"δelta","assignee":"peer"}));
    assert_eq!(peer["tasks"].as_array().expect("rows").len(), 1);
    assert_eq!(peer["tasks"][0]["id"], "T002");
    for query in ["internal-key", "waiting_review", "δelta second"] {
        assert_eq!(read(json!({"query":query}))["tasks"], json!([]));
    }
}

#[test]
fn legacy_listing_and_exact_task_remain_compatible() {
    let (_temp, home, group_id) = seeded();
    let listed = run(&home, &request(&group_id, json!({}))).expect("listed");
    assert_eq!(listed["tasks"].as_array().expect("tasks").len(), 35);
    assert!(listed.get("total_count").is_none());

    let exact = run(&home, &request(&group_id, json!({"task_id":"T001"}))).expect("exact");
    assert_eq!(exact["task"]["id"], "T001");
    assert_eq!(exact["delete_info"]["allowed"], true);
    assert!(exact["tasks_version"].as_str().is_some());
    assert!(!exact.contains_key("parent"));
}

#[test]
fn exact_read_follows_the_current_parent_without_expanding_siblings() {
    let (_temp, home, group_id) = seeded();
    let store = ContextStore::new(home.clone()).expect("store");
    let read = |id: &str| {
        run(
            &home,
            &request(&group_id, json!({"task_id":id,"include_parent":true})),
        )
        .expect("read")
    };
    assert_eq!(read("T001")["parent"], Value::Null);
    let copied = json!({"op":"task.create","title":"Copied detail","children":[{"id":"stale"}]});
    store
        .sync(
            &group_id,
            &[copied.as_object().expect("op").clone()],
            None,
            "user",
            false,
        )
        .expect("create from a previous read");
    for parent in ["T001", "T036"] {
        let ops = [
            json!({"op":"task.update","task_id":"T003","parent_id":parent}),
            json!({"op":"task.update","task_id":"T004","parent_id":parent,"notes":"unrelated"}),
            json!({"op":"task.update","task_id":parent,"notes":"Pause work."}),
        ]
        .map(|v| v.as_object().expect("op").clone());
        store
            .sync(&group_id, &ops, None, "user", false)
            .expect("update");
        let pair = read("T003");
        let full = read(parent);
        assert_eq!(pair["task"]["parent_id"], parent);
        assert_eq!(pair["tasks_version"], full["tasks_version"]);
        let mut expected = full["task"].clone();
        let children = expected
            .as_object_mut()
            .expect("parent")
            .remove("children")
            .expect("children");
        assert_eq!(children.as_array().expect("rows").len(), 2);
        assert_eq!(pair["parent"], expected);
        assert_eq!(pair["parent"]["notes"], "Pause work.");
    }
}

#[test]
fn parent_lookup_requires_one_exact_task() {
    let (_temp, home, group_id) = seeded();
    for args in [
        json!({"include_parent":true}),
        json!({"task_ids":"T001,T002","include_parent":true}),
        json!({"task_id":"T001","include_parent":42}),
    ] {
        assert_eq!(
            run(&home, &request(&group_id, args))
                .expect_err("invalid flag or id")
                .code,
            "invalid_args"
        );
    }
    let missing = json!({"task_id":"T999","include_parent":true});
    assert_eq!(
        run(&home, &request(&group_id, missing))
            .expect_err("missing task")
            .code,
        "task_not_found"
    );
}

#[test]
fn filters_apply_before_pagination() {
    let (_temp, home, group_id) = seeded();
    let list = |query| run(&home, &request(&group_id, query)).expect("task list");
    let filtered = run(
        &home,
        &request(
            &group_id,
            json!({
                "status":"planned","assignee":"peer","query":"planned","limit":10
            }),
        ),
    )
    .expect("filtered");
    assert_eq!(filtered["total_count"], 17);
    assert_eq!(filtered["count"], 10);
    assert!(
        filtered["tasks"]
            .as_array()
            .expect("filtered tasks")
            .iter()
            .all(|task| task["assignee"] == "peer")
    );
    let unassigned = list(json!({"status":"planned","attention":"unassigned","limit":30}));
    assert_eq!(unassigned["total_count"], 18);

    let batch = list(
        json!({"statuses":"planned,active,done","query":"planned 01","limit":30,"include_index":true}),
    );
    for (status, count) in [("planned", 1), ("active", 0), ("done", 0)] {
        assert_eq!(batch["pages"][status]["count"], count, "{status}");
    }
    assert_eq!(batch["task_index"].as_array().expect("index").len(), 35);
    assert!(
        batch["tasks_version"]
            .as_str()
            .is_some_and(|version| version.starts_with("tasksv:"))
    );
}

#[test]
fn legacy_listing_and_single_and_batch_id_lookups_preserve_their_shapes() {
    let (_temp, home, group_id) = seeded();
    let list = |query| run(&home, &request(&group_id, query)).expect("task list");
    let listed = list(json!({}));
    assert_eq!(listed["tasks"].as_array().expect("tasks").len(), 35);
    assert!(listed.get("total_count").is_none());
    let exact = list(json!({"task_id":"T001"}));
    assert_eq!(exact["task"]["id"], "T001");
    assert_eq!(exact["delete_info"]["allowed"], true);
    assert!(exact["tasks_version"].as_str().is_some());
    let batch = list(json!({"task_ids":"T003,T001,T404"}));
    let ids = batch["tasks"]
        .as_array()
        .expect("tasks")
        .iter()
        .map(|task| task["id"].as_str().expect("id"))
        .collect::<Vec<_>>();
    assert_eq!(ids, ["T003", "T001"]);
}
