use cccc_core::{HomeLayout, session_nodes};
use iroh::EndpointId;
use iroh_relay::server::{Access, AccessControl, ClientRequest, ConnectionId, RelayService};
use std::{
    collections::HashMap,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

pub(crate) const AUTH_PREFIX: &str = "cccc-session-node:";
/// How long a joiner admitted by its shared Group join key keeps the relay
/// before it must be in a roster (CCCC_SHARED_GROUP_V1 §12).
const JOIN_GRACE: std::time::Duration = std::time::Duration::from_secs(120);

pub(crate) struct RelayAccess {
    home: HomeLayout,
    gateway: String,
    hub_id: EndpointId,
    admitted: Mutex<HashMap<ConnectionId, EndpointId>>,
    /// Endpoints admitted by a join key, with the key and when they came. Each
    /// reap checks the key again, so the grace ends once the join is done.
    joiners: Mutex<HashMap<EndpointId, (std::time::Instant, String)>>,
    checks: tokio::sync::Semaphore,
    pub stopped: AtomicBool,
}

impl std::fmt::Debug for RelayAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionNodeRelayAccess")
            .field("hub_id", &self.hub_id)
            .finish_non_exhaustive()
    }
}

impl RelayAccess {
    pub fn new(home: HomeLayout, gateway: String, hub_id: EndpointId) -> Self {
        Self {
            home,
            gateway,
            hub_id,
            admitted: Mutex::default(),
            joiners: Mutex::default(),
            checks: tokio::sync::Semaphore::new(2),
            stopped: AtomicBool::new(false),
        }
    }

    /// Whether an endpoint holds an admitted relay connection now.
    #[cfg(test)]
    pub fn holds(&self, node: &EndpointId) -> bool {
        self.admitted
            .lock()
            .is_ok_and(|admitted| admitted.values().any(|held| held == node))
    }

    pub async fn reap(&self, service: &RelayService) {
        let connections = self
            .admitted
            .lock()
            .map(|map| {
                map.iter()
                    .filter(|(_, node)| **node != self.hub_id)
                    .map(|(id, node)| (*id, *node))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if connections.is_empty() {
            return;
        }
        let pending: Vec<(EndpointId, std::time::Instant, String)> = self
            .joiners
            .lock()
            .map(|mut joiners| {
                joiners.retain(|_, (since, _)| since.elapsed() < JOIN_GRACE);
                joiners
                    .iter()
                    .map(|(node, (since, token))| (*node, *since, token.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let checked: Vec<(EndpointId, std::time::Instant)> = pending
            .iter()
            .map(|(node, since, _)| (*node, *since))
            .collect();
        let home = self.home.clone();
        let gateway = self.gateway.clone();
        let (allowed, members, joining) = tokio::task::spawn_blocking(move || {
            // A joiner keeps its grace only while its key still admits it to
            // the Group it was invited to: not once it is in that roster, nor
            // after the key is revoked or expires, or the Group is dissolved.
            let joining: std::collections::BTreeSet<EndpointId> = pending
                .into_iter()
                .filter(|(node, _, token)| {
                    cccc_core::shared_group::relay_join_admits(&home, token, node.as_bytes())
                })
                .map(|(node, _, _)| node)
                .collect();
            (
                session_nodes::relay_authorities(&home, &gateway).unwrap_or_default(),
                cccc_core::shared_group::relay_members(&home),
                joining,
            )
        })
        .await
        .unwrap_or_default();
        // Drop only the entries checked here that failed and are unchanged: a
        // joiner admitted while the check ran is left for the next reap.
        if let Ok(mut joiners) = self.joiners.lock() {
            joiners.retain(|node, (since, _)| {
                joining.contains(node) || !checked.contains(&(*node, *since))
            });
        }
        for (connection, node) in connections {
            // A member removed from every shared Group this instance shares loses
            // the relay at the next reap (CCCC_SHARED_GROUP_V1 §12), and so does a
            // joiner whose join is done or no longer valid.
            if !joining.contains(&node)
                && !allowed.contains(&node.to_string())
                && !members.contains(node.as_bytes())
            {
                service.clients().disconnect(node, Some(connection));
            }
        }
    }
}

fn denied() -> Access {
    Access::Deny {
        reason: Some("Session-node relay authority is unavailable".into()),
    }
}

impl AccessControl for RelayAccess {
    async fn on_connect(&self, request: &ClientRequest) -> Access {
        if self.stopped.load(Ordering::Acquire) {
            return denied();
        }
        let node = request.endpoint_id();
        if node != self.hub_id {
            let Ok(_check) = self.checks.acquire().await else {
                return denied();
            };
            if self.stopped.load(Ordering::Acquire) {
                return denied();
            }
            let raw = request.auth_token();
            let token = raw
                .as_deref()
                .and_then(|value| value.strip_prefix(AUTH_PREFIX).map(str::to_owned));
            let home = self.home.clone();
            let gateway = self.gateway.clone();
            let id = node.to_string();
            let key = *node.as_bytes();
            let result = tokio::task::spawn_blocking(move || {
                let invite = token.as_deref().and_then(|value| value.split_once(':'));
                if session_nodes::authorize_relay(&home, &gateway, &id, invite).is_ok()
                    // Shared Group members relay through each other (§12).
                    || cccc_core::shared_group::relay_members(&home).contains(&key)
                {
                    Some(None)
                } else {
                    // A joiner is in no roster yet: it shows its join key (§12).
                    raw.filter(|raw| cccc_core::shared_group::relay_join_admits(&home, raw, &key))
                        .map(Some)
                }
            })
            .await;
            match result {
                Ok(Some(Some(token))) => {
                    if let Ok(mut joiners) = self.joiners.lock() {
                        joiners
                            .entry(node)
                            .or_insert_with(|| (std::time::Instant::now(), token));
                    }
                }
                Ok(Some(None)) => {}
                _ => return denied(),
            }
        }
        let Ok(mut admitted) = self.admitted.lock() else {
            return denied();
        };
        if self.stopped.load(Ordering::Acquire)
            || admitted.len() >= 65
            || admitted
                .values()
                .filter(|current| **current == node)
                .count()
                >= 2
        {
            return denied();
        }
        admitted.insert(request.connection_id(), node);
        Access::Allow
    }

    fn on_disconnect(&self, _: EndpointId, connection: ConnectionId) {
        if let Ok(mut admitted) = self.admitted.lock() {
            admitted.remove(&connection);
        }
    }
}
