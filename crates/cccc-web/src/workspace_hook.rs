//! The integrated CLI owns the workspace workers. A standalone Web server
//! without this host keeps the existing group APIs available.
use cccc_core::HomeLayout;
use serde_json::Value;
use std::{future::Future, pin::Pin, sync::OnceLock};

pub type WorkspaceReply = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;
type Handler = fn(HomeLayout, Value) -> WorkspaceReply;
static HANDLER: OnceLock<Handler> = OnceLock::new();

pub fn register_workspace_host(handler: Handler) {
    let _ = HANDLER.set(handler);
}

pub(crate) fn available() -> bool {
    HANDLER.get().is_some()
}

pub(crate) async fn request(home: &HomeLayout, body: Value) -> Result<Value, crate::api::ApiError> {
    let Some(handler) = HANDLER.get() else {
        if body["action"] == "workspace_status" {
            return Ok(serde_json::json!({"available":false,"active":false}));
        }
        return Err(crate::api::ApiError::unavailable(
            "workspace_unavailable",
            "Workspace host unavailable",
        ));
    };
    handler(home.clone(), body)
        .await
        .map_err(|e| crate::api::ApiError::bad_code("workspace_error", e, serde_json::json!({})))
}
