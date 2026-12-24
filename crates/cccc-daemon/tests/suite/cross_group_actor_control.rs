use cccc_contracts::{DaemonRequest, DaemonResponse};
use cccc_core::{GroupStore, HomeLayout, ledger};
use serde_json::{Map, Value, json};

#[test]
fn local_foreman_can_manage_other_group_actors_and_lifecycle_with_by_group_id() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = HomeLayout::from_path(temp.path().join("rust-home")).expect("home");
    let source = ok(&home, "group_create", json!({"title":"Source Group"}));
    let target = ok(&home, "group_create", json!({"title":"Target Group"}));
    let source_group_id = source.result["group"]["group_id"]
        .as_str()
        .expect("source group id")
        .to_owned();
    let target_group_id = target.result["group"]["group_id"]
        .as_str()
        .expect("target group id")
        .to_owned();

    ok(
        &home,
        "actor_add",
        json!({"group_id":source_group_id,"actor_id":"lead-a","runtime":"codex","by":"user"}),
    );
    // Same ID as target foreman to verify peer cannot escalate by name collision.
    ok(
        &home,
        "actor_add",
        json!({"group_id":source_group_id,"actor_id":"lead-b","runtime":"codex","by":"user"}),
    );
    ok(
        &home,
        "actor_add",
        json!({"group_id":target_group_id,"actor_id":"lead-b","runtime":"codex","by":"user"}),
    );
    ok(
        &home,
        "actor_add",
        json!({"group_id":target_group_id,"actor_id":"worker-b","runtime":"codex","by":"user"}),
    );

    // Source foreman lists and stops target actors across groups.
    let listed = ok(
        &home,
        "actor_list",
        json!({
            "group_id":target_group_id,
            "by":"lead-a",
            "by_group_id":source_group_id
        }),
    );
    assert_eq!(listed.result["actors"].as_array().map(Vec::len), Some(2));

    let stopped = ok(
        &home,
        "actor_stop",
        json!({
            "group_id":target_group_id,
            "actor_id":"worker-b",
            "by":"lead-a",
            "by_group_id":source_group_id
        }),
    );
    assert_eq!(stopped.result["actor"]["enabled"], false);
    assert_eq!(stopped.result["event"]["by"], "lead-a");
    assert_eq!(
        stopped.result["event"]["data"]["by_group_id"],
        source_group_id
    );

    // Source foreman can pause and stop target group lifecycle, but cannot delete it.
    let paused = ok(
        &home,
        "group_set_state",
        json!({
            "group_id":target_group_id,
            "state":"paused",
            "by":"lead-a",
            "by_group_id":source_group_id
        }),
    );
    assert_eq!(paused.result["group"]["state"], "paused");

    let group_stopped = ok(
        &home,
        "group_stop",
        json!({
            "group_id":target_group_id,
            "by":"lead-a",
            "by_group_id":source_group_id
        }),
    );
    assert_eq!(group_stopped.result["running"], false);

    let delete_refused = call(
        &home,
        "group_delete",
        json!({
            "group_id":target_group_id,
            "by":"lead-a",
            "by_group_id":source_group_id
        }),
    );
    assert!(!delete_refused.ok);

    // Source foreman cannot remove target group's foreman.
    let remove_foreman_refused = call(
        &home,
        "actor_remove",
        json!({
            "group_id":target_group_id,
            "actor_id":"lead-b",
            "by":"lead-a",
            "by_group_id":source_group_id
        }),
    );
    assert!(!remove_foreman_refused.ok);

    // Source peer ("lead-b") cannot stop actors or group in target even though target has foreman "lead-b".
    let peer_stop_refused = call(
        &home,
        "actor_stop",
        json!({
            "group_id":target_group_id,
            "actor_id":"worker-b",
            "by":"lead-b",
            "by_group_id":source_group_id
        }),
    );
    assert!(!peer_stop_refused.ok);
    assert!(
        peer_stop_refused
            .error
            .as_ref()
            .is_some_and(|err| err.message.contains("permission denied")),
        "expected permission denied for cross-group peer, got {:?}",
        peer_stop_refused.error
    );

    let peer_group_stop_refused = call(
        &home,
        "group_stop",
        json!({
            "group_id":target_group_id,
            "by":"lead-b",
            "by_group_id":source_group_id
        }),
    );
    assert!(!peer_group_stop_refused.ok);

    // A matching display ID does not transfer the target foreman's authority.
    for op in [
        "group_update",
        "group_preamble_set",
        "group_preamble_reset",
        "group_reset",
        "group_delete",
    ] {
        let result = call(
            &home,
            op,
            json!({
                "by":"lead-b", "by_group_id":source_group_id, "group_id":target_group_id,
                "title":"Other", "content":"Other",
                "confirm":if op == "group_preamble_reset" { "preamble" } else { &target_group_id }
            }),
        );
        let error = result.error.expect("operation must be refused");
        assert!(
            error.message.contains("authority in the target Group"),
            "{op}: {error:?}"
        );
    }

    // Unknown caller group is refused.
    let bad_caller_group = call(
        &home,
        "actor_stop",
        json!({
            "group_id":target_group_id,
            "actor_id":"worker-b",
            "by":"lead-a",
            "by_group_id":"g_missing"
        }),
    );
    assert!(!bad_caller_group.ok);

    // Ledger records cross-group provenance.
    let store = GroupStore::new(home).expect("store");
    let events = ledger::read_all(&store.ledger_path(&target_group_id).expect("ledger"))
        .expect("read ledger");
    assert!(events.iter().any(|event| {
        event.kind == "actor.stop"
            && event.by == "lead-a"
            && event.data.get("by_group_id").and_then(Value::as_str)
                == Some(source_group_id.as_str())
    }));
    assert!(events.iter().any(|event| {
        event.kind == "group.stop"
            && event.by == "lead-a"
            && event.data.get("by_group_id").and_then(Value::as_str)
                == Some(source_group_id.as_str())
    }));
}

fn ok(home: &HomeLayout, op: &str, args: Value) -> DaemonResponse {
    let response = call(home, op, args);
    assert!(
        response.ok,
        "{op} failed: {:?}",
        response.error.as_ref().map(|e| (&e.code, &e.message))
    );
    response
}

fn call(home: &HomeLayout, op: &str, args: Value) -> DaemonResponse {
    let args: Map<String, Value> = args.as_object().cloned().unwrap_or_default();
    cccc_daemon::handle_request(
        home,
        &DaemonRequest {
            v: 1,
            op: op.into(),
            args,
        },
    )
}
