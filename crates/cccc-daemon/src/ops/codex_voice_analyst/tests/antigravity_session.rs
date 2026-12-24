use super::super::*;
use crate::ops::codex_voice_lifecycle::{
    AnalystLifecycle, AnalystLifecycleEvent, VoiceDelegationAdmission,
};
use cccc_contracts::RuntimeMode;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;
use tokio::sync::broadcast;

fn fixture() -> (tempfile::TempDir, HomeLayout) {
    let temp = tempfile::tempdir().expect("fixture");
    let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
    home.initialize().expect("initialize");
    let program = fixture_program(&home);
    std::fs::create_dir_all(Path::new(&program).parent().expect("fixture directory"))
        .expect("create fixture directory");
    std::fs::write(&program, include_str!("antigravity_fixture.py")).expect("write agy fixture");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700))
            .expect("make fixture executable");
    }
    (temp, home)
}

fn fixture_program(home: &HomeLayout) -> String {
    home.root()
        .join("fixture-bin/agy")
        .to_string_lossy()
        .into_owned()
}

fn fixture_arguments(cwd: &Path) -> Vec<Vec<String>> {
    std::fs::read_to_string(cwd.join("fixture_args.jsonl"))
        .expect("fixture launch arguments")
        .lines()
        .map(|line| serde_json::from_str(line).expect("argument list"))
        .collect()
}

async fn analyst(home: &HomeLayout, root: &Path) -> AnalystSession {
    AnalystSession::launch(
        home,
        LaunchConfig {
            workdir: root.into(),
            runtime: ActorRuntime::Antigravity,
            runtime_mode: RuntimeMode::Acp,
            command: vec![fixture_program(home), "--model=gemini-fixture".into()],
            environment: BTreeMap::from([("AGY_FIXTURE_CLI".into(), "/bin/true".into())]),
            resume_thread_id: None,
            grok_resume_workspace_path: None,
        },
    )
    .await
    .expect("official adapter")
}

async fn completion(
    events: &mut broadcast::Receiver<crate::ops::codex_voice_lifecycle::AnalystLifecycleEvent>,
) -> (String, String) {
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if let AnalystLifecycleEvent::Completed {
                delegation_id,
                result,
                ..
            } = events.recv().await.expect("event")
            {
                return (delegation_id, result);
            }
        }
    })
    .await
    .expect("completion")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn antigravity_permissions_and_fifo_use_one_shared_adapter_without_terminal() {
    let (temp, home) = fixture();
    let session = Arc::new(analyst(&home, temp.path()).await);
    let launches = fixture_arguments(temp.path());
    assert_eq!(launches, [["acp", "--process-per-session"]]);
    assert!(session.structured_only());
    assert!(!session.tui_ready());
    assert!(session.tui_command().is_empty());
    let lifecycle = AnalystLifecycle::start(Arc::clone(&session));
    let mut events = lifecycle.subscribe();
    assert!(matches!(
        lifecycle
            .admit_voice("first", "HOLD first")
            .await
            .expect("fixture operation"),
        VoiceDelegationAdmission::Queued { position: 1, .. }
    ));
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if matches!(
                events.recv().await.expect("fixture operation"),
                AnalystLifecycleEvent::Started { .. }
            ) {
                break;
            }
        }
    })
    .await
    .expect("fixture operation");
    assert!(
        lifecycle
            .admit_voice("first", "different content")
            .await
            .is_err()
    );
    assert!(matches!(
        lifecycle
            .admit_terminal("second", "second instruction")
            .await
            .expect("fixture operation"),
        VoiceDelegationAdmission::Queued { position: 1, .. }
    ));
    let ManagedProtocol::Acp(protocol) = &session.protocol else {
        panic!("ACP")
    };
    protocol
        .request("fixture/finish", json!({}), Duration::from_secs(2))
        .await
        .expect("fixture operation");
    assert_eq!(completion(&mut events).await.0, "first");
    let (id, text) = completion(&mut events).await;
    assert_eq!(id, "second");
    assert!(text.contains("second instruction"));
    assert!(matches!(
        lifecycle
            .admit_voice("first", "HOLD first")
            .await
            .expect("fixture operation"),
        VoiceDelegationAdmission::Turn(_)
    ));
    lifecycle
        .admit_voice("third", "PERMISSION")
        .await
        .expect("fixture operation");
    tokio::time::timeout(Duration::from_secs(3), async {
        while session.permissions().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("fixture operation");
    let permission = session.permissions().pop().expect("fixture operation");
    let id = permission["request_id"]
        .as_str()
        .expect("fixture operation");
    assert!(
        session
            .respond_permission("wrong-generation", id, true)
            .await
            .is_err()
    );
    session
        .respond_permission(session.generation(), id, false)
        .await
        .expect("fixture operation");
    let (id, text) = completion(&mut events).await;
    assert_eq!(id, "third");
    assert!(text.contains("never"));
    assert!(session.permissions().is_empty());
    assert!(
        session
            .respond_permission(session.generation(), "\"permission-opaque-id\"", true)
            .await
            .is_err()
    );
    let requests = std::fs::read_to_string(temp.path().join("fixture_requests.jsonl"))
        .expect("fixture operation");
    assert_eq!(
        requests
            .matches("You are Chet, CCCC's global assistant")
            .count(),
        1,
        "host instructions injected only once"
    );
    assert!(!text.contains("REPLAY"));
    assert!(!text.contains("FOREIGN"));
    session
        .stop(session.generation())
        .await
        .expect("fixture operation");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn antigravity_cancel_clears_queued_input_and_pending_permission() {
    let (temp, home) = fixture();
    let session = Arc::new(analyst(&home, temp.path()).await);
    let lifecycle = AnalystLifecycle::start(Arc::clone(&session));
    let mut events = lifecycle.subscribe();
    lifecycle
        .admit_voice("cancel", "PERMISSION")
        .await
        .expect("fixture operation");
    tokio::time::timeout(Duration::from_secs(3), async {
        while session.permissions().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("fixture operation");
    lifecycle
        .admit_voice("never-submit", "must stay queued")
        .await
        .expect("fixture operation");
    assert!(lifecycle.cancel_current().await.expect("fixture operation"));
    assert_eq!(lifecycle.queued_inputs(), 0);
    assert!(session.permissions().is_empty());
    let requests = std::fs::read_to_string(temp.path().join("fixture_requests.jsonl"))
        .expect("fixture operation");
    assert!(!requests.contains("must stay queued"));
    let _ = completion(&mut events).await;
    assert!(!lifecycle.is_busy().await);
    session
        .stop(session.generation())
        .await
        .expect("fixture operation");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn antigravity_actor_receipts_isolate_sessions_and_reapply_model_on_resume() {
    let (temp, home) = fixture();
    let store = cccc_core::GroupStore::new(home.clone()).expect("store");
    let mut group = store.create("ACP fixture", "").expect("fixture operation");
    let mut member = cccc_contracts::Actor::new("alpha");
    member.runtime = ActorRuntime::Antigravity;
    member.runtime_mode = RuntimeMode::Acp;
    cccc_core::actors::add(&mut group, member).expect("add member");
    store.save(&group).expect("save member");
    let receipt = store
        .state_dir(&group.group_id)
        .expect("group state")
        .join("runtime_sessions/antigravity-acp/alpha.json");
    // The fake agy checks what arrives in the provider process without logging values.
    let mut environment: BTreeMap<String, String> = [
        "HOME",
        "USERPROFILE",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
        "GEMINI_HOME",
    ]
    .into_iter()
    .map(|name| {
        let directory = temp.path().join(name.to_ascii_lowercase());
        (name.to_owned(), directory.to_string_lossy().into_owned())
    })
    .collect();
    cccc_core::fs::write_json(&temp.path().join("fixture_environment.json"), &environment)
        .expect("expected provider environment");
    environment.insert("AGY_FIXTURE_CLI".into(), "/bin/true".into());
    let launch = |actor: &str| ActorLaunchConfig {
        member_environment: Default::default(),
        workdir: temp.path().into(),
        group_id: group.group_id.clone(),
        actor_id: actor.into(),
        runtime: ActorRuntime::Antigravity,
        runtime_mode: RuntimeMode::Acp,
        command: vec![fixture_program(&home), "--model=gemini-3.1-pro-high".into()],
        environment: environment.clone(),
    };
    let first = AnalystSession::launch_actor(&home, launch("alpha"))
        .await
        .expect("fixture operation");
    let second = AnalystSession::launch_actor(&home, launch("beta"))
        .await
        .expect("fixture operation");
    assert_ne!(first.thread_id(), second.thread_id());
    let id = first.thread_id().to_owned();
    first
        .stop(first.generation())
        .await
        .expect("fixture operation");
    // The receipt names agy's default data directory under the launch HOME.
    let data_dir = Path::new(&environment["HOME"]).join(".gemini");
    let original: Value = cccc_core::fs::read_json(&receipt).expect("original receipt");
    assert_eq!(
        original["identity"]["provider_home"],
        json!(data_dir.to_string_lossy())
    );
    assert_eq!(original["identity"]["version"], "agy-acp");
    let resumed = AnalystSession::launch_actor(&home, launch("alpha"))
        .await
        .expect("fixture operation");
    assert_eq!(resumed.thread_id(), id);
    assert!(resumed.thread_resumed);
    let requests = std::fs::read_to_string(temp.path().join("fixture_requests.jsonl"))
        .expect("fixture operation");
    let frames: Vec<Value> = requests
        .lines()
        .map(|line| serde_json::from_str(line).expect("fixture operation"))
        .collect();
    let configured_models: Vec<_> = frames
        .iter()
        .filter(|r| {
            r["method"] == "session/set_config_option" && r["params"]["configId"] == "model"
        })
        .map(|r| r["params"]["value"].as_str().expect("model ID"))
        .collect();
    assert_eq!(configured_models, ["gemini-3.1-pro-high"; 3]);
    for actor in ["alpha", "beta"] {
        assert!(frames.iter().any(|r| {
            r["params"]["mcpServers"][0]["env"]
                .as_array()
                .is_some_and(|env| {
                    env.iter()
                        .any(|entry| entry["name"] == "CCCC_ACTOR_ID" && entry["value"] == actor)
                })
        }));
    }
    second
        .stop(second.generation())
        .await
        .expect("fixture operation");
    resumed
        .stop(resumed.generation())
        .await
        .expect("fixture operation");

    let saved: Value = cccc_core::fs::read_json(&receipt).expect("migrated receipt");
    let retained = |paused: bool| {
        let current: Value = cccc_core::fs::read_json(&receipt).expect("retained");
        assert_eq!(current["provider_session_id"], saved["provider_session_id"]);
        assert_eq!(current["identity"], saved["identity"]);
        assert_eq!(current["parts"], saved["parts"]);
        assert_eq!(current["status"] == "resume_failed", paused);
        if paused {
            assert!(
                crate::ops::runtime_session::resume_failure::retry(
                    &home,
                    &group.group_id,
                    "alpha",
                    ActorRuntime::Antigravity
                )
                .expect("explicit retry")
            );
        }
    };
    std::fs::write(temp.path().join("fixture_reject_model"), b"").expect("model fixture");
    let refused = AnalystSession::launch_actor(&home, launch("alpha"))
        .await
        .err()
        .expect("model rejected after successful load");
    assert!(
        refused.to_string().contains("Unavailable model"),
        "{refused}"
    );
    retained(true);
    std::fs::remove_file(temp.path().join("fixture_reject_model")).expect("remove flag");

    std::fs::write(temp.path().join("fixture_reject_load"), b"").expect("reject fixture");
    let refused = AnalystSession::launch_actor(&home, launch("alpha"))
        .await
        .err()
        .expect("refused resume");
    // A saved session that does not load is not a missing login.
    assert!(AcpAuthenticationRequired::from_io(&refused).is_none());
    assert!(!refused.to_string().contains("--login"), "{refused}");
    retained(true);
    std::fs::remove_file(temp.path().join("fixture_reject_load")).expect("remove flag");
    let before_login = std::fs::read(&receipt).expect("receipt before authentication");
    std::fs::write(temp.path().join("fixture_require_login"), b"").expect("login fixture");
    let refused = AnalystSession::launch_actor(&home, launch("alpha"))
        .await
        .err()
        .expect("login refusal");
    assert_eq!(
        AcpAuthenticationRequired::from_io(&refused),
        Some(AcpAuthenticationRequired::AntigravitySignIn)
    );
    retained(false);
    assert_eq!(std::fs::read(&receipt).expect("same receipt"), before_login);
    std::fs::remove_file(temp.path().join("fixture_require_login")).expect("remove flag");
    let requests =
        std::fs::read_to_string(temp.path().join("fixture_requests.jsonl")).expect("requests");
    assert_eq!(
        requests.matches("\"method\": \"session/new\"").count(),
        2,
        "failed resume cannot silently create a new conversation"
    );
    // The refusal keeps the saved session: once signed in, the member resumes it.
    let signed_in = AnalystSession::launch_actor(&home, launch("alpha"))
        .await
        .expect("resume after sign-in");
    assert_eq!(signed_in.thread_id(), id);
    assert!(signed_in.thread_resumed);
    signed_in.stop(signed_in.generation()).await.expect("stop");
    crate::ops::runtime_session::antigravity::remove(&home, &group.group_id, "alpha")
        .expect("new session");
    // Without a saved session the same refusal arrives on session/new.
    std::fs::write(temp.path().join("fixture_require_login"), b"").expect("login fixture");
    let refused = AnalystSession::launch_actor(&home, launch("alpha"))
        .await
        .err()
        .expect("login refusal on a new session");
    assert_eq!(
        AcpAuthenticationRequired::from_io(&refused),
        Some(AcpAuthenticationRequired::AntigravitySignIn)
    );
    std::fs::remove_file(temp.path().join("fixture_require_login")).expect("remove flag");
    let fresh = AnalystSession::launch_actor(&home, launch("alpha"))
        .await
        .expect("fresh session");
    assert_ne!(fresh.thread_id(), id);
    let fresh_id = fresh.thread_id().to_owned();
    fresh.stop(fresh.generation()).await.expect("stop");

    // A different data directory must not open an unrelated session.
    let mut earlier: Value = cccc_core::fs::read_json(&receipt).expect("current receipt");
    earlier["identity"]["provider_home"] = json!(
        home.root()
            .join("state/antigravity-acp/home/.gemini")
            .to_string_lossy()
    );
    earlier["identity"]["version"] = json!("1.3.0");
    cccc_core::fs::write_json(&receipt, &earlier).expect("earlier receipt");
    let refused = AnalystSession::launch_actor(&home, launch("alpha"))
        .await
        .err()
        .expect("storage changed");
    assert_eq!(
        crate::ops::runtime_session::decision::refused(&refused),
        Some(crate::ops::runtime_session::decision::Conflict::Storage)
    );
    assert_eq!(
        cccc_core::fs::read_json::<Value>(&receipt).expect("earlier receipt"),
        earlier
    );
    crate::ops::runtime_session::remove(&home, &group.group_id, "alpha")
        .expect("explicit new session");
    let renewed = AnalystSession::launch_actor(&home, launch("alpha"))
        .await
        .expect("new session after an earlier receipt");
    assert_ne!(renewed.thread_id(), fresh_id);
    assert!(!renewed.thread_resumed);
    let rewritten: Value = cccc_core::fs::read_json(&receipt).expect("rewritten receipt");
    assert_eq!(
        rewritten["identity"]["provider_home"],
        json!(data_dir.to_string_lossy())
    );
    assert_eq!(rewritten["provider_session_id"], json!(renewed.thread_id()));
    renewed.stop(renewed.generation()).await.expect("stop");
}

#[test]
fn antigravity_unconfirmed_model_change_keeps_the_original_conversation() {
    use crate::ops::{local_headless as supervisor, runtime_session};
    let (temp, home) = fixture();
    let store = cccc_core::GroupStore::new(home.clone()).expect("store");
    let mut group = store
        .create("ACP replaced conversation", "")
        .expect("group");
    group.scopes.push(cccc_core::Scope {
        scope_key: "fixture".into(),
        url: temp.path().to_string_lossy().into_owned(),
        label: "fixture".into(),
        git_remote: String::new(),
    });
    group.active_scope_key = "fixture".into();
    let mut actor = cccc_contracts::Actor::new("alpha");
    actor.runtime = ActorRuntime::Antigravity;
    actor.runtime_mode = RuntimeMode::Acp;
    actor.command = vec![fixture_program(&home)];
    actor
        .env
        .insert("AGY_FIXTURE_CLI".into(), "/bin/true".into());
    let mut actor = cccc_core::actors::add(&mut group, actor).expect("actor");
    store.save(&group).expect("persist");
    struct Stop(String);
    impl Drop for Stop {
        fn drop(&mut self) {
            let _ = crate::ops::local_headless::stop(&self.0, "alpha");
        }
    }
    let _stop = Stop(group.group_id.clone());
    let ledger = store.ledger_path(&group.group_id).expect("ledger");
    // One start and stop of the member, then what the ledger tells the user so far.
    let told_after_a_run = |group: &cccc_core::GroupDoc, actor: &cccc_contracts::Actor| {
        supervisor::start(&home, group, actor).expect("start");
        supervisor::stop(&group.group_id, "alpha").expect("stop");
        cccc_core::ledger::read_all(&ledger)
            .expect("ledger")
            .into_iter()
            .filter(|event| {
                event.data.get("context").map(|context| &context["kind"])
                    == Some(&json!("runtime_session_replaced"))
            })
            .collect::<Vec<_>>()
    };
    assert!(told_after_a_run(&group, &actor).is_empty(), "first start");
    assert!(told_after_a_run(&group, &actor).is_empty(), "resumed");

    actor.command.push("--model=gemini-fixture".into());
    group.actors[0] = actor.clone();
    store.save(&group).expect("changed launch command");
    let snapshot = || {
        runtime_session::snapshot(&home, &group.group_id, "alpha")
            .expect("ACP receipt")
            .expect("saved")
    };
    let before = snapshot();
    let error = supervisor::start(&home, &group, &actor).expect_err("unknown model change");
    assert_eq!(
        runtime_session::decision::refused(&error),
        Some(runtime_session::decision::Conflict::UnconfirmedModel)
    );
    assert_eq!(snapshot(), before);
    actor.command.pop();
    group.actors[0] = actor.clone();
    store.save(&group).expect("restore settings");
    assert!(told_after_a_run(&group, &actor).is_empty());
    assert_eq!(
        snapshot()["provider_session_id"],
        before["provider_session_id"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn antigravity_cancel_before_admission_is_bounded_and_keeps_distinct_outcomes() {
    let (temp, home) = fixture();
    let session = Arc::new(analyst(&home, temp.path()).await);
    let lifecycle = AnalystLifecycle::start(Arc::clone(&session));
    let mut events = lifecycle.subscribe();
    lifecycle
        .admit_voice("pending", "DELAY_RECEIPT")
        .await
        .expect("enqueue");
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if std::fs::read_to_string(temp.path().join("fixture_requests.jsonl"))
                .unwrap_or_default()
                .contains("DELAY_RECEIPT")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("provider has prompt, no receipt");
    for id in ["source-a", "source-b"] {
        lifecycle
            .begin_actor_result(id, id, false)
            .await
            .expect("queue result");
    }
    let cancelled = tokio::time::timeout(Duration::from_secs(3), lifecycle.cancel_current()).await;
    // Stop our fixture even on the old deadlock, before asserting.
    if cancelled.is_err() {
        session
            .stop(session.generation())
            .await
            .expect("cleanup old deadlock");
    }
    assert!(
        cancelled
            .expect("cancel must not wait for admission")
            .expect("cancel")
    );
    assert_eq!(lifecycle.queued_inputs(), 0);
    let mut outcomes = std::collections::BTreeMap::new();
    tokio::time::timeout(Duration::from_secs(3), async {
        while outcomes.len() < 3 {
            if let AnalystLifecycleEvent::Completed {
                turn_id,
                delegation_id,
                status,
                ..
            } = events.recv().await.expect("event")
            {
                assert_eq!(status, "cancelled");
                assert!(!turn_id.is_empty());
                assert!(
                    outcomes.insert(delegation_id, turn_id).is_none(),
                    "one outcome per input"
                );
            }
        }
    })
    .await
    .expect("all cancellation outcomes");
    assert_eq!(
        outcomes
            .values()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        3
    );
    let requests =
        std::fs::read_to_string(temp.path().join("fixture_requests.jsonl")).expect("trace");
    assert!(!requests.contains("source-a"));
    assert!(!requests.contains("source-b"));
    let prior = lifecycle
        .admit_voice("pending", "DELAY_RECEIPT")
        .await
        .expect("reuse prior receipt");
    assert!(
        matches!(prior, VoiceDelegationAdmission::Turn(ref receipt) if receipt.turn_id == outcomes["pending"])
    );
    assert_eq!(
        std::fs::read_to_string(temp.path().join("fixture_requests.jsonl"))
            .expect("trace")
            .matches("DELAY_RECEIPT")
            .count(),
        1
    );
    assert!(!lifecycle.is_busy().await);
    assert!(
        session.process_running(),
        "confirmed cancellation keeps the warm session"
    );
    lifecycle
        .admit_voice("after-cancel", "continue safely")
        .await
        .expect("new input");
    assert_eq!(completion(&mut events).await.0, "after-cancel");
    session.stop(session.generation()).await.expect("stop");
}
