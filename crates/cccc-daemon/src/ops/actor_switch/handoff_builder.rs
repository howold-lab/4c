//! Deterministic cross-engine context handoff builder for `actor_switch`.
//!
//! Inspired by Cindy's ledger-first handoff architecture:
//! - Never calls an LLM (zero latency, zero extra token cost).
//! - Treats the group ledger + headless activity journal as the source of truth.
//! - Packages a bounded, structured brief for the incoming engine:
//!   1. Authority & workspace-wins framing.
//!   2. Auto-extracted work ledger (files touched, commands run, failed attempts).
//!   3. Tiered recent conversation replay (full recent turns + condensed earlier turns).
//!   4. On-demand verbatim retrieval instructions (`cccc_message_history`).
//! - Defuses known slash command mentions inside replayed history so ACP CLIs do not
//!   misinterpret historical text as live control commands.

use cccc_contracts::{Actor, Event};
use cccc_core::ledger;
use cccc_core::runtime_switches::Endpoint;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MANAGED_BUDGET_BYTES: usize = 24 * 1024;
const NATIVE_BUDGET_BYTES: usize = 4 * 1024;
const HEADLESS_TAIL_READ_BYTES: u64 = 512 * 1024;
const LEDGER_TAIL_EVENTS: usize = 80;
const DELTA_MAX_NEW_MESSAGES: usize = 40;
const RECENT_FULL_TURNS: usize = 4;
const RECENT_FULL_CHAR_CAP: usize = 900;
const OLDER_EXCERPT_CHAR_CAP: usize = 200;
const CHANGED_FILES_CAP: usize = 12;
const COMMANDS_CAP: usize = 10;
const FAILED_ATTEMPTS_CAP: usize = 8;

const KNOWN_SLASH_COMMANDS: &[&str] = &[
    "boost", "browser", "clear", "cmd", "compact", "goal", "grill-me", "learn", "mr", "plan",
    "pr", "review", "schedule", "swarm", "teamwork",
];

#[derive(Debug, Clone, Default)]
pub(super) struct WorkLedger {
    pub(super) files_touched: Vec<String>,
    pub(super) commands: Vec<String>,
    pub(super) failed_attempts: Vec<String>,
}

impl WorkLedger {
    pub(super) fn count(&self) -> usize {
        self.files_touched.len() + self.commands.len() + self.failed_attempts.len()
    }
}

#[derive(Debug, Clone)]
pub(super) struct HandoffContext {
    pub(super) text: String,
    pub(super) mode: &'static str,
    pub(super) coverage: &'static str,
    pub(super) work_ledger_count: usize,
    pub(super) replayed_messages: usize,
    pub(super) bytes: usize,
    pub(super) watermark_event_id: Option<String>,
}

impl HandoffContext {
    pub(super) fn summary_json(&self) -> Value {
        json!({
            "mode": self.mode,
            "coverage": self.coverage,
            "work_ledger_count": self.work_ledger_count,
            "replayed_messages": self.replayed_messages,
            "bytes": self.bytes,
            "watermark_event_id": self.watermark_event_id,
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct WatermarkEntry {
    last_event_id: String,
    last_ts: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct ActorWatermarks {
    endpoints: BTreeMap<String, WatermarkEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct PendingHandoffRecord {
    pub(super) op_id: String,
    pub(super) mode: String,
    pub(super) handoff_text: String,
    pub(super) consumed: bool,
}

fn endpoint_key(ep: &Endpoint) -> String {
    format!("{}:{}:{}", ep.kind, ep.runtime, ep.source_id)
}

fn watermark_path(state_dir: &Path, actor_id: &str) -> PathBuf {
    state_dir
        .join("runtime_switch_watermarks")
        .join(format!("{actor_id}.json"))
}

fn pending_handoff_path(state_dir: &Path, actor_id: &str) -> PathBuf {
    state_dir
        .join("runtime_switch_pending")
        .join(format!("{actor_id}.json"))
}

fn load_watermarks(state_dir: &Path, actor_id: &str) -> ActorWatermarks {
    let path = watermark_path(state_dir, actor_id);
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

fn save_watermarks(state_dir: &Path, actor_id: &str, marks: &ActorWatermarks) {
    let path = watermark_path(state_dir, actor_id);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(encoded) = serde_json::to_string_pretty(marks) {
        let _ = fs::write(path, encoded);
    }
}

pub(super) fn save_pending_handoff(
    state_dir: &Path,
    actor_id: &str,
    op_id: &str,
    handoff: &HandoffContext,
) {
    let path = pending_handoff_path(state_dir, actor_id);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let record = PendingHandoffRecord {
        op_id: op_id.to_owned(),
        mode: handoff.mode.to_owned(),
        handoff_text: handoff.text.clone(),
        consumed: false,
    };
    if let Ok(encoded) = serde_json::to_string_pretty(&record) {
        let _ = fs::write(path, encoded);
    }
}

/// Atomically consumes a pending lazy-injected handoff record at most once.
#[allow(dead_code)]
pub(super) fn take_pending_handoff(state_dir: &Path, actor_id: &str) -> Option<String> {
    let path = pending_handoff_path(state_dir, actor_id);
    let raw = fs::read_to_string(&path).ok()?;
    let mut record: PendingHandoffRecord = serde_json::from_str(&raw).ok()?;
    if record.consumed || record.handoff_text.trim().is_empty() {
        return None;
    }
    let text = record.handoff_text.clone();
    record.consumed = true;
    if let Ok(encoded) = serde_json::to_string_pretty(&record) {
        let _ = fs::write(&path, encoded);
    }
    Some(text)
}

pub(super) fn build_switch_handoff(
    ledger_path: &Path,
    state_dir: &Path,
    actor: &Actor,
    from: &Endpoint,
    to: &Endpoint,
    op_id: &str,
) -> HandoffContext {
    let budget = if to.is_native() {
        NATIVE_BUDGET_BYTES
    } else {
        MANAGED_BUDGET_BYTES
    };
    let headless_events_path = state_dir.join("headless/events.jsonl");
    let all_messages = read_relevant_messages(ledger_path, &actor.id);
    let mut watermarks = load_watermarks(state_dir, &actor.id);

    // Record the departing engine's latest observed event so switching back later can use delta mode.
    if let Some(latest) = all_messages.last() {
        watermarks.endpoints.insert(
            endpoint_key(from),
            WatermarkEntry {
                last_event_id: latest.id.clone(),
                last_ts: latest.ts.clone(),
            },
        );
        save_watermarks(state_dir, &actor.id, &watermarks);
    }

    // Check if the incoming engine has a valid prior watermark for Cindy-style delta continuation.
    let target_mark = watermarks.endpoints.get(&endpoint_key(to));
    let (mode, messages, watermark_event_id, min_ts) = match target_mark {
        Some(mark) if !mark.last_event_id.is_empty() => {
            if let Some(pos) = all_messages.iter().position(|e| e.id == mark.last_event_id) {
                let delta_slice = &all_messages[pos + 1..];
                if delta_slice.len() <= DELTA_MAX_NEW_MESSAGES {
                    (
                        "delta",
                        delta_slice.to_vec(),
                        Some(mark.last_event_id.clone()),
                        Some(mark.last_ts.as_str()),
                    )
                } else {
                    ("full", all_messages, None, None)
                }
            } else {
                ("full", all_messages, None, None)
            }
        }
        _ => ("full", all_messages, None, None),
    };

    let work = extract_work_ledger(&headless_events_path, &actor.id, min_ts);
    let built = assemble_handoff(&work, &messages, budget, mode, from, to, watermark_event_id);
    save_pending_handoff(state_dir, &actor.id, op_id, &built);
    built
}

fn read_relevant_messages(ledger_path: &Path, actor_id: &str) -> Vec<Event> {
    let Ok(events) = ledger::tail(ledger_path, LEDGER_TAIL_EVENTS) else {
        return Vec::new();
    };
    events
        .into_iter()
        .filter(|event| event.kind == "chat.message")
        .filter(|event| message_is_relevant_to_actor(event, actor_id))
        .collect()
}

fn message_is_relevant_to_actor(event: &Event, actor_id: &str) -> bool {
    if event.by == actor_id || event.by == "user" {
        return true;
    }
    let Some(to) = event.data.get("to").and_then(Value::as_array) else {
        return true;
    };
    if to.is_empty() {
        return true;
    }
    to.iter().any(|target| {
        matches!(
            target.as_str(),
            Some(id) if id == actor_id || id == "@all" || id == "@foreman" || id == "@peers" || id == "user"
        )
    })
}

pub(super) fn extract_work_ledger(
    headless_events_path: &Path,
    actor_id: &str,
    after_ts: Option<&str>,
) -> WorkLedger {
    let raw_lines = read_tail_lines(headless_events_path, HEADLESS_TAIL_READ_BYTES);
    extract_work_ledger_from_lines(&raw_lines, actor_id, after_ts)
}

fn read_tail_lines(path: &Path, max_bytes: u64) -> Vec<String> {
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let Ok(metadata) = file.metadata() else {
        return Vec::new();
    };
    let len = metadata.len();
    if len == 0 {
        return Vec::new();
    }
    let start = len.saturating_sub(max_bytes);
    if file.seek(SeekFrom::Start(start)).is_err() {
        return Vec::new();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    if start > 0 && !lines.is_empty() {
        // Drop potentially partial first line when reading from the middle of a file.
        lines.remove(0);
    }
    lines
}

pub(super) fn extract_work_ledger_from_lines(
    lines: &[String],
    actor_id: &str,
    after_ts: Option<&str>,
) -> WorkLedger {
    let mut files = Vec::new();
    let mut seen_files = BTreeSet::new();
    let mut commands = Vec::new();
    let mut seen_commands = BTreeSet::new();
    let mut failed = Vec::new();
    let mut seen_failed = BTreeSet::new();

    for line in lines {
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if value.get("actor_id").and_then(Value::as_str) != Some(actor_id) {
            continue;
        }
        if let Some(min_ts) = after_ts
            && let Some(ts) = value.get("ts").and_then(Value::as_str)
            && !ts.is_empty()
            && ts <= min_ts
        {
            continue;
        }
        let event_type = value.get("type").and_then(Value::as_str).unwrap_or_default();
        if !event_type.starts_with("headless.activity.") {
            continue;
        }
        let Some(data) = value.get("data").and_then(Value::as_object) else {
            continue;
        };

        if let Some(paths) = data.get("file_paths").and_then(Value::as_array) {
            for item in paths {
                if let Some(path) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    let clean = truncate_chars(&one_line(path), 200);
                    if seen_files.insert(clean.clone()) {
                        files.push(clean);
                    }
                }
            }
        }

        if let Some(cmd) = data
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let status = data
                .get("status")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            let summary = data
                .get("summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            let entry = if summary.starts_with("Failed:") {
                format!("{} -> failed", truncate_chars(&one_line(cmd), 180))
            } else if !status.is_empty() {
                format!("{} -> {status}", truncate_chars(&one_line(cmd), 180))
            } else {
                truncate_chars(&one_line(cmd), 180)
            };
            if seen_commands.insert(entry.clone()) {
                commands.push(entry);
            }
        }

        let summary = data
            .get("summary")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        let status = data
            .get("status")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if summary.starts_with("Failed:") || status.eq_ignore_ascii_case("failed") {
            let detail = data
                .get("detail")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default();
            let line_text = if !detail.is_empty() && !summary.contains(detail) {
                format!(
                    "{} ({})",
                    truncate_chars(&one_line(summary), 160),
                    truncate_chars(&one_line(detail), 120)
                )
            } else {
                truncate_chars(&one_line(summary), 200)
            };
            if !line_text.is_empty() && seen_failed.insert(line_text.clone()) {
                failed.push(line_text);
            }
        }
    }

    WorkLedger {
        files_touched: keep_tail(files, CHANGED_FILES_CAP),
        commands: keep_tail(commands, COMMANDS_CAP),
        failed_attempts: keep_tail(failed, FAILED_ATTEMPTS_CAP),
    }
}

pub(super) fn assemble_handoff(
    work: &WorkLedger,
    messages: &[Event],
    budget_bytes: usize,
    mode: &'static str,
    from: &Endpoint,
    to: &Endpoint,
    watermark_event_id: Option<String>,
) -> HandoffContext {
    let opening = if mode == "delta" {
        format!(
            "<prior_task_context mode=\"delta\" from=\"{}\" to=\"{}\">\nYou ({}) worked on this task earlier; {} handled it while you were away, and now it is switching back to you. Below is only the incremental update since you left.",
            from.runtime, to.runtime, to.runtime, from.runtime
        )
    } else {
        format!(
            "<prior_task_context mode=\"full\" from=\"{}\" to=\"{}\">\nThis conversation was previously handled by {}; from here on you ({}) continue it.",
            from.runtime, to.runtime, from.runtime, to.runtime
        )
    };
    let mut header = vec![
        opening,
        "Continue naturally in the first person without repeating this handoff wrapper.".to_owned(),
        "Workspace always wins: before editing, check actual workspace files or git status/diff. When any prior record conflicts with the current workspace, trust the workspace.".to_owned(),
    ];

    if work.count() > 0 {
        header.push(String::new());
        header.push("== Work ledger (auto-extracted) ==".to_owned());
        if !work.files_touched.is_empty() {
            header.push("Files touched:".to_owned());
            for path in &work.files_touched {
                header.push(format!("- {}", defuse_slash_commands(path)));
            }
        }
        if !work.commands.is_empty() {
            header.push("Commands (most recent):".to_owned());
            for cmd in &work.commands {
                header.push(format!("- {}", defuse_slash_commands(cmd)));
            }
        }
        if !work.failed_attempts.is_empty() {
            header.push("Failed attempts (avoid repeating blindly):".to_owned());
            for attempt in &work.failed_attempts {
                header.push(format!("- {}", defuse_slash_commands(attempt)));
            }
        }
    }

    let footer = vec![
        String::new(),
        "== Retrieving earlier verbatim history (only when needed) ==".to_owned(),
        "If an earlier detail was omitted above, call cccc_message_history with a bounded limit before guessing. Retrieved verbatim text outranks condensed excerpts; workspace files outrank both.".to_owned(),
        "</prior_task_context>".to_owned(),
    ];

    let header_text = header.join("\n");
    let footer_text = footer.join("\n");
    let fixed_bytes = header_text.len() + footer_text.len() + 64;
    let replay_budget = budget_bytes.saturating_sub(fixed_bytes);

    let total_messages = messages.len();
    let mut formatted_entries: Vec<String> = Vec::with_capacity(total_messages);
    for (index, event) in messages.iter().enumerate() {
        let raw_text = event
            .data
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default();
        if raw_text.is_empty() {
            continue;
        }
        let is_recent = total_messages.saturating_sub(index) <= RECENT_FULL_TURNS;
        let cap = if is_recent {
            RECENT_FULL_CHAR_CAP
        } else {
            OLDER_EXCERPT_CHAR_CAP
        };
        let sanitized = defuse_slash_commands(&truncate_chars(&one_line(raw_text), cap));
        let speaker = if event.by.is_empty() {
            "unknown"
        } else {
            event.by.as_str()
        };
        formatted_entries.push(format!("- [{speaker}] {sanitized}"));
    }

    let mut selected_rev = Vec::new();
    let mut used_bytes = 0usize;
    let mut omitted = 0usize;
    for entry in formatted_entries.iter().rev() {
        let entry_bytes = entry.len() + 1;
        if used_bytes + entry_bytes > replay_budget && !selected_rev.is_empty() {
            omitted += 1;
            continue;
        }
        if used_bytes + entry_bytes > replay_budget {
            // Even a single entry exceeds the tiny budget; clip it cleanly.
            let clipped = truncate_utf8_bytes(entry, replay_budget);
            if !clipped.is_empty() {
                selected_rev.push(clipped);
            }
            omitted += 1;
            continue;
        }
        used_bytes += entry_bytes;
        selected_rev.push(entry.clone());
    }
    selected_rev.reverse();

    let mut sections = vec![header_text];
    if !selected_rev.is_empty() {
        sections.push(String::new());
        sections.push("== Recent conversation replay ==".to_owned());
        if omitted > 0 {
            sections.push(format!(
                "[... {omitted} earlier message(s) omitted to fit handoff budget; use cccc_message_history if needed ...]"
            ));
        }
        sections.extend(selected_rev.iter().cloned());
    }
    sections.push(footer_text);

    let text = sections.join("\n");
    let coverage = if omitted > 0 || total_messages >= LEDGER_TAIL_EVENTS {
        "condensed"
    } else {
        "complete"
    };
    let bytes = text.len();
    HandoffContext {
        text,
        mode,
        coverage,
        work_ledger_count: work.count(),
        replayed_messages: selected_rev.len(),
        bytes,
        watermark_event_id,
    }
}

/// Defuses standalone slash command tokens (e.g. `/plan`, `/review`, `/ns:cmd`) inside
/// replayed handoff prose so ACP CLIs do not trigger slash commands while reading history,
/// while preserving ordinary filesystem paths (`/Users/foo`, `src/app.ts`) and URLs.
pub(super) fn defuse_slash_commands(text: &str) -> String {
    if !text.contains('/') {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last_copied = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        if bytes[i] != b'/' {
            i += 1;
            continue;
        }
        if i > 0 && is_blocked_before_slash(bytes[i - 1]) {
            i += 1;
            continue;
        }
        let start = i + 1;
        if start >= bytes.len() || !bytes[start].is_ascii_alphabetic() {
            i += 1;
            continue;
        }
        let mut cursor = start + 1;
        while cursor < bytes.len() && is_command_ident(bytes[cursor]) {
            cursor += 1;
        }
        let mut has_namespace = false;
        if cursor + 1 < bytes.len()
            && bytes[cursor] == b':'
            && bytes[cursor + 1].is_ascii_alphabetic()
        {
            has_namespace = true;
            cursor += 2;
            while cursor < bytes.len() && is_command_ident(bytes[cursor]) {
                cursor += 1;
            }
        }
        if cursor < bytes.len() {
            let next = bytes[cursor];
            if is_blocked_after_command(next) {
                i += 1;
                continue;
            }
            if next == b'.'
                && cursor + 1 < bytes.len()
                && (bytes[cursor + 1].is_ascii_alphanumeric() || bytes[cursor + 1] == b'_')
            {
                i += 1;
                continue;
            }
        }
        let token = &text[start..cursor];
        let lower = token.to_ascii_lowercase();
        if !has_namespace && !KNOWN_SLASH_COMMANDS.contains(&lower.as_str()) {
            i += 1;
            continue;
        }
        out.push_str(&text[last_copied..i]);
        out.push_str(token);
        last_copied = cursor;
        i = cursor;
    }

    if last_copied == 0 {
        return text.to_owned();
    }
    out.push_str(&text[last_copied..]);
    out
}

fn is_command_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

fn is_blocked_before_slash(byte: u8) -> bool {
    is_command_ident(byte)
        || matches!(
            byte,
            b'@' | b'.' | b'~' | b'<' | b'=' | b':' | b'/' | b'\\'
        )
}

fn is_blocked_after_command(byte: u8) -> bool {
    is_command_ident(byte) || matches!(byte, b'/' | b'\\' | b':')
}

fn one_line(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        return value.to_owned();
    }
    let prefix: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    format!("{}…", prefix.trim_end())
}

fn truncate_utf8_bytes(value: &str, max_bytes: usize) -> String {
    if value.len() <= max_bytes {
        return value.to_owned();
    }
    let mut end = max_bytes.min(value.len());
    while end > 0 && !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

fn keep_tail<T>(mut items: Vec<T>, cap: usize) -> Vec<T> {
    if items.len() > cap {
        let drop = items.len() - cap;
        items.drain(..drop);
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defuses_known_and_namespaced_slash_commands_without_corrupting_paths_or_urls() {
        let input = "Earlier we ran /plan and /review and /custom:deploy on /Users/alice/plan/file.rs and https://example.com/plan";
        let output = defuse_slash_commands(input);
        assert_eq!(
            output,
            "Earlier we ran plan and review and custom:deploy on /Users/alice/plan/file.rs and https://example.com/plan"
        );
    }

    #[test]
    fn extracts_work_ledger_only_for_target_actor() {
        let lines = vec![
            json!({
                "actor_id": "a1",
                "type": "headless.activity.completed",
                "data": {
                    "kind": "tool",
                    "status": "completed",
                    "summary": "Edited runtimeModes",
                    "file_paths": ["web/src/utils/runtimeModes.ts"]
                }
            })
            .to_string(),
            json!({
                "actor_id": "a1",
                "type": "headless.activity.completed",
                "data": {
                    "kind": "tool",
                    "status": "completed",
                    "summary": "Failed: cargo test",
                    "command": "cargo test -p cccc-daemon",
                    "detail": "exit code 101"
                }
            })
            .to_string(),
            json!({
                "actor_id": "other",
                "type": "headless.activity.completed",
                "data": {
                    "kind": "tool",
                    "status": "completed",
                    "summary": "Unrelated",
                    "file_paths": ["secret/other.rs"]
                }
            })
            .to_string(),
        ];

        let ledger = extract_work_ledger_from_lines(&lines, "a1", None);
        assert_eq!(ledger.files_touched, vec!["web/src/utils/runtimeModes.ts"]);
        assert_eq!(ledger.commands, vec!["cargo test -p cccc-daemon -> failed"]);
        assert_eq!(ledger.failed_attempts, vec!["Failed: cargo test (exit code 101)"]);
    }

    #[test]
    fn enforces_budget_and_marks_condensed_when_omitting_older_messages() {
        let mut events = Vec::new();
        for index in 0..20 {
            let mut event = Event::new("chat.message", "g1");
            event.by = if index % 2 == 0 { "user" } else { "a1" }.into();
            event.data.insert(
                "text".into(),
                json!(format!("Turn {index}: {}", "context ".repeat(35))),
            );
            events.push(event);
        }
        let work = WorkLedger {
            files_touched: vec!["src/main.rs".into()],
            commands: vec!["cargo check -> completed".into()],
            failed_attempts: Vec::new(),
        };
        let from = Endpoint {
            kind: "managed".into(),
            runtime: "antigravity".into(),
            source_id: String::new(),
        };
        let to = Endpoint {
            kind: "managed".into(),
            runtime: "copilot".into(),
            source_id: String::new(),
        };
        let built = assemble_handoff(&work, &events, 1_800, "full", &from, &to, None);
        assert_eq!(built.mode, "full");
        assert_eq!(built.coverage, "condensed");
        assert!(built.text.contains("Workspace always wins"));
        assert!(built.text.contains("== Work ledger (auto-extracted) =="));
        assert!(built.text.contains("src/main.rs"));
        assert!(built.text.contains("Turn 19:"));
        assert!(built.replayed_messages < 20);
    }

    #[test]
    fn uses_delta_mode_on_return_switch_and_consumes_pending_handoff_once() {
        let temp = tempfile::tempdir().expect("tempdir");
        let ledger_path = temp.path().join("ledger.jsonl");
        let state_dir = temp.path().join("state");
        fs::create_dir_all(&state_dir).expect("state dir");

        let mut e1 = Event::new("chat.message", "g1");
        e1.id = "ev-1".into();
        e1.by = "user".into();
        e1.ts = "2026-12-24T08:00:00Z".into();
        e1.data.insert("text".into(), json!("Initial task before switch"));
        ledger::append(&ledger_path, &e1).expect("append e1");

        let actor = Actor::new("a1");
        let ep_a = Endpoint {
            kind: "managed".into(),
            runtime: "antigravity".into(),
            source_id: String::new(),
        };
        let ep_b = Endpoint {
            kind: "managed".into(),
            runtime: "copilot".into(),
            source_id: String::new(),
        };

        // Switch A -> B: full mode, records A's watermark at ev-1.
        let h1 = build_switch_handoff(&ledger_path, &state_dir, &actor, &ep_a, &ep_b, "op-1");
        assert_eq!(h1.mode, "full");
        assert_eq!(h1.replayed_messages, 1);

        // Append a new message while B is driving.
        let mut e2 = Event::new("chat.message", "g1");
        e2.id = "ev-2".into();
        e2.by = "user".into();
        e2.ts = "2026-12-24T08:05:00Z".into();
        e2.data.insert("text".into(), json!("Follow-up done while B was active"));
        ledger::append(&ledger_path, &e2).expect("append e2");

        // Switch B -> A: delta mode, replays only ev-2 since A's watermark ev-1.
        let h2 = build_switch_handoff(&ledger_path, &state_dir, &actor, &ep_b, &ep_a, "op-2");
        assert_eq!(h2.mode, "delta");
        assert_eq!(h2.watermark_event_id.as_deref(), Some("ev-1"));
        assert_eq!(h2.replayed_messages, 1);
        assert!(h2.text.contains("mode=\"delta\""));
        assert!(h2.text.contains("Follow-up done while B was active"));
        assert!(!h2.text.contains("Initial task before switch"));

        // Lazy consumption returns the handoff once, then None.
        let first = take_pending_handoff(&state_dir, "a1");
        assert!(first.is_some());
        let second = take_pending_handoff(&state_dir, "a1");
        assert!(second.is_none());
    }
}
