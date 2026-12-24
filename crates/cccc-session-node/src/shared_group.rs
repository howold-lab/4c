//! QUIC endpoint for shared Groups (CCCC_SHARED_GROUP_V1 §3). The daemon owns the
//! policy (`cccc_daemon::shared_group_net`); this module only moves one request
//! and one response frame per stream between endpoints keyed by instance keys.
//! Direct IP paths come first; member-hosted relays carry the rest (§12).
use crate::connect_lan::{read_frame, write_frame};
use anyhow::{Context, Result, ensure};
use cccc_core::HomeLayout;
use cccc_core::shared_group::SHARED_GROUP_ALPN;
use cccc_daemon::shared_group_net::{MAX_FRAME, RelayRoute, SharedGroupHost, SharedGroupInbound};
use futures_util::future::BoxFuture;
use iroh::{
    Endpoint, EndpointAddr, PublicKey, RelayConfig, RelayUrl, SecretKey, TransportAddr,
    endpoint::{Connection, RecvStream, SendStream, presets},
};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, SocketAddr},
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{
    sync::{Mutex, Semaphore},
    task::JoinHandle,
    time::Instant,
};

#[cfg(test)]
#[path = "shared_group_tests.rs"]
mod tests;

const CONNECT_BUDGET: Duration = Duration::from_secs(5);
const REQUEST_BUDGET: Duration = Duration::from_secs(30);
const IDLE_CLOSE: Duration = Duration::from_secs(45);
const STREAMS_PER_PEER: u32 = 8;
const MAX_INBOUND_CONNECTIONS: usize = 64;
// Only responses carry event batches. Join, Sync and Fetch are control frames.
const MAX_REQUEST_BYTES: usize = 256 * 1024;
const MAX_INBOUND_REQUESTS: usize = 32;

struct Outbound {
    connection: Connection,
    last_used: Instant,
}

// The two endpoints may dial each other at the same time. Keep each direction
// separately: a failed stream or late close must not evict its replacement.
#[derive(Default)]
struct Links {
    outbound: HashMap<PublicKey, Outbound>,
    incoming: HashMap<PublicKey, Connection>,
}

impl Links {
    fn forget(&mut self, connection: &Connection) {
        let key = connection.remote_id();
        let id = connection.stable_id();
        if self
            .outbound
            .get(&key)
            .is_some_and(|v| v.connection.stable_id() == id)
        {
            self.outbound.remove(&key);
        }
        if self.incoming.get(&key).is_some_and(|v| v.stable_id() == id) {
            self.incoming.remove(&key);
        }
    }
}

struct Peering {
    links: Mutex<Links>,
    inbound: Arc<dyn SharedGroupInbound>,
    requests: Arc<Semaphore>,
}

struct Running {
    endpoint: Endpoint,
    accept: JoinHandle<()>,
    peers: Arc<Peering>,
    /// The relay map as last set, with each relay's auth token.
    relays: Arc<Mutex<HashMap<RelayUrl, Option<String>>>>,
}

fn running() -> &'static Mutex<HashMap<PathBuf, Running>> {
    static RUNNING: OnceLock<Mutex<HashMap<PathBuf, Running>>> = OnceLock::new();
    RUNNING.get_or_init(Default::default)
}

/// Registered by the `cccc` binary before the daemon starts.
pub struct SharedGroupEndpoint;

impl SharedGroupHost for SharedGroupEndpoint {
    fn start(
        &self,
        home: HomeLayout,
        seed: [u8; 32],
        port: u16,
        inbound: Arc<dyn SharedGroupInbound>,
    ) -> BoxFuture<'static, Result<u16>> {
        Box::pin(async move {
            let mut all = running().lock().await;
            if let Some(previous) = all.remove(home.root()) {
                close(previous).await;
            }
            let bind = |port: u16| {
                Endpoint::builder(presets::Minimal)
                    .secret_key(SecretKey::from_bytes(&seed))
                    .alpns(vec![SHARED_GROUP_ALPN.to_vec()])
                    .clear_ip_transports()
                    // Member relays join at run time (§12); never a public default.
                    .relay_mode(iroh::RelayMode::Custom(iroh::RelayMap::empty()))
                    .bind_addr((Ipv4Addr::UNSPECIFIED, port))
            };
            // The saved port keeps advertised addresses stable; fall back if it is taken.
            let endpoint = match bind(port)?.bind().await {
                Ok(endpoint) => endpoint,
                Err(_) if port != 0 => bind(0)?.bind().await?,
                Err(error) => {
                    return Err(error).context("Could not bind the shared Group UDP port");
                }
            };
            let bound = endpoint
                .bound_sockets()
                .into_iter()
                .find(SocketAddr::is_ipv4)
                .context("The shared Group UDP socket is unavailable")?
                .port();
            let peers = Arc::new(Peering {
                links: Mutex::default(),
                inbound,
                requests: Arc::new(Semaphore::new(MAX_INBOUND_REQUESTS)),
            });
            let accept = tokio::spawn(accept(endpoint.clone(), peers.clone()));
            all.insert(
                home.root().to_path_buf(),
                Running {
                    endpoint,
                    accept,
                    peers,
                    relays: Default::default(),
                },
            );
            Ok(bound)
        })
    }

    fn stop(&self, home: HomeLayout) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let previous = running().lock().await.remove(home.root());
            if let Some(previous) = previous {
                close(previous).await;
            }
        })
    }

    fn send(
        &self,
        home: HomeLayout,
        peer_key: [u8; 32],
        addresses: Vec<SocketAddr>,
        relays: Vec<String>,
        request: Vec<u8>,
    ) -> BoxFuture<'static, Result<Vec<u8>, String>> {
        Box::pin(async move {
            if request.len() > MAX_REQUEST_BYTES {
                return Err("shared Group control request exceeds frame limit".into());
            }
            let (endpoint, peers) = {
                let all = running().lock().await;
                let running = all
                    .get(home.root())
                    .ok_or("the shared Group endpoint is stopped")?;
                (running.endpoint.clone(), running.peers.clone())
            };
            let key = PublicKey::from_bytes(&peer_key).map_err(|error| error.to_string())?;
            let relays = relays
                .iter()
                .filter_map(|url| url.parse::<RelayUrl>().ok())
                .collect();
            let connection = connection(&endpoint, &peers, key, addresses, relays)
                .await
                .map_err(|error| error.to_string())?;
            let result = async {
                let (mut send, mut recv) =
                    tokio::time::timeout(CONNECT_BUDGET, connection.open_bi()).await??;
                tokio::time::timeout(REQUEST_BUDGET, async {
                    write_frame(&mut send, &request).await?;
                    send.finish()?;
                    read_frame(&mut recv, MAX_FRAME).await
                })
                .await?
            }
            .await;
            let mut links = peers.links.lock().await;
            if result.is_err() {
                links.forget(&connection);
            } else if links
                .incoming
                .get(&key)
                .is_some_and(|c| c.stable_id() == connection.stable_id())
            {
                // A legacy dialer never accepts reverse requests. Cache this
                // direction only after a reply, and never replace a fresh dial.
                links.outbound.entry(key).or_insert_with(|| Outbound {
                    connection,
                    last_used: Instant::now(),
                });
            }
            result.map_err(|error: anyhow::Error| error.to_string())
        })
    }

    fn set_relays(&self, home: HomeLayout, routes: Vec<RelayRoute>) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let (endpoint, relays) = {
                let all = running().lock().await;
                let Some(running) = all.get(home.root()) else {
                    return;
                };
                (running.endpoint.clone(), running.relays.clone())
            };
            let wanted: HashMap<RelayUrl, Option<String>> = routes
                .into_iter()
                .filter_map(|route| Some((route.url.parse().ok()?, route.token)))
                .collect();
            let mut current = relays.lock().await;
            if *current == wanted {
                return;
            }
            for url in current.keys().filter(|url| !wanted.contains_key(*url)) {
                endpoint.remove_relay(url).await;
            }
            for (url, token) in &wanted {
                if current.get(url) != Some(token) {
                    let mut config = RelayConfig::new(url.clone(), None);
                    if let Some(token) = token {
                        config = config.with_auth_token(token.clone());
                    }
                    endpoint.insert_relay(url.clone(), Arc::new(config)).await;
                }
            }
            *current = wanted;
        })
    }

    fn home_relay(&self, home: HomeLayout) -> BoxFuture<'static, Option<String>> {
        Box::pin(async move {
            let all = running().lock().await;
            let running = all.get(home.root())?;
            running
                .endpoint
                .addr()
                .relay_urls()
                .next()
                .map(ToString::to_string)
        })
    }
}

async fn connection(
    endpoint: &Endpoint,
    peers: &Arc<Peering>,
    key: PublicKey,
    addresses: Vec<SocketAddr>,
    relays: Vec<RelayUrl>,
) -> Result<Connection> {
    let mut all = peers.links.lock().await;
    all.outbound.retain(|_, entry| {
        entry.last_used.elapsed() < IDLE_CLOSE && entry.connection.close_reason().is_none()
    });
    if let Some(entry) = all.outbound.get_mut(&key) {
        entry.last_used = Instant::now();
        return Ok(entry.connection.clone());
    }
    drop(all);
    // Prefer a normal dial: older peers do not serve requests on connections
    // they initiated. Fall back before writing any bytes, never replay a call.
    let connection = match dial(endpoint, key, addresses, relays).await {
        Ok(connection) => {
            tokio::spawn(serve(connection.clone(), peers.clone(), true));
            connection
        }
        Err(error) => {
            return peers
                .links
                .lock()
                .await
                .incoming
                .get(&key)
                .filter(|c| c.close_reason().is_none())
                .cloned()
                .ok_or(error);
        }
    };
    peers.links.lock().await.outbound.insert(
        key,
        Outbound {
            connection: connection.clone(),
            last_used: Instant::now(),
        },
    );
    Ok(connection)
}

async fn dial(
    endpoint: &Endpoint,
    key: PublicKey,
    addresses: Vec<SocketAddr>,
    relays: Vec<RelayUrl>,
) -> Result<Connection> {
    ensure!(
        !addresses.is_empty() || !relays.is_empty(),
        "No address for this member"
    );
    // Direct paths and the member's relay together: iroh tries the direct paths
    // and moves off the relay once one works (§12).
    let mut destination = EndpointAddr::new(key);
    for address in addresses {
        destination = destination.with_ip_addr(address);
    }
    for relay in relays {
        destination = destination.with_relay_url(relay);
    }
    let connection = tokio::time::timeout(
        CONNECT_BUDGET,
        endpoint.connect(destination, SHARED_GROUP_ALPN),
    )
    .await
    .context("The shared Group connection timed out")??;
    ensure!(
        connection.remote_id() == key,
        "The shared Group peer key does not match"
    );
    Ok(connection)
}

async fn close(running: Running) {
    running.accept.abort();
    for (_, entry) in running.peers.links.lock().await.outbound.drain() {
        entry
            .connection
            .close(0u32.into(), b"shared Group endpoint stopped");
    }
    running.endpoint.close().await;
}

async fn accept(endpoint: Endpoint, peers: Arc<Peering>) {
    let permits = Arc::new(Semaphore::new(MAX_INBOUND_CONNECTIONS));
    let mut tasks = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else { break };
                let Ok(permit) = permits.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let peers = peers.clone();
                tasks.spawn(async move {
                    let _permit = permit;
                    let Ok(Ok(connection)) = tokio::time::timeout(CONNECT_BUDGET, incoming).await else {
                        return;
                    };
                    peers.links.lock().await.incoming.insert(connection.remote_id(), connection.clone());
                    serve(connection, peers, false).await;
                });
            }
        }
    }
    tasks.abort_all();
}

async fn serve(connection: Connection, peers: Arc<Peering>, dialed: bool) {
    connection.set_max_concurrent_bi_streams(STREAMS_PER_PEER.into());
    let peer_key = *connection.remote_id().as_bytes();
    let mut streams = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            Some(_) = streams.join_next(), if !streams.is_empty() => {}
            stream = tokio::time::timeout(IDLE_CLOSE, connection.accept_bi()) => {
                let Ok(Ok((send, recv))) = stream else {
                    // On a dialled connection an older peer may never open a
                    // reverse stream, even while our requests are succeeding.
                    if stream.is_err() && dialed && peers.links.lock().await.outbound
                        .get(&connection.remote_id()).is_some_and(|entry| {
                            entry.connection.stable_id() == connection.stable_id() &&
                            entry.last_used.elapsed() < IDLE_CLOSE
                        }) {
                        continue;
                    }
                    break
                };
                let Ok(permit) = peers.requests.clone().try_acquire_owned() else { continue };
                let inbound = peers.inbound.clone();
                // Only the authenticated connection can supply direct dial-back paths.
                let paths = connection.paths().iter().filter_map(|path| match path.remote_addr() {
                    TransportAddr::Ip(addr) => Some(addr.to_string()),
                    TransportAddr::Relay(url) => Some(url.to_string()),
                    _ => None,
                }).collect();
                streams.spawn(async move {
                    let _permit = permit;
                    if let Err(error) = request(peer_key, paths, send, recv, inbound).await {
                        // Request bodies are never logged.
                        tracing::debug!(error_class = %error.root_cause(), "shared Group request failed");
                    }
                });
            }
        }
    }
    streams.abort_all();
    peers.links.lock().await.forget(&connection);
    connection.close(0u32.into(), b"shared Group idle");
}

async fn request(
    peer_key: [u8; 32],
    paths: Vec<String>,
    mut send: SendStream,
    mut recv: RecvStream,
    inbound: Arc<dyn SharedGroupInbound>,
) -> Result<()> {
    let request = tokio::time::timeout(CONNECT_BUDGET, read_frame(&mut recv, MAX_REQUEST_BYTES))
        .await
        .context("The shared Group request timed out")??;
    let response = inbound
        .handle(peer_key, paths, request)
        .await
        .map_err(anyhow::Error::msg)?;
    ensure!(
        response.len() <= MAX_FRAME,
        "Shared Group response too large"
    );
    tokio::time::timeout(REQUEST_BUDGET, async {
        write_frame(&mut send, &response).await?;
        send.finish()?;
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("The shared Group response timed out")??;
    Ok(())
}
