//! Automatic outbound bridge from structured ACP final text to CCCC group chat.
//!
//! When an ACP member completes a turn without explicitly calling
//! `cccc_message_reply` / `cccc_message_send` via MCP, this bridge persists its
//! final assistant text as a normal `chat.message` reply to the triggering
//! sender. If the member already posted a `chat.message` via MCP during the
//! turn, the bridge steps aside to guarantee zero duplicate replies.

use cccc_contracts::{ActorRuntime, DaemonRequest, Event};
use cccc_core::{GroupStore, HomeLayout};
use serde_json::{Map, json};

const MAX_ACCUMULATED_BYTES: usize = 256 * 1024;
const LEDGER_TAIL_SCAN: usize = 60;

pub(super) fn append_text(buffer: &mut String, delta: &str) {
    if delta.is_empty() || buffer.len() >= MAX_ACCUMULATED_BYTES {
        return;
    }
    let remaining = MAX_ACCUMULATED_BYTES.saturating_sub(buffer.len());
    if delta.len() <= remaining {
        buffer.push_str(delta);
    } else {
        let mut end = remaining;
        while end > 0 && !delta.is_char_boundary(end) {
            end -= 1;
        }
        buffer.push_str(&delta[..end]);
    }
}

/// Filters out short internal housekeeping summaries emitted by MCP-enabled
/// agents after they already replied via `cccc_message_reply`.
pub(super) fn is_internal_mcp_housekeeping(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.starts_with("已回复用户消息")
        || trimmed.starts_with("已回复消息")
        || trimmed.starts_with("已向用户回复")
        || trimmed.starts_with("已完成回复")
        || trimmed.starts_with("已发送回复")
        || trimmed.starts_with("已通过 cccc_message_reply")
        || trimmed.starts_with("已通过 `cccc_message_reply`")
        || lower.starts_with("replied to user")
        || lower.starts_with("replied to the user")
        || lower.starts_with("sent the reply via cccc_message_reply")
        || lower.starts_with("sent the reply via `cccc_message_reply`")
    {
        return true;
    }
    false
}

/// Checks whether `actor_id` already published a `chat.message` in `events`
/// after the triggering event (or after `started_at` when no source event id
/// exists) and resolves the recipient for the bridged reply.
fn resolve_bridge_target(
    events: &[Event],
    actor_id: &str,
    source_event_id: Option<&str>,
    started_at: &str,
    runtime: ActorRuntime,
) -> Option<(Vec<String>, Option<String>)> {
    let source_idx = source_event_id
        .filter(|id| !id.trim().is_empty())
        .and_then(|id| events.iter().rposition(|ev| ev.id == id));

    if let Some(idx) = source_idx {
        let source_ev = &events[idx];
        // Only bridge replies to real chat messages, not internal system notices.
        if source_ev.kind != "chat.message" {
            return None;
        }
        if events[idx + 1..]
            .iter()
            .any(|ev| ev.kind == "chat.message" && ev.by == actor_id)
        {
            return None;
        }
        let sender = source_ev.by.trim();
        if sender.is_empty() || sender == actor_id || sender == "system" {
            return None;
        }
        return Some((vec![sender.to_owned()], Some(source_ev.id.clone())));
    }

    // Without a tracked source event id, only bridge standalone ACP plugins
    // (which do not rely on MCP) and still verify no post-start chat message exists.
    if runtime != ActorRuntime::AcpPlugin {
        return None;
    }
    if events.iter().rev().any(|ev| {
        ev.kind == "chat.message" && ev.by == actor_id && ev.ts.as_str() >= started_at
    }) {
        return None;
    }
    let last_user_id = events
        .iter()
        .rev()
        .find(|ev| ev.kind == "chat.message" && ev.by == "user")
        .map(|ev| ev.id.clone());
    Some((vec!["user".into()], last_user_id))
}

pub(super) fn maybe_publish_reply(
    home: &HomeLayout,
    group_id: &str,
    actor_id: &str,
    runtime: ActorRuntime,
    generation: &str,
    turn_id: &str,
    source_event_id: Option<&str>,
    started_at: &str,
    accumulated_text: &str,
) {
    let text = accumulated_text.trim();
    if text.is_empty() || is_internal_mcp_housekeeping(text) {
        return;
    }
    let Ok(store) = GroupStore::new(home.clone()) else {
        return;
    };
    let Ok(group) = store.load(group_id) else {
        return;
    };
    let Ok(ledger_path) = store.ledger_path(&group.group_id) else {
        return;
    };
    let events = cccc_core::ledger::tail(&ledger_path, LEDGER_TAIL_SCAN).unwrap_or_default();
    let Some((to, reply_to)) =
        resolve_bridge_target(&events, actor_id, source_event_id, started_at, runtime)
    else {
        return;
    };

    let client_id = format!("acp-bridge:{generation}:{turn_id}");
    let mut args = Map::from_iter([
        ("group_id".into(), json!(group.group_id)),
        ("by".into(), json!(actor_id)),
        ("text".into(), json!(text)),
        ("to".into(), json!(to)),
        ("message_mode".into(), json!("send")),
        ("client_id".into(), json!(client_id)),
        ("format".into(), json!("plain")),
    ]);
    if let Some(parent) = reply_to {
        args.insert("reply_to".into(), json!(parent));
    }
    let request = DaemonRequest {
        v: 1,
        op: "send".into(),
        args,
    };
    if let Err(error) = super::super::messaging::send_local_session(home, &request) {
        tracing::warn!(
            %group_id,
            %actor_id,
            %turn_id,
            code = %error.code,
            error = %error.message,
            "ACP outbound auto-bridge failed"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, by: &str, ts: &str, text: &str) -> Event {
        let mut ev = Event::new("chat.message", "g_test");
        ev.id = id.into();
        ev.by = by.into();
        ev.ts = ts.into();
        ev.data.insert("text".into(), json!(text));
        ev
    }

    #[test]
    fn bridges_reply_when_actor_did_not_call_mcp_after_user_message() {
        let events = vec![chat("u1", "user", "2026-12-24T10:00:00Z", "hello")];
        let target = resolve_bridge_target(
            &events,
            "antigravity-1",
            Some("u1"),
            "2026-12-24T10:00:01Z",
            ActorRuntime::Antigravity,
        );
        assert_eq!(target, Some((vec!["user".into()], Some("u1".into()))));
    }

    #[test]
    fn skips_bridge_when_actor_already_replied_via_mcp() {
        let events = vec![
            chat("u1", "user", "2026-12-24T10:00:00Z", "hello"),
            chat("r1", "antigravity-1", "2026-12-24T10:00:02Z", "hi via mcp"),
        ];
        let target = resolve_bridge_target(
            &events,
            "antigravity-1",
            Some("u1"),
            "2026-12-24T10:00:01Z",
            ActorRuntime::Antigravity,
        );
        assert_eq!(target, None);
    }

    #[test]
    fn filters_internal_mcp_housekeeping_lines() {
        assert!(is_internal_mcp_housekeeping("已回复用户消息 `abc123`"));
        assert!(is_internal_mcp_housekeeping("Replied to user via MCP"));
        assert!(!is_internal_mcp_housekeeping("已完成代码修改，共改动 2 个文件。"));
    }

    #[test]
    fn ignores_non_chat_trigger_events() {
        let mut notify = Event::new("system.notify", "g_test");
        notify.id = "sys1".into();
        notify.by = "system".into();
        let target = resolve_bridge_target(
            &[notify],
            "antigravity-1",
            Some("sys1"),
            "2026-12-24T10:00:01Z",
            ActorRuntime::Antigravity,
        );
        assert_eq!(target, None);
    }

    #[test]
    fn publishes_bridged_reply_into_real_group_ledger_and_dedupes() {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = HomeLayout::from_path(temp.path()).expect("home");
        let store = GroupStore::new(home.clone()).expect("store");
        let mut group = store.create("acp-bridge-test", "").expect("group");
        let mut actor = cccc_contracts::Actor::new("acp-demo-1");
        actor.runtime = ActorRuntime::AcpPlugin;
        actor.runtime_mode = cccc_contracts::RuntimeMode::Acp;
        actor.acp_plugin_id = "local-acp-demo".into();
        cccc_core::actors::add(&mut group, actor).expect("add actor");
        store.save(&group).expect("save group");

        let ledger_path = store.ledger_path(&group.group_id).expect("ledger");
        let mut user_msg = Event::new("chat.message", &group.group_id);
        user_msg.by = "user".into();
        user_msg.data.insert("text".into(), json!("hello plugin"));
        user_msg.data.insert("to".into(), json!(["@foreman"]));
        cccc_core::ledger::append(&ledger_path, &user_msg).expect("append user");

        maybe_publish_reply(
            &home,
            &group.group_id,
            "acp-demo-1",
            ActorRuntime::AcpPlugin,
            "gen-1",
            "turn-1",
            None,
            &user_msg.ts,
            "你好，这是纯 ACP 自动桥接回复。",
        );

        let events = cccc_core::ledger::tail(&ledger_path, 20).expect("tail");
        let replies: Vec<_> = events
            .iter()
            .filter(|ev| ev.kind == "chat.message" && ev.by == "acp-demo-1")
            .collect();
        assert_eq!(replies.len(), 1, "expected 1 bridged reply, got: {events:?}");
        assert_eq!(
            replies[0].data["text"].as_str(),
            Some("你好，这是纯 ACP 自动桥接回复。")
        );

        // Calling a second time must be idempotent / skipped.
        maybe_publish_reply(
            &home,
            &group.group_id,
            "acp-demo-1",
            ActorRuntime::AcpPlugin,
            "gen-1",
            "turn-1",
            None,
            &user_msg.ts,
            "你好，这是纯 ACP 自动桥接回复。",
        );
        let events_after = cccc_core::ledger::tail(&ledger_path, 20).expect("tail");
        let replies_after: Vec<_> = events_after
            .iter()
            .filter(|ev| ev.kind == "chat.message" && ev.by == "acp-demo-1")
            .collect();
        assert_eq!(replies_after.len(), 1);
    }
}
