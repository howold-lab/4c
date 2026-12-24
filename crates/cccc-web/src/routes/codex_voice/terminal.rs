use super::TerminalQuery;
use axum::extract::ws::{Message, WebSocket};
use base64::{Engine, engine::general_purpose::STANDARD};
use cccc_daemon::session_owner::chet::terminal::{
    Attach, Command, InputOutcome, Opened, PAGE_BYTES, Update,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;

use super::super::terminal_ws_flow::{OutputFlow, output_ack_cursor};
use super::super::terminal_ws_protocol::{frame, send_output_frame};
use crate::AppState;

const TERMINAL_OUTPUT_PAGE_BYTES: usize = 64 * 1024;

pub(super) async fn serve(
    mut socket: WebSocket,
    state: AppState,
    session: Arc<crate::codex_voice::AnalystRuntime>,
    query: TerminalQuery,
    principal: crate::auth::Principal,
) {
    if !principal.current_admin(&state.home).unwrap_or(false) {
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    let control = !query.mode.trim().eq_ignore_ascii_case("viewer");
    let takeover = control && query.takeover;
    let options = Attach {
        control,
        takeover,
        since: query.since,
        snapshot: query.bootstrap.as_deref() == Some("snapshot_v1"),
        size: if takeover {
            requested_terminal_size(&query)
        } else {
            None
        },
        allow_start: !session.restart_required(),
    };
    let opened = match session
        .terminal_action::<Opened>(Command::Attach(options))
        .await
    {
        Ok(opened) => opened,
        Err(error) => {
            tracing::warn!(%error, "Voice Analyst terminal attach failed");
            send_terminal_error(
                &mut socket,
                "codex_voice_terminal_unavailable",
                "Chet's activity terminal is unavailable.",
            )
            .await;
            return;
        }
    };
    let id = opened.id;
    serve_attachment(socket, state, &session, query, principal, opened).await;
    let _ = session.terminal_action::<()>(Command::Detach { id }).await;
}

async fn serve_attachment(
    mut socket: WebSocket,
    state: AppState,
    session: &crate::codex_voice::AnalystRuntime,
    query: TerminalQuery,
    principal: crate::auth::Principal,
    opened: Opened,
) {
    if !principal.current_admin(&state.home).unwrap_or(false) {
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    let Ok(initial) = STANDARD.decode(&opened.data) else {
        return;
    };
    drop(opened.data);
    let id = opened.id;
    let mut attachment_writable = opened.writable;
    let mut writable = attachment_writable && opened.allowed;
    let mut attach_result = json!({
        "attachment_id":id,
        "terminal_mode":if query.mode.trim().eq_ignore_ascii_case("viewer") { "viewer" } else { "control" },
        "terminal_writable":writable,
        "terminal_input_blocked":attachment_writable && !opened.allowed,
        "writer_replaced":opened.replaced,
        "terminal_response_owner":"server_v1",
        "replay_cursor":opened.start,
        "replay_end_cursor":opened.end,
    });
    let mut initial_value = json!({
        "kind":if opened.snapshot { "snapshot" } else { "replay" },
        "bytes":initial.len(),
        "cursor":opened.end,
    });
    if let Some((cols, rows)) = opened.size {
        initial_value["cols"] = json!(cols);
        initial_value["rows"] = json!(rows);
    }
    attach_result["initial_output"] = initial_value;
    let mut output_flow = OutputFlow::new(query.output_flow.as_deref());
    if let Some(protocol) = output_flow.protocol() {
        attach_result["output_flow_control"] = json!({
            "protocol":protocol,
            "window_bytes":output_flow.window_bytes(),
        });
    }
    if socket
        .send(Message::Binary(
            frame(b'3', attach_result.to_string().as_bytes()).into(),
        ))
        .await
        .is_err()
    {
        return;
    }
    // A snapshot is one frame. A raw replay can exceed the entire
    // acknowledgement window, so send it a page at a time before live bytes.
    if opened.snapshot
        && !send_output_frame(&mut socket, b'7', &initial, opened.end, &mut output_flow).await
    {
        return;
    }
    let mut replay = if opened.snapshot {
        &[][..]
    } else {
        initial.as_slice()
    };
    let mut replay_cursor = opened.start;
    let mut shutdown = state.shutdown.subscribe();
    let mut authorization_poll = tokio::time::interval(Duration::from_secs(1));
    authorization_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    'pump: loop {
        let can_read = output_flow.can_send(PAGE_BYTES);
        if !replay.is_empty() && can_read {
            let (page, rest) = replay.split_at(replay.len().min(PAGE_BYTES));
            replay_cursor = replay_cursor.saturating_add(page.len() as u64);
            if !principal.current_admin(&state.home).unwrap_or(false)
                || !send_output_frame(&mut socket, b'1', page, replay_cursor, &mut output_flow)
                    .await
            {
                return;
            }
            replay = rest;
            continue;
        }
        // The PTY advances its cursor in the holder. Keep the same read alive
        // across keystrokes, acknowledgements and authorization checks.
        let next = session.terminal_action::<Update>(Command::Poll {
            id,
            writable: attachment_writable,
        });
        tokio::pin!(next);
        let update = loop {
            tokio::select! {
                biased;
                _ = shutdown.recv() => {
                    let _ = socket.send(Message::Close(None)).await;
                    return;
                }
                _ = authorization_poll.tick() => {
                    if !principal.current_admin(&state.home).unwrap_or(false) {
                        let _ = socket.send(Message::Close(None)).await;
                        return;
                    }
                }
                message = socket.recv() => {
                    if !principal.current_admin(&state.home).unwrap_or(false) {
                        let _ = socket.send(Message::Close(None)).await;
                        return;
                    }
                    let Some(Ok(message)) = message else { return; };
                    if let Some(cursor) = output_ack_cursor(&message) {
                        if output_flow.acknowledge(cursor) && !can_read && output_flow.can_send(PAGE_BYTES) {
                            continue 'pump;
                        }
                        continue;
                    }
                    if !handle_input(&mut socket, session, id, attachment_writable, &mut writable, message).await {
                        return;
                    }
                }
                update = &mut next, if can_read => break update,
            }
        };
        let update = match update {
            Ok(update) => update,
            Err(error) => {
                tracing::warn!(%error, "Voice Analyst terminal output failed");
                send_terminal_error(
                    &mut socket,
                    "codex_voice_terminal_unavailable",
                    "Chet's activity terminal output was interrupted.",
                )
                .await;
                return;
            }
        };
        if update.closed {
            return;
        }
        attachment_writable = update.writable;
        let next_writable = attachment_writable && update.allowed;
        if next_writable != writable {
            writable = next_writable;
            let payload = json!({"terminal_writable":writable});
            if socket
                .send(Message::Binary(
                    frame(b'6', payload.to_string().as_bytes()).into(),
                ))
                .await
                .is_err()
            {
                return;
            }
        }
        if !update.data.is_empty() {
            if !principal.current_admin(&state.home).unwrap_or(false) {
                let _ = socket.send(Message::Close(None)).await;
                return;
            }
            let Ok(output) = STANDARD.decode(update.data) else {
                return;
            };
            if !send_output_frame(&mut socket, b'1', &output, update.end, &mut output_flow).await {
                return;
            }
        }
    }
}

async fn handle_input(
    socket: &mut WebSocket,
    session: &crate::codex_voice::AnalystRuntime,
    attachment_id: u64,
    attachment_writable: bool,
    writable: &mut bool,
    message: Message,
) -> bool {
    let Message::Binary(data) = message else {
        return !matches!(message, Message::Close(_));
    };
    let Some((&opcode, payload)) = data.split_first() else {
        return true;
    };
    match opcode {
        b'0' if attachment_writable && !payload.is_empty() => {
            if payload != b"\x03" && session.restart_required() {
                return send_input_error(
                    socket,
                    "chet_restart_required",
                    "Restart Chet to apply its updated Runtime Profile.",
                )
                .await;
            }
            match session
                .terminal_action::<InputOutcome>(Command::Input {
                    id: attachment_id,
                    data: STANDARD.encode(payload),
                })
                .await
            {
                Ok(InputOutcome::Written) => true,
                Ok(InputOutcome::Blocked) => {
                    *writable = false;
                    let payload = json!({"terminal_writable":false});
                    socket
                        .send(Message::Binary(
                            frame(b'6', payload.to_string().as_bytes()).into(),
                        ))
                        .await
                        .is_ok()
                }
                Ok(InputOutcome::Replaced) => {
                    send_input_error(
                        socket,
                        "viewer_only",
                        "Terminal control moved to another connection.",
                    )
                    .await
                }
                Err(error) => {
                    tracing::warn!(%error, "Voice Analyst terminal input failed");
                    let _ =
                        send_input_error(socket, "write_failed", "Failed to write terminal input.")
                            .await;
                    false
                }
            }
        }
        b'0' if attachment_writable => true,
        b'0' => {
            send_input_error(
                socket,
                "viewer_only",
                "This terminal connection is read-only; reconnect as control to write.",
            )
            .await
        }
        b'2' if attachment_writable => {
            let value: Value = serde_json::from_slice(payload).unwrap_or_else(|_| json!({}));
            let Some((cols, rows)) = parsed_terminal_size(&value) else {
                return true;
            };
            session
                .terminal_action::<bool>(Command::Resize {
                    id: attachment_id,
                    cols,
                    rows,
                })
                .await
                .unwrap_or(false)
        }
        _ => true,
    }
}

/// Claude's own prompt for a refused Chet start: a local PTY with no model turn to
/// protect, so it keeps the in-process attachment instead of the daemon's Chet terminal.
pub(super) async fn serve_confirmation(
    mut socket: WebSocket,
    state: AppState,
    session: crate::codex_voice::ChetConfirmationTerminal,
    query: TerminalQuery,
    principal: crate::auth::Principal,
) {
    if !principal.current_admin(&state.home).unwrap_or(false) {
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    let mode = if query.mode.trim().eq_ignore_ascii_case("viewer") {
        cccc_runtime::TerminalAttachMode::Viewer
    } else {
        cccc_runtime::TerminalAttachMode::Control
    };
    let takeover = mode == cccc_runtime::TerminalAttachMode::Control && query.takeover;
    let initial_size = if takeover {
        requested_terminal_size(&query)
    } else {
        None
    };
    let prefer_snapshot = query.bootstrap.as_deref() == Some("snapshot_v1");
    let mut attachment =
        match session.attach(mode, takeover, query.since, prefer_snapshot, initial_size) {
            Ok(attachment) => attachment,
            Err(error) => {
                tracing::warn!(%error, "Voice Analyst terminal attach failed");
                send_terminal_error(
                    &mut socket,
                    "codex_voice_terminal_unavailable",
                    "Chet's activity terminal is unavailable.",
                )
                .await;
                return;
            }
        };
    if !principal.current_admin(&state.home).unwrap_or(false) {
        let _ = socket.send(Message::Close(None)).await;
        return;
    }
    let attachment_id = attachment.attachment_id();
    let mut attachment_writable = attachment.terminal_writable();
    let analyst_input_allowed = true;
    let mut writable = attachment_writable && analyst_input_allowed;
    let mut attach_result = json!({
        "attachment_id":attachment_id,
        "terminal_mode":attachment.mode().as_str(),
        "terminal_writable":writable,
        "terminal_input_blocked":attachment_writable && !analyst_input_allowed,
        "writer_replaced":attachment.writer_replaced(),
        "terminal_response_owner":"server_v1",
        "replay_cursor":attachment.replay_cursor(),
        "replay_end_cursor":attachment.replay_end_cursor(),
    });
    let initial = attachment.take_initial_output();
    let mut initial_value = json!({
        "kind":initial.kind.as_str(),
        "bytes":initial.data.len(),
        "cursor":initial.end_cursor,
    });
    if let (Some(cols), Some(rows)) = (initial.cols, initial.rows) {
        initial_value["cols"] = json!(cols);
        initial_value["rows"] = json!(rows);
    }
    attach_result["initial_output"] = initial_value;
    let mut output_flow = OutputFlow::new(query.output_flow.as_deref());
    if let Some(protocol) = output_flow.protocol() {
        attach_result["output_flow_control"] = json!({
            "protocol":protocol,
            "window_bytes":output_flow.window_bytes(),
        });
    }
    if socket
        .send(Message::Binary(
            frame(b'3', attach_result.to_string().as_bytes()).into(),
        ))
        .await
        .is_err()
    {
        return;
    }
    let initial_opcode = if initial.kind == cccc_runtime::TerminalInitialOutputKind::Snapshot {
        b'7'
    } else {
        b'1'
    };
    if !send_output_frame(
        &mut socket,
        initial_opcode,
        &initial.data,
        initial.end_cursor,
        &mut output_flow,
    )
    .await
    {
        return;
    }

    let input = attachment.input();
    let mut shutdown = state.shutdown.subscribe();
    let mut writable_poll = tokio::time::interval(Duration::from_millis(100));
    let mut authorization_poll = tokio::time::interval(Duration::from_secs(1));
    authorization_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    writable_poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            biased;
            _ = shutdown.recv() => {
                let _ = socket.send(Message::Close(None)).await;
                break;
            }
            _ = authorization_poll.tick() => {
                if !principal.current_admin(&state.home).unwrap_or(false) {
                    let _ = socket.send(Message::Close(None)).await;
                    break;
                }
            }
            _ = writable_poll.tick(), if mode == cccc_runtime::TerminalAttachMode::Control => {
                let Ok(next_attachment_writable) = session.writable(attachment_id) else { continue; };
                let next_analyst_input_allowed = true;
                let next_writable = next_attachment_writable && next_analyst_input_allowed;
                attachment_writable = next_attachment_writable;
                if next_writable != writable {
                    writable = next_writable;
                    let payload = json!({"terminal_writable":writable});
                    if socket.send(Message::Binary(frame(b'6', payload.to_string().as_bytes()).into())).await.is_err() {
                        break;
                    }
                }
            }
            message = socket.recv() => {
                if !principal.current_admin(&state.home).unwrap_or(false) {
                    let _ = socket.send(Message::Close(None)).await;
                    break;
                }
                let Some(Ok(message)) = message else { break; };
                if let Some(cursor) = output_ack_cursor(&message) {
                    output_flow.acknowledge(cursor);
                    continue;
                }
                if !handle_confirmation_input(
                    &mut socket,
                    &session,
                    &input,
                    attachment_id,
                    attachment_writable,
                    message,
                ).await {
                    break;
                }
            }
            output = attachment.next_output(TERMINAL_OUTPUT_PAGE_BYTES),
                if output_flow.can_send(TERMINAL_OUTPUT_PAGE_BYTES) => {
                match output {
                    Ok(Some(output)) => {
                        if !principal.current_admin(&state.home).unwrap_or(false) {
                            let _ = socket.send(Message::Close(None)).await;
                            break;
                        }
                        if !send_output_frame(
                            &mut socket, b'1', &output.data, output.end_cursor, &mut output_flow,
                        ).await {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        tracing::warn!(%error, "Voice Analyst terminal output failed");
                        send_terminal_error(
                            &mut socket,
                            "codex_voice_terminal_unavailable",
                            "Chet's activity terminal output was interrupted.",
                        ).await;
                        break;
                    }
                }
            }
        }
    }
}

async fn handle_confirmation_input(
    socket: &mut WebSocket,
    session: &crate::codex_voice::ChetConfirmationTerminal,
    input: &cccc_runtime::TerminalInput,
    attachment_id: u64,
    attachment_writable: bool,
    message: Message,
) -> bool {
    let Message::Binary(data) = message else {
        return !matches!(message, Message::Close(_));
    };
    let Some((&opcode, payload)) = data.split_first() else {
        return true;
    };
    match opcode {
        b'0' if attachment_writable && !payload.is_empty() => {
            let input = input.clone();
            let payload = payload.to_vec();
            match tokio::task::spawn_blocking(move || input.write_guarded(&payload, || true)).await
            {
                Ok(Ok(true)) => true,
                Ok(Ok(false)) => {
                    send_input_error(
                        socket,
                        "viewer_only",
                        "Terminal control moved to another connection.",
                    )
                    .await
                }
                Ok(Err(error)) => {
                    tracing::warn!(%error, "Voice Analyst terminal input failed");
                    send_input_error(socket, "write_failed", "Failed to write terminal input.")
                        .await
                }
                Err(error) => {
                    tracing::warn!(%error, "Voice Analyst terminal input task failed");
                    false
                }
            }
        }
        b'0' if attachment_writable => true,
        b'0' => {
            send_input_error(
                socket,
                "viewer_only",
                "This terminal connection is read-only; reconnect as control to write.",
            )
            .await
        }
        b'2' if attachment_writable => {
            let value: Value = serde_json::from_slice(payload).unwrap_or_else(|_| json!({}));
            let Some((cols, rows)) = parsed_terminal_size(&value) else {
                return true;
            };
            session.resize(attachment_id, cols, rows).unwrap_or(false)
        }
        _ => true,
    }
}

async fn send_input_error(socket: &mut WebSocket, code: &str, message: &str) -> bool {
    let payload = json!({
        "type":"terminal.input_ack",
        "ok":false,
        "error":{"code":code,"message":message},
    });
    socket
        .send(Message::Binary(
            frame(b'4', payload.to_string().as_bytes()).into(),
        ))
        .await
        .is_ok()
}

async fn send_terminal_error(socket: &mut WebSocket, code: &str, message: &str) {
    let _ = socket
        .send(Message::Text(
            json!({"ok":false,"error":{"code":code,"message":message}})
                .to_string()
                .into(),
        ))
        .await;
    let _ = socket.send(Message::Close(None)).await;
}

fn requested_terminal_size(query: &TerminalQuery) -> Option<(u16, u16)> {
    valid_terminal_size(query.cols?, query.rows?)
}

pub(super) fn parsed_terminal_size(value: &Value) -> Option<(u16, u16)> {
    let cols = value
        .get("cols")?
        .as_u64()
        .and_then(|value| u16::try_from(value).ok())?;
    let rows = value
        .get("rows")?
        .as_u64()
        .and_then(|value| u16::try_from(value).ok())?;
    valid_terminal_size(cols, rows)
}

pub(super) fn valid_terminal_size(cols: u16, rows: u16) -> Option<(u16, u16)> {
    ((10..=4096).contains(&cols) && (2..=4096).contains(&rows)).then_some((cols, rows))
}
