use super::super::*;
use super::fake_server::{fake_analyst_server, fake_disconnecting_analyst_server};
use crate::ops::codex_voice_analyst::{AnalystSession, WorkspaceBinding};
use cccc_core::{HomeLayout, voice_recording_lease};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[tokio::test]
async fn grok_request_ids_are_fenced_by_call_while_projected_context_retains_raw_ids() {
    use cccc_contracts::codex_voice::VoiceProvider;
    use std::sync::atomic::Ordering;
    let temp = tempfile::tempdir().expect("Grok fixture");
    let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
    home.initialize().expect("home");
    let (endpoint, server, starts, steers) = fake_analyst_server().await;
    let session = AnalystSession::connect_for_test(
        WorkspaceBinding {
            root: temp.path().into(),
        },
        "shared-analyst".into(),
        endpoint,
        "codex".into(),
    )
    .await
    .expect("Analyst fixture");
    let analyst = Arc::new(CodexVoiceAnalyst::from_session(session));
    let event = json!({"type":"response.function_call_arguments.done", "name":"cccc_investigate", "call_id":"same-raw-call", "arguments":"{\"request\":\"Inspect the current request\"}"});
    let mut identities = Vec::new();
    for _ in 0..2 {
        let call = CodexVoiceCall::start_with_provider(
            &home,
            Some(Arc::clone(&analyst)),
            None,
            VoiceProvider::Grok,
        )
        .await
        .expect("Grok call");
        let VoiceDelegationAdmission::Turn(receipt) = call
            .route_provider_event(call.generation(), &event, &Default::default())
            .await
            .expect("admitted")
            .expect("tool")
        else {
            panic!("controlled fixture turn");
        };
        identities.push(receipt.delegation_id.clone());
        assert!(
            receipt
                .delegation_id
                .starts_with(&format!("grok:{}:", call.generation()))
        );
        assert!(
            call.route_provider_event("stale-call", &event, &Default::default())
                .await
                .is_err()
        );
        call.route_provider_event(call.generation(), &event, &Default::default())
            .await
            .expect("duplicate is idempotent");
        let commands = call
            .take_final_projection(
                call.generation(),
                &receipt.delegation_id,
                &receipt.turn_id,
                "Scoped final result",
            )
            .await
            .expect("project")
            .expect("result")
            .commands;
        let text = commands
            .iter()
            .filter_map(|command| command["content"][0]["text"].as_str())
            .collect::<String>();
        assert!(text.contains("\"cccc_investigation_calls\":[\"same-raw-call\"]"));
        assert!(text.contains("\"completed\":true"));
        assert!(text.contains("Scoped final result"));
        call.stop(call.generation()).await.expect("stop audio");
    }
    assert_ne!(identities[0], identities[1]);
    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(steers.load(Ordering::SeqCst), 1);
    analyst.shutdown().await.expect("cleanup");
    server.await.expect("fixture");
}

#[tokio::test]
async fn realtime_call_rebinds_chet_without_replacing_its_recording_lease() {
    use cccc_contracts::codex_voice::relay::VoiceRelayPrincipal;

    let temp = tempfile::tempdir().expect("tempdir");
    let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
    home.initialize().expect("initialize");
    let root = temp.path().join("root");
    std::fs::create_dir_all(&root).expect("root");
    let call = CodexVoiceCall::start_realtime(&home, None, &VoiceRelayPrincipal::Local)
        .await
        .expect("realtime call");
    let lease = call.relay_lease_id().expect("recording lease");
    assert!(call.analyst().is_none());

    for generation in ["old-chet", "new-chet"] {
        let (endpoint, server, _, _) = fake_analyst_server().await;
        let session = AnalystSession::connect_for_test(
            WorkspaceBinding { root: root.clone() },
            generation.into(),
            endpoint,
            PathBuf::from("codex"),
        )
        .await
        .expect("test Analyst");
        let analyst = Arc::new(CodexVoiceAnalyst::from_session(session));
        call.bind_realtime_analyst(Arc::clone(&analyst))
            .expect("bind");
        assert!(!call.detach_realtime_analyst("stale-generation"));
        if generation == "new-chet" {
            assert!(!call.detach_realtime_analyst("old-chet"));
        }
        assert!(Arc::ptr_eq(&call.analyst().expect("bound"), &analyst));
        assert!(call.bind_realtime_analyst(Arc::clone(&analyst)).is_err());
        assert!(call.detach_realtime_analyst(generation));
        assert!(call.analyst().is_none());
        assert_eq!(call.relay_lease_id().expect("same recording lease"), lease);
        call.heartbeat(call.generation())
            .expect("call is still live");
        analyst.shutdown().await.expect("shut down test Analyst");
        server.await.expect("fake Analyst server");
    }
    call.stop(call.generation())
        .await
        .expect("stop realtime call");
}

#[tokio::test]
async fn analyst_disconnect_is_generation_bound_and_call_drop_releases_the_lease() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
    home.initialize().expect("initialize");
    let root = temp.path().join("root");
    std::fs::create_dir_all(&root).expect("root");
    let (endpoint, server) = fake_disconnecting_analyst_server().await;
    let analyst = AnalystSession::connect_for_test(
        WorkspaceBinding { root },
        "analyst-disconnect".into(),
        endpoint,
        PathBuf::from("codex"),
    )
    .await
    .expect("Analyst");
    let lease =
        CallLease::acquire(&home, "g_voice", "Voice", "codex-voice:call-d").expect("call lease");
    let call = CodexVoiceCall {
        provider: cccc_contracts::codex_voice::VoiceProvider::Codex,
        application_context: None,
        generation: "call-d".into(),
        analyst: Mutex::new(Some(Arc::new(CodexVoiceAnalyst::from_session(analyst)))),
        realtime: false,
        lease,
        state: tokio::sync::Mutex::new(CallState::default()),
    };
    let mut events = call.subscribe_analyst();
    assert!(
        call.begin_delegation(
            "call-d",
            &ProviderDelegation {
                id: "provider-ambiguous".into(),
                text: "disconnect while starting".into(),
            },
        )
        .await
        .is_err()
    );
    let disconnected = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let event = events.recv().await.expect("Analyst event");
            if event.message["method"]
                == super::super::super::codex_voice_analyst::MANAGED_AGENT_DISCONNECTED_METHOD
            {
                return event;
            }
        }
    })
    .await
    .expect("disconnect event");
    assert_eq!(disconnected.generation, "analyst-disconnect");
    drop(call);
    assert_eq!(
        voice_recording_lease::current(&home).expect("recording lease state"),
        json!({})
    );
    server.await.expect("disconnecting Analyst server");
}
