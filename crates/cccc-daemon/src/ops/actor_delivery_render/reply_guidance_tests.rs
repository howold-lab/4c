use super::*;
use serde_json::json;

#[test]
fn message_and_system_headers_show_only_readable_event_timestamps() {
    let group = test_group();
    let mut event = Event::new("chat.message", "g_test");
    event.id = "event-late".into();
    event.by = "user".into();
    event.data = json!({"to":["codex-1"], "text":"line one\nline two"})
        .as_object()
        .cloned()
        .expect("object");
    event.ts = "2026-10-27T23:53:59.779834Z".into();
    let rendered = render_batch(&group, &[event.clone()]).expect("rendered");
    let header = rendered.lines().next().expect("header line");
    assert_eq!(
        header,
        "[cccc] user → codex-1 [event_id=event-late sent=2026-10-27T23:53:59Z]:"
    );

    event.ts = "not a timestamp".into();
    let rendered = render_batch(&group, &[event]).expect("rendered");
    assert!(rendered.starts_with("[cccc] user → codex-1 [event_id=event-late]:\nline one"));

    let mut event = Event::new("system.notify", "g_test");
    event.ts = "2026-10-28T01:33:18.120000Z".into();
    event.data = json!({"kind":"info","title":"notice"})
        .as_object()
        .cloned()
        .expect("object");
    let rendered = render_batch(&group, &[event]).expect("rendered");
    assert!(rendered.starts_with("[cccc] SYSTEM (info) [sent=2026-10-28T01:33:18Z]: "));

    let mut first = Event::new("chat.message", "g_test");
    first.id = "event-first".into();
    first.by = "reviewer".into();
    first.data = json!({"to":["lead"],"text":"first"})
        .as_object()
        .cloned()
        .expect("event data");
    let mut second = Event::new("chat.message", "g_test");
    second.id = "event-second".into();
    second.by = "backend".into();
    second.data = json!({"to":["lead"],"text":"second"})
        .as_object()
        .cloned()
        .expect("event data");
    first.ts = "2026-10-28T01:45:03.676332Z".into();
    second.ts = "2026-10-28T10:46:00+09:00".into();

    let rendered = render_batch(&group, &[first, second]).expect("batch");
    assert!(rendered.starts_with("[cccc] 2 new messages:"));
    assert!(rendered.contains(
        "[cccc] reviewer → lead [event_id=event-first sent=2026-10-28T01:45:03Z]: first"
    ));
    assert!(rendered.contains(
        "[cccc] backend → lead [event_id=event-second sent=2026-10-28T01:46:00Z]: second"
    ));
    assert_eq!(
        rendered
            .matches(reply_guidance::DELIVERY_REPLY_GUIDANCE)
            .count(),
        1
    );
    assert!(!rendered.contains(cccc_core::system_prompt::NEW_MESSAGE_MODE_GUIDANCE));
}

#[test]
fn direct_acp_actor_omits_mcp_reply_footer_only_for_plain_user_messages() {
    let temp = tempfile::tempdir().expect("tempdir");
    let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
    let mut group = test_group();
    let mut acp_actor = cccc_contracts::Actor::new("antigravity-1");
    acp_actor.runtime = cccc_contracts::ActorRuntime::Antigravity;
    acp_actor.runtime_mode = cccc_contracts::RuntimeMode::Acp;
    group.actors.push(acp_actor);

    let mut pty_actor = cccc_contracts::Actor::new("claude-1");
    pty_actor.runtime = cccc_contracts::ActorRuntime::Claude;
    group.actors.push(pty_actor);

    let mut user_ev = Event::new("chat.message", "g_test");
    user_ev.id = "ev-user-1".into();
    user_ev.by = "user".into();
    user_ev.data = json!({"to":["@foreman"], "text":"你好"}).as_object().cloned().unwrap();

    let acp_rendered =
        render_batch_with_mail_context(&home, &group, "antigravity-1", &[user_ev.clone()])
            .expect("acp rendered");
    assert!(
        !acp_rendered.contains(reply_guidance::DELIVERY_REPLY_GUIDANCE),
        "ACP actor must not receive forced MCP reply footer for user message: {acp_rendered}"
    );

    let pty_rendered =
        render_batch_with_mail_context(&home, &group, "claude-1", &[user_ev])
            .expect("pty rendered");
    assert!(
        pty_rendered.contains(reply_guidance::DELIVERY_REPLY_GUIDANCE),
        "PTY actor must retain MCP reply footer"
    );

    let mut peer_ev = Event::new("chat.message", "g_test");
    peer_ev.id = "ev-peer-1".into();
    peer_ev.by = "claude-1".into();
    peer_ev.data = json!({"to":["antigravity-1"], "text":"请协助检查"})
        .as_object()
        .cloned()
        .unwrap();
    let peer_rendered =
        render_batch_with_mail_context(&home, &group, "antigravity-1", &[peer_ev])
            .expect("peer rendered");
    assert!(
        peer_rendered.contains(reply_guidance::DELIVERY_REPLY_GUIDANCE),
        "Agent-to-agent messages must retain explicit MCP reply footer"
    );
}
