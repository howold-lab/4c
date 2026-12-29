use axum::extract::{ConnectInfo, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use cccc_contracts::companion::DeviceScope;
use cccc_core::access_tokens::{AccessToken, AccessTokenStore};
use cccc_core::companion_devices::{AuthenticatedDevice, CompanionDeviceStore};
use percent_encoding::percent_decode_str;
use serde_json::json;
use std::net::SocketAddr;

use crate::AppState;
use crate::auth_rate_limit::{extract_client_ip, rate_limited_response};
use crate::routes::access_token_support::{cookie, cookie_name};

#[derive(Debug, Clone)]
pub struct Principal {
    pub user_id: String,
    pub allowed_groups: Vec<String>,
    pub is_admin: bool,
    pub raw_token: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenSource {
    None,
    Bearer,
    Cookie,
    Local,
}

impl Principal {
    fn from_token(token: AccessToken) -> Self {
        Self {
            user_id: token.user_id,
            allowed_groups: token.allowed_groups,
            is_admin: token.is_admin,
            raw_token: token.token,
        }
    }

    pub fn allows(&self, group_id: &str) -> bool {
        self.is_admin
            || self
                .allowed_groups
                .iter()
                .any(|item| item == group_id || item == "*")
    }

    /// Long-lived administrator work must not outlive a revoked remote token.
    pub(crate) fn current_admin(&self, home: &cccc_core::HomeLayout) -> std::io::Result<bool> {
        if !self.is_admin {
            return Ok(false);
        }
        Ok(self
            .current(home)?
            .is_some_and(|principal| principal.is_admin))
    }

    pub(crate) fn current(&self, home: &cccc_core::HomeLayout) -> std::io::Result<Option<Self>> {
        if let Some(device_id) = self.user_id.strip_prefix("device:") {
            let active = CompanionDeviceStore::new(home.clone())?
                .list()?
                .into_iter()
                .any(|device| device.device_id == device_id && device.revoked_at.is_none());
            return Ok(active.then(|| self.clone()));
        }
        if self.raw_token.is_empty() {
            return Ok((self.user_id == "local").then(|| self.clone()));
        }
        Ok(AccessTokenStore::new(home.clone())?
            .lookup(&self.raw_token)?
            .filter(|token| token.user_id == self.user_id)
            .map(Self::from_token))
    }

    pub(crate) fn voice_relay_principal(
        &self,
    ) -> cccc_contracts::codex_voice::relay::VoiceRelayPrincipal {
        use cccc_contracts::codex_voice::relay::VoiceRelayPrincipal;
        if self.raw_token.is_empty() {
            VoiceRelayPrincipal::Local
        } else {
            VoiceRelayPrincipal::Administrator {
                user_id: self.user_id.clone(),
                token_id: cccc_core::access_tokens::token_id(&self.raw_token),
            }
        }
    }
}

pub async fn authorize(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    // Explicit bearer clients may connect through host-rewriting proxies.
    // Browser cookies still require source validation, including WebSocket GETs.
    let store = match AccessTokenStore::new(state.home.clone()) {
        Ok(store) => store,
        Err(error) => return auth_store_failure(error),
    };
    let tokens = match store.list() {
        Ok(tokens) => tokens,
        Err(error) => return auth_store_failure(error),
    };
    let has_admin = tokens.iter().any(|token| token.is_admin);
    if is_first_admin_bootstrap(request.method(), request.uri().path())
        && !has_admin
        && !crate::local_browser_auth::allowed(&request)
    {
        return next.run(request).await;
    }
    let peer_addr = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    let client_ip = extract_client_ip(request.headers(), peer_addr);
    let secure_cookie = crate::request_origin::is_https(&state, request.headers());
    let session_cookie_name = cookie_name(&state, request.headers());
    let (raw, mut token_source) = request_token(&request, &session_cookie_name);
    // 显式携带 Bearer 或伴侣设备签名头的请求，认证失败时严禁静默回退为回环 local 管理员。
    let explicit_credentials = has_explicit_non_cookie_credentials(&request, token_source);
    let presented_credentials = !raw.is_empty() || explicit_credentials;
    if presented_credentials
        && let Err(retry_after) = state.auth_rate_limit.check(client_ip.as_deref())
    {
        return rate_limited_response(retry_after);
    }
    let mut principal = match store.lookup(&raw) {
        Ok(Some(token)) => Some(Principal::from_token(token)),
        Ok(None) => None,
        Err(error) => return auth_store_failure(error),
    };
    let mut companion_device: Option<AuthenticatedDevice> = None;
    if principal.is_none() {
        match authenticate_companion_device(&state.home, &request, &raw, token_source) {
            Ok(Some(device)) => {
                let allowed_groups = if device.allowed_groups.is_empty() {
                    vec!["*".into()]
                } else {
                    device.allowed_groups.clone()
                };
                principal = Some(Principal {
                    user_id: format!("device:{}", device.device_id),
                    allowed_groups,
                    is_admin: false,
                    raw_token: String::new(),
                });
                companion_device = Some(device);
                token_source = TokenSource::Bearer;
            }
            Ok(None) => {}
            Err(error) => return auth_store_failure(error),
        }
    }
    if presented_credentials {
        if principal.is_some() {
            state.auth_rate_limit.clear(client_ip.as_deref());
        } else if let Some(retry_after) = state.auth_rate_limit.record_failure(client_ip.as_deref())
        {
            return rate_limited_response(retry_after);
        }
    }
    if principal.is_none()
        && !explicit_credentials
        && accepts_local_principal(request.method(), request.uri().path())
        && crate::local_browser_auth::allowed(&request)
    {
        token_source = TokenSource::Local;
        principal = Some(Principal {
            user_id: "local".into(),
            allowed_groups: Vec::new(),
            is_admin: true,
            raw_token: String::new(),
        });
    }
    if tokens.is_empty() && principal.is_none() {
        if is_public(request.method(), request.uri().path()) {
            return next.run(request).await;
        }
        if explicit_credentials {
            return failure_text(
                StatusCode::UNAUTHORIZED,
                "auth_required",
                "valid access token required",
            );
        }
        return failure_text(
            StatusCode::UNAUTHORIZED,
            "bootstrap_required",
            if crate::local_browser_auth::loopback_script_write(&request) {
                "local API writes from scripts require an administrator access token; \
                 agents should use their CCCC MCP or CLI tools"
            } else {
                "remote Web access requires an administrator access token"
            },
        );
    }
    if principal.is_some()
        && !is_public(request.method(), request.uri().path())
        && matches!(token_source, TokenSource::Cookie | TokenSource::Local)
        && (is_unsafe_method(request.method()) || is_websocket_upgrade(&request))
        && !crate::request_origin::cookie_csrf_allowed(&state, request.headers())
    {
        return failure_text(
            StatusCode::FORBIDDEN,
            "csrf_origin_invalid",
            "Cookie-authenticated writes and WebSockets require an allowed Origin or Referer",
        );
    }
    let bootstrap_cookie = principal.as_ref().and_then(|principal| {
        (request.uri().path() == "/api/v1/web_access/session" && !principal.raw_token.is_empty())
            .then(|| cookie(&principal.raw_token, secure_cookie, &session_cookie_name))
    });
    if is_public(request.method(), request.uri().path()) {
        if let Some(principal) = principal {
            request.extensions_mut().insert(principal);
        }
        return with_bootstrap_cookie(next.run(request).await, bootstrap_cookie.as_deref());
    }
    let Some(principal) = principal else {
        return failure_text(
            StatusCode::UNAUTHORIZED,
            "auth_required",
            "valid access token required",
        );
    };
    if requires_admin(request.method(), request.uri().path()) && !principal.is_admin {
        return failure_text(
            StatusCode::FORBIDDEN,
            "admin_required",
            "administrator access required",
        );
    }
    if let Some(device) = &companion_device
        && !companion_scope_allows(device, &request)
    {
        return failure_text(
            StatusCode::FORBIDDEN,
            "scope_denied",
            "companion device lacks required scope for this operation",
        );
    }
    if let Some(group_id) = group_from_path(request.uri().path())
        && !principal.allows(&group_id)
    {
        return failure_text(
            StatusCode::FORBIDDEN,
            "permission_denied",
            "group access denied",
        );
    }
    let query_group = group_from_query(&request);
    if !principal.is_admin
        && (query_group
            .as_ref()
            .is_some_and(|group_id| !principal.allows(group_id))
            || (request.uri().path() == "/api/v1/debug/snapshot" && query_group.is_none()))
    {
        return failure_text(
            StatusCode::FORBIDDEN,
            "permission_denied",
            "group access denied",
        );
    }
    request.extensions_mut().insert(principal);
    if let Some(device) = companion_device {
        request.extensions_mut().insert(device);
    }
    with_bootstrap_cookie(next.run(request).await, bootstrap_cookie.as_deref())
}

fn is_websocket_upgrade(request: &Request) -> bool {
    request
        .headers()
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

fn with_bootstrap_cookie(mut response: Response, cookie: Option<&str>) -> Response {
    if let Some(cookie) = cookie
        && let Ok(value) = HeaderValue::from_str(cookie)
    {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
    response
}

fn request_token(request: &Request, cookie_name: &str) -> (String, TokenSource) {
    let bearer = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, token)| token.trim())
        .unwrap_or("");
    if !bearer.is_empty() {
        return (bearer.into(), TokenSource::Bearer);
    }
    let cookie_prefix = format!("{cookie_name}=");
    let cookie = request
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find_map(|cookies| {
            cookies
                .split(';')
                .find_map(|cookie| cookie.trim().strip_prefix(&cookie_prefix).map(decode_token))
        });
    cookie.map_or_else(
        || (String::new(), TokenSource::None),
        |token| (token, TokenSource::Cookie),
    )
}

fn has_explicit_non_cookie_credentials(request: &Request, token_source: TokenSource) -> bool {
    if token_source == TokenSource::Bearer {
        return true;
    }
    let headers = request.headers();
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            let trimmed = value.trim();
            trimmed.eq_ignore_ascii_case("bearer")
                || trimmed
                    .split_once(char::is_whitespace)
                    .is_some_and(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        })
    {
        return true;
    }
    headers.contains_key("x-cccc-device-id")
        || headers.contains_key("x-cccc-device-timestamp")
        || headers.contains_key("x-cccc-device-signature")
}

fn is_unsafe_method(method: &Method) -> bool {
    !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

fn is_first_admin_bootstrap(method: &Method, path: &str) -> bool {
    *method == Method::POST && path == "/api/v1/access-tokens"
}

fn decode_token(value: &str) -> String {
    percent_decode_str(value).decode_utf8_lossy().into_owned()
}

fn is_public(method: &Method, path: &str) -> bool {
    (*method == Method::GET && path == "/api/v1/connect/identity")
        || (*method == Method::POST && path == "/api/v1/connect/frame")
        || (*method == Method::POST && path == "/api/v1/connect/peer")
        || (*method == Method::POST && path == "/api/v1/connect/group-check")
        || (*method == Method::GET && path == "/api/v1/host/identity")
        || (*method == Method::POST && path == "/api/v1/devices/pairing/exchange")
        || matches!(
            path,
            "/api/v1/ping"
                | "/api/v1/health"
                | "/api/v1/ready"
                | "/api/v1/web_access/session"
                | "/api/v1/web_access/exchange"
        )
        || (*method == Method::GET && path == "/api/v1/branding")
        || (matches!(*method, Method::GET | Method::HEAD)
            && path.starts_with("/api/v1/branding/assets/"))
        || !path.starts_with("/api/")
}

fn accepts_local_principal(method: &Method, path: &str) -> bool {
    !is_public(method, path)
        || (matches!(*method, Method::GET | Method::HEAD)
            && matches!(path, "/api/v1/ping" | "/api/v1/web_access/session"))
}

fn requires_admin(method: &Method, path: &str) -> bool {
    path.starts_with("/api/v1/session_nodes")
        || path.starts_with("/api/v1/local_sessions")
        || path.starts_with("/api/v1/chet/")
        || is_chets_path(path)
        || path.starts_with("/api/v1/process-recovery/")
        || path.starts_with("/api/v1/voice/asr/providers")
        || path.starts_with("/api/v1/voice/asr/models")
        || (path.contains("/assistants/voice_secretary/models/") && *method != Method::GET)
        || path.starts_with("/api/v1/voice-secretary/")
        || (path.contains("/assistants/voice_secretary/tasks/") && path.ends_with("/term"))
        || is_group_terminal_path(path)
        || path.starts_with("/api/v1/access-tokens")
        || (path == "/api/v1/devices"
            || (path.starts_with("/api/v1/devices/") && path != "/api/v1/devices/pairing/exchange"))
        || path.starts_with("/api/v1/actor_profiles")
        || path.starts_with("/api/v1/nomcp/")
        || path.starts_with("/api/v1/web-model/")
        || is_codex_voice_path(path)
        || path == "/api/v1/mcp"
        || path == "/api/v1/host-status"
        || path == "/api/v1/usage-limits"
        || path.starts_with("/api/v1/observability")
        || path.starts_with("/api/v1/branding")
        || (path == "/api/v1/sidebar/sections" && *method != Method::GET)
        || (path.starts_with("/api/v1/web_mods") && *method != Method::GET)
        || path.starts_with("/api/v1/fs/")
        || path.starts_with("/api/v1/registry/")
        || path.starts_with("/api/v1/membership")
        || path == "/api/v1/connect"
        || path.starts_with("/api/v1/connect/")
        || path.starts_with("/api/v1/shared-groups")
        || path.ends_with("/connect/catalog")
        || path.ends_with("/trackers/settings")
        || path.starts_with("/api/v1/remote_access")
        || path == "/api/v1/relay/settings"
        || path.starts_with("/api/v1/relay/")
        || path.starts_with("/api/v1/update/")
        || path == "/api/v1/debug/tail_logs"
        || path == "/api/v1/debug/clear_logs"
        || path.starts_with("/api/v1/capabilities/allowlist")
        || path == "/api/v1/capabilities/block"
        || path == "/api/v1/capabilities/update"
        || (path == "/api/v1/groups" && *method == Method::POST)
        || path == "/api/v1/group-layout"
        // Resetting an avatar is the same member edit a Group token may already make by
        // setting one, not a removal.
        || (*method == Method::DELETE
            && group_from_path(path).is_some()
            && !is_actor_avatar_path(path))
        || path.ends_with("/reset")
        || is_group_clear_path(path)
}

/// `/api/v1/groups/{group}/clear`; a member's own actions may also end in `/clear`.
fn is_group_clear_path(path: &str) -> bool {
    path.strip_prefix("/api/v1/groups/")
        .and_then(|rest| rest.strip_suffix("/clear"))
        .is_some_and(|group| !group.is_empty() && !group.contains('/'))
}

/// `/api/v1/groups/{group}/actors/{actor}/avatar`, and nothing else ending in `/avatar`
/// (a member may be named `avatar`).
fn is_actor_avatar_path(path: &str) -> bool {
    let Some(tail) = path.strip_prefix("/api/v1/groups/") else {
        return false;
    };
    matches!(
        tail.split('/').collect::<Vec<_>>().as_slice(),
        [group, "actors", actor, "avatar"] if !group.is_empty() && !actor.is_empty()
    )
}

/// A Group's own shell runs with this instance's account, so a Group token never reaches it.
fn is_group_terminal_path(path: &str) -> bool {
    path.strip_prefix("/api/v1/groups/")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(group, tail)| {
            !group.is_empty() && (tail == "group-terminal" || tail.starts_with("group-terminal/"))
        })
}

/// The user's further Chets: their list and everything under one of them.
pub(crate) fn is_chets_path(path: &str) -> bool {
    path == "/api/v1/chets" || path.starts_with("/api/v1/chets/")
}

fn is_codex_voice_path(path: &str) -> bool {
    path.starts_with("/api/v1/codex_voice/")
}

fn group_from_query(request: &Request) -> Option<String> {
    if !matches!(
        request.uri().path(),
        "/api/v1/debug/snapshot" | "/api/v1/capabilities/overview"
    ) {
        return None;
    }
    request
        .uri()
        .query()?
        .split('&')
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            (decode_token(key) == "group_id").then(|| decode_token(value))
        })
        .next_back()
        .filter(|group_id| !group_id.is_empty())
}

fn group_from_path(path: &str) -> Option<String> {
    let tail = path.strip_prefix("/api/v1/groups/")?;
    // Axum decodes captured route parameters before the handler sees them.
    // Authorization must compare the same Group identity with the principal.
    let group_id = decode_token(tail.split('/').next()?);
    group_id.starts_with("g_").then_some(group_id)
}

fn auth_store_failure(error: impl std::fmt::Display) -> Response {
    tracing::error!(%error, "failed to read CCCC access token store");
    failure_text(
        StatusCode::INTERNAL_SERVER_ERROR,
        "auth_store_error",
        "access token store is unavailable",
    )
}

fn authenticate_companion_device(
    home: &cccc_core::HomeLayout,
    request: &Request,
    raw_token: &str,
    token_source: TokenSource,
) -> std::io::Result<Option<AuthenticatedDevice>> {
    let store = CompanionDeviceStore::new(home.clone())?;
    if token_source == TokenSource::Bearer && raw_token.starts_with("dev_") {
        return store.authenticate_token(raw_token);
    }
    let header_str = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    let (Some(device_id), Some(ts_raw), Some(signature)) = (
        header_str("x-cccc-device-id"),
        header_str("x-cccc-device-timestamp"),
        header_str("x-cccc-device-signature"),
    ) else {
        return Ok(None);
    };
    let Ok(timestamp) = ts_raw.parse::<i64>() else {
        return Ok(None);
    };
    let path_and_query = request
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or_else(|| request.uri().path());
    store.authenticate_signed_request(
        device_id,
        timestamp,
        signature,
        request.method().as_str(),
        path_and_query,
    )
}

/// Enforces least-privilege `DeviceScope` rules for paired companion devices.
fn companion_scope_allows(device: &AuthenticatedDevice, request: &Request) -> bool {
    let method = request.method();
    let path = request.uri().path();
    // Companion devices never access IM channel administration/pending endpoints,
    // interactive terminals, or interactive browser surfaces.
    if path == "/api/im"
        || path.starts_with("/api/im/")
        || path.ends_with("/term")
        || path.ends_with("/browser_surface/ws")
        || path.contains("/browser_surface/")
    {
        return false;
    }
    if is_websocket_upgrade(request) {
        // Only the read-only global event stream WS is permitted for companion clients.
        return path == "/api/v1/events/ws" && device.has_scope(DeviceScope::Read);
    }
    if matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS) {
        return device.has_scope(DeviceScope::Read);
    }
    if path == "/api/v1/push/devices" || path.starts_with("/api/v1/push/devices/") {
        return device.has_scope(DeviceScope::Read);
    }
    if *method == Method::POST && path.ends_with("/headless/control") {
        return device.has_scope(DeviceScope::Approve);
    }
    if *method == Method::POST
        && (path.ends_with("/reply")
            || path.ends_with("/send")
            || path.ends_with("/reply_upload")
            || path.ends_with("/send_upload")
            || path.ends_with("/reply-request/answer")
            || path.ends_with("/reply-request/answer_upload")
            || path.ends_with("/reply-request/cancel")
            || path.ends_with("/inbox/user/read")
            || path.ends_with("/inbox/%40user/read"))
    {
        return device.has_scope(DeviceScope::Reply);
    }
    false
}

fn failure_text(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        axum::Json(json!({"ok":false,"error":{"code":code,"message":message,"details":{}}})),
    )
        .into_response()
}

#[cfg(test)]
#[path = "auth_tests.rs"]
mod tests;

#[cfg(test)]
mod local_session_access_tests {
    #[test]
    fn local_session_directory_and_creation_require_admin() {
        for path in [
            "/api/v1/local_sessions",
            "/api/v1/local_sessions/conversations",
            "/api/v1/local_sessions/join",
        ] {
            assert!(super::requires_admin(&axum::http::Method::GET, path));
            assert!(super::requires_admin(&axum::http::Method::POST, path));
        }
    }
}
