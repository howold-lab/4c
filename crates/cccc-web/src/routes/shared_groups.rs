//! Shared Group administration (CCCC_SHARED_GROUP_V1 §17). Administrator only:
//! `/api/v1/shared-groups` is gated by `auth::requires_admin`, and exhibits and
//! other read-only modes are refused here as well.
use crate::{
    AppState,
    api::{ApiError, ApiResult, call, object},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Query, State},
    routing::get,
};
use serde_json::json;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/shared-groups", get(status).post(action))
        .layer(DefaultBodyLimit::max(8192))
}

#[derive(serde::Deserialize)]
struct StatusQuery {
    #[serde(default)]
    group_id: Option<String>,
}

fn administrator(state: &AppState) -> Result<(), ApiError> {
    if state.web_mode.is_read_only() {
        return Err(ApiError::forbidden(
            "Shared Groups require administrator access",
        ));
    }
    Ok(())
}

async fn status(State(state): State<AppState>, Query(query): Query<StatusQuery>) -> ApiResult {
    administrator(&state)?;
    call(
        &state,
        "shared_group_status",
        object(json!({"group_id": query.group_id, "by": "user"})),
    )
    .await
}

async fn action(
    State(state): State<AppState>,
    Json(body): Json<serde_json::Value>,
) -> Result<impl axum::response::IntoResponse, ApiError> {
    administrator(&state)?;
    let headers = [(axum::http::header::CACHE_CONTROL, "no-store")];
    let action = body["action"].as_str().unwrap_or("");
    if matches!(
        action,
        "workspace_status" | "workspace_fetch" | "workspace_review" | "workspace_publish"
    ) || (action == "join"
        && (crate::workspace_hook::available()
            || body["key"]
                .as_str()
                .is_some_and(|s| s.contains("#workspace="))))
    {
        let value = crate::workspace_hook::request(&state.home, body).await?;
        return Ok((headers, crate::api::success(value)));
    }
    let folder = match action {
        "folder_status" => Some("status"),
        "folder_upgrade" => Some("upgrade"),
        "folder_confirm_deletions" => Some("confirm_deletions"),
        "folder_restore_deletions" => Some("restore_deletions"),
        "folder_compare" => Some("compare"),
        "folder_resolve" => Some("resolve"),
        "folder_history" => Some("history"),
        "folder_change" => Some("change"),
        "folder_restore" => Some("restore"),
        _ => None,
    };
    if let Some(folder) = folder {
        let mut args = object(body);
        args.insert("action".into(), json!(folder));
        args.insert("by".into(), json!("user"));
        return Ok((headers, call(&state, "shared_group_folder", args).await?));
    }
    let op = match action {
        "share" => "shared_group_share",
        "invite" => "shared_group_key_create",
        "keys" => "shared_group_key_list",
        "copy_key" => "shared_group_key_copy",
        "reset_key" => "shared_group_key_reset",
        "revoke" => "shared_group_key_revoke",
        "join" => "shared_group_join",
        "cancel_join" => "shared_group_join_cancel",
        "leave" => "shared_group_leave",
        "remove_member" => "shared_group_remove_member",
        "stop_sharing" => "shared_group_stop_sharing",
        "dissolve" => "shared_group_dissolve",
        _ => return Err(ApiError::forbidden("Unknown shared Group action")),
    };
    let mut args = object(body);
    args.remove("action");
    args.insert("by".into(), json!("user"));
    let result = call(&state, op, args).await?;
    Ok((headers, result))
}
