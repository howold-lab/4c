//! The browser's media socket for a bridged call: binary frames are audio, text frames are
//! `oai-events`, and text whose type starts with `cccc.` is about the bridge itself.
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code};
use axum::extract::{Path, State};
use axum::response::Response;
use serde_json::json;
use std::time::Duration;

use crate::AppState;
use crate::api::ApiError;
use crate::codex_voice::bridge::{BridgeError, FRAME_BYTES, Media, Phase};

const MAX_COMMAND_BYTES: usize = 128 * 1024;
/// A browser that takes nothing for this long is gone, whatever its connection says.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
const ACCESS_INTERVAL: Duration = Duration::from_millis(500);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

enum End {
    /// The call was stopped, or the browser left.
    Stopped,
    Failed(BridgeError),
    Invalid,
}

pub(super) async fn upgrade(
    State(state): State<AppState>,
    axum::Extension(principal): axum::Extension<crate::auth::Principal>,
    Path(generation): Path<String>,
    ws: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    super::handlers::require_interactive_web(&state)?;
    let unavailable = || {
        ApiError::conflict(
            "codex_voice_not_attachable",
            "This Codex Voice call can no longer accept a browser connection.",
            json!({"generation":generation}),
        )
    };
    let session = state
        .codex_voice
        .bridged_call(&generation)
        .await
        .ok_or_else(unavailable)?;
    if !principal.current_admin(&state.home).unwrap_or(false)
        || session
            .realtime()
            .is_some_and(|realtime| realtime.principal != principal.voice_relay_principal())
    {
        return Err(ApiError::forbidden(
            "This Voice call requires its initiating administrator",
        ));
    }
    let media = session
        .bridge()
        .and_then(|bridge| bridge.attach())
        .ok_or_else(unavailable)?;
    drop(session);
    Ok(ws
        .max_message_size(MAX_COMMAND_BYTES)
        .on_upgrade(move |socket| serve(socket, state, principal, generation, media)))
}

async fn serve(
    mut socket: WebSocket,
    state: AppState,
    principal: crate::auth::Principal,
    generation: String,
    mut media: Media,
) {
    let mut shutdown = state.shutdown.subscribe();
    let end = tokio::select! {
        end = relay(&mut socket, &mut media) => end,
        _ = shutdown.recv() => End::Stopped,
        () = access_lost(&state, &principal) => End::Stopped,
    };
    // Withdrawn access must not wait for a browser that has stopped reading. After a failure the
    // browser hears the reason first, before `/events` reports a plain end.
    let stopped = matches!(end, End::Stopped);
    if stopped {
        stop(&state, &generation).await;
    }
    let (code, reason) = match end {
        End::Stopped => (close_code::NORMAL, "voice_call_ended"),
        End::Failed(error) => {
            let _ = send(
                &mut socket,
                control(json!({"type":"cccc.bridge_error","code":error.code()})),
            )
            .await;
            (close_code::ERROR, error.code())
        }
        End::Invalid => (close_code::POLICY, "invalid_media_frame"),
    };
    let _ = tokio::time::timeout(
        CLOSE_TIMEOUT,
        socket.send(Message::Close(Some(CloseFrame {
            code,
            reason: reason.into(),
        }))),
    )
    .await;
    // A bridged call has no other media path, so it ends with this socket.
    if !stopped {
        stop(&state, &generation).await;
    }
    // Let the close handshake finish, so the browser does not see a broken connection.
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, async {
        while let Some(Ok(_)) = socket.recv().await {}
    })
    .await;
}

async fn stop(state: &AppState, generation: &str) {
    if let Err(error) = state.codex_voice.stop(generation).await {
        tracing::warn!(%error, %generation, "Codex Voice stop after media ended failed");
    }
}

async fn access_lost(state: &AppState, principal: &crate::auth::Principal) {
    let mut check = tokio::time::interval(ACCESS_INTERVAL);
    check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        check.tick().await;
        if !principal.current_admin(&state.home).unwrap_or(false) {
            return;
        }
    }
}

async fn send(socket: &mut WebSocket, message: Message) -> bool {
    matches!(
        tokio::time::timeout(WRITE_TIMEOUT, socket.send(message)).await,
        Ok(Ok(()))
    )
}

fn control(value: serde_json::Value) -> Message {
    Message::Text(value.to_string().into())
}

async fn relay(socket: &mut WebSocket, media: &mut Media) -> End {
    loop {
        // Read the current state first: it may have changed before the browser connected.
        match *media.phase.borrow_and_update() {
            Phase::Ready => break,
            Phase::Failed(error) => return End::Failed(error),
            Phase::Connecting => {}
        }
        tokio::select! {
            changed = media.phase.changed() => if changed.is_err() {
                return End::Stopped;
            },
            message = socket.recv() => if matches!(message, None | Some(Err(_) | Ok(Message::Close(_)))) {
                return End::Stopped;
            },
        }
    }
    if !send(socket, control(json!({"type":"cccc.bridge_ready"}))).await {
        return End::Stopped;
    }
    loop {
        tokio::select! {
            event = media.events.recv() => match event {
                Some(event) => if !send(socket, Message::Text(event.into())).await {
                    return End::Stopped;
                },
                None => {
                    // The task records its failure after the last event, or was stopped.
                    let _ = media.phase.wait_for(|phase| matches!(phase, Phase::Failed(_))).await;
                    return match *media.phase.borrow() {
                        Phase::Failed(error) => End::Failed(error),
                        _ => End::Stopped,
                    };
                }
            },
            Some(audio) = media.audio.recv() => {
                if !send(socket, Message::Binary(audio.into())).await {
                    return End::Stopped;
                }
            }
            message = socket.recv() => match message {
                Some(Ok(Message::Binary(frame))) if frame.len() == FRAME_BYTES => {
                    // Live sound: a full queue drops this frame instead of delaying later ones.
                    let _ = media.microphone.try_send(frame.to_vec());
                }
                Some(Ok(Message::Text(command))) => {
                    // A closed queue is reported by `events` above. A provider that takes no
                    // commands for this long has stopped working.
                    if matches!(
                        media.commands.send_timeout(command.to_string(), WRITE_TIMEOUT).await,
                        Err(tokio::sync::mpsc::error::SendTimeoutError::Timeout(_))
                    ) {
                        return End::Failed(BridgeError::Closed);
                    }
                }
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Binary(_))) => return End::Invalid,
                None | Some(Err(_) | Ok(Message::Close(_))) => return End::Stopped,
            },
        }
    }
}
