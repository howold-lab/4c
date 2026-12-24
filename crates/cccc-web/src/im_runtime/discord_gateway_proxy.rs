use crate::proxy_tunnel::ProxyConfig;
use futures_util::{SinkExt, StreamExt};
use reqwest::Url;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};
#[cfg(test)]
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, accept_async_with_config, client_async_tls_with_config,
};

const DISCORD_GATEWAY_HOST: &str = "gateway.discord.gg";
const DISCORD_GATEWAY_PORT: u16 = 443;
const DISCORD_GATEWAY_URL: &str = "wss://gateway.discord.gg/?v=10";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

type RemoteSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub(super) struct GatewayRelay {
    pub(super) local_url: String,
    pub(super) task: JoinHandle<()>,
    latest_error: Arc<Mutex<Option<String>>>,
}

impl GatewayRelay {
    pub(super) fn latest_error(&self) -> Option<String> {
        self.latest_error
            .lock()
            .ok()
            .and_then(|error| error.clone())
    }
}

pub(super) async fn start_from_env(
    shutdown: watch::Receiver<bool>,
) -> Result<Option<GatewayRelay>, String> {
    let Some(proxy) = ProxyConfig::from_env(DISCORD_GATEWAY_HOST, DISCORD_GATEWAY_PORT)? else {
        return Ok(None);
    };
    start(proxy, DISCORD_GATEWAY_URL, shutdown).await.map(Some)
}

async fn start(
    proxy: ProxyConfig,
    remote_url: &str,
    shutdown: watch::Receiver<bool>,
) -> Result<GatewayRelay, String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|error| format!("failed to bind Discord gateway proxy relay: {error}"))?;
    let address = listener
        .local_addr()
        .map_err(|error| format!("failed to read Discord gateway relay address: {error}"))?;
    let latest_error = Arc::new(Mutex::new(None));
    let task_error = Arc::clone(&latest_error);
    let proxy_label = proxy.label();
    let remote_url = remote_url.to_owned();
    let task = tokio::spawn(async move {
        run(listener, proxy, remote_url, task_error, shutdown).await;
    });
    tracing::info!(proxy = %proxy_label, "Discord gateway is using the configured proxy");
    Ok(GatewayRelay {
        local_url: format!("ws://{address}"),
        task,
        latest_error,
    })
}

async fn run(
    listener: TcpListener,
    proxy: ProxyConfig,
    remote_url: String,
    latest_error: Arc<Mutex<Option<String>>>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                match accepted {
                    Ok((stream, _)) => {
                        let proxy = proxy.clone();
                        let remote_url = remote_url.clone();
                        let latest_error = Arc::clone(&latest_error);
                        connections.spawn(async move {
                            if let Err(error) = relay_connection(stream, &proxy, &remote_url).await {
                                if let Ok(mut latest) = latest_error.lock() {
                                    *latest = Some(error.clone());
                                }
                                tracing::warn!(%error, proxy = %proxy.label(), "Discord gateway relay failed");
                            } else if let Ok(mut latest) = latest_error.lock() {
                                *latest = None;
                            }
                        });
                    }
                    Err(error) => {
                        tracing::warn!(%error, "Discord gateway relay listener failed");
                        break;
                    }
                }
            }
            Some(result) = connections.join_next(), if !connections.is_empty() => {
                if let Err(error) = result {
                    tracing::debug!(%error, "Discord gateway relay connection task stopped");
                }
            }
        }
    }
    connections.abort_all();
    while connections.join_next().await.is_some() {}
}

async fn relay_connection(
    local_stream: TcpStream,
    proxy: &ProxyConfig,
    remote_url: &str,
) -> Result<(), String> {
    let mut remote = connect_remote(proxy, remote_url).await?;
    let mut local = accept_async_with_config(local_stream, Some(websocket_config()))
        .await
        .map_err(|error| format!("local Discord gateway relay handshake failed: {error}"))?;
    loop {
        tokio::select! {
            message = local.next() => {
                let Some(message) = message else { break };
                let message = message.map_err(|error| format!("local Discord gateway relay read failed: {error}"))?;
                let closing = message.is_close();
                remote.send(message).await.map_err(|error| format!("Discord gateway proxy write failed: {error}"))?;
                if closing { break; }
            }
            message = remote.next() => {
                let Some(message) = message else { break };
                let message = message.map_err(|error| format!("Discord gateway proxy read failed: {error}"))?;
                let closing = message.is_close();
                local.send(message).await.map_err(|error| format!("local Discord gateway relay write failed: {error}"))?;
                if closing { break; }
            }
        }
    }
    Ok(())
}

async fn connect_remote(proxy: &ProxyConfig, remote_url: &str) -> Result<RemoteSocket, String> {
    tokio::time::timeout(CONNECT_TIMEOUT, connect_remote_via_proxy(proxy, remote_url))
        .await
        .map_err(|_| format!("configured proxy {} timed out", proxy.label()))?
        .map_err(|error| format!("configured proxy failed: {error}"))
}

async fn connect_remote_via_proxy(
    proxy: &ProxyConfig,
    remote_url: &str,
) -> Result<RemoteSocket, String> {
    let remote =
        Url::parse(remote_url).map_err(|error| format!("invalid Discord gateway URL: {error}"))?;
    let target_host = remote
        .host_str()
        .ok_or_else(|| "Discord gateway host is missing".to_owned())?;
    let target_port = remote
        .port_or_known_default()
        .ok_or_else(|| "Discord gateway port is missing".to_owned())?;
    let tunnel = proxy.open_tunnel(target_host, target_port).await?;
    client_async_tls_with_config(remote_url, tunnel, Some(websocket_config()), None)
        .await
        .map(|(socket, _)| socket)
        .map_err(|error| {
            format!("Discord gateway WebSocket handshake through proxy failed: {error}")
        })
}

fn websocket_config() -> WebSocketConfig {
    let mut config = WebSocketConfig::default();
    config.max_message_size = None;
    config.max_frame_size = None;
    config
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy_tunnel::{ProxyKind, read_http_header};
    use tokio::io::AsyncWriteExt;
    use tokio::io::copy_bidirectional;
    use tokio_tungstenite::accept_async;
    use tokio_tungstenite::tungstenite::Message;

    #[test]
    fn resolves_https_proxy_without_exposing_credentials() {
        let proxy = ProxyConfig::from_values(
            |key| (key == "HTTPS_PROXY").then(|| "http://user:secret@127.0.0.1:7890".to_owned()),
            DISCORD_GATEWAY_HOST,
            DISCORD_GATEWAY_PORT,
        )
        .expect("proxy config")
        .expect("proxy");

        assert_eq!(proxy.label(), "http://127.0.0.1:7890");
        assert!(!proxy.label().contains("user"));
        assert!(!proxy.label().contains("secret"));
    }

    #[test]
    fn no_proxy_bypasses_exact_and_parent_domains() {
        for rules in ["gateway.discord.gg", ".discord.gg", "discord.gg"] {
            let proxy = ProxyConfig::from_values(
                |key| match key {
                    "HTTPS_PROXY" => Some("http://127.0.0.1:7890".to_owned()),
                    "NO_PROXY" => Some(rules.to_owned()),
                    _ => None,
                },
                DISCORD_GATEWAY_HOST,
                DISCORD_GATEWAY_PORT,
            )
            .expect("proxy config");
            assert!(proxy.is_none(), "rules={rules}");
        }
    }

    #[tokio::test]
    async fn configured_proxy_failure_never_falls_back_to_direct_connection() {
        let remote_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("remote listener");
        let remote_address = remote_listener.local_addr().expect("remote address");
        let (direct_contact_tx, direct_contact_rx) = tokio::sync::oneshot::channel();
        let remote = tokio::spawn(async move {
            let (stream, _) = remote_listener.accept().await.expect("remote accept");
            let _ = direct_contact_tx.send(());
            let _ = accept_async(stream).await;
        });

        let proxy_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("proxy listener");
        let proxy_address = proxy_listener.local_addr().expect("proxy address");
        let proxy_task = tokio::spawn(async move {
            let (mut inbound, _) = proxy_listener.accept().await.expect("proxy accept");
            let _ = read_http_header(&mut inbound)
                .await
                .expect("CONNECT request");
            inbound
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                .await
                .expect("CONNECT rejection");
        });
        let proxy = ProxyConfig {
            kind: ProxyKind::Http,
            host: proxy_address.ip().to_string(),
            port: proxy_address.port(),
            username: String::new(),
            password: String::new(),
        };

        let result = connect_remote(&proxy, &format!("ws://{remote_address}")).await;

        assert!(result.is_err(), "configured proxy must be fail-closed");
        assert!(
            tokio::time::timeout(Duration::from_millis(100), direct_contact_rx)
                .await
                .is_err(),
            "the direct endpoint must not be contacted"
        );
        remote.abort();
        proxy_task.await.expect("proxy task");
    }

    #[tokio::test]
    async fn relays_websocket_frames_through_http_connect_proxy() {
        let remote_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("remote listener");
        let remote_address = remote_listener.local_addr().expect("remote address");
        let remote = tokio::spawn(async move {
            let (stream, _) = remote_listener.accept().await.expect("remote accept");
            let mut socket = accept_async(stream).await.expect("remote websocket");
            let message = socket
                .next()
                .await
                .expect("remote message")
                .expect("remote frame");
            assert_eq!(message.into_text().expect("text"), "ping");
            socket
                .send(Message::Text("pong".into()))
                .await
                .expect("remote send");
            while let Some(message) = socket.next().await {
                match message {
                    Ok(message) if message.is_close() => break,
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
        });

        let proxy_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("proxy listener");
        let proxy_address = proxy_listener.local_addr().expect("proxy address");
        let proxy_task = tokio::spawn(async move {
            let (mut inbound, _) = proxy_listener.accept().await.expect("proxy accept");
            let request = read_http_header(&mut inbound)
                .await
                .expect("CONNECT request");
            assert!(
                request.starts_with(&format!("CONNECT {remote_address} HTTP/1.1")),
                "{request}"
            );
            let mut outbound = TcpStream::connect(remote_address)
                .await
                .expect("remote connect");
            inbound
                .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                .await
                .expect("CONNECT response");
            copy_bidirectional(&mut inbound, &mut outbound)
                .await
                .expect("proxy relay");
        });

        let proxy = ProxyConfig {
            kind: ProxyKind::Http,
            host: proxy_address.ip().to_string(),
            port: proxy_address.port(),
            username: String::new(),
            password: String::new(),
        };
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let relay = start(proxy, &format!("ws://{remote_address}"), shutdown_rx)
            .await
            .expect("gateway relay");
        let (mut client, _) =
            connect_async_with_config(&relay.local_url, Some(websocket_config()), false)
                .await
                .expect("local client");
        client
            .send(Message::Text("ping".into()))
            .await
            .expect("local send");
        let response = client
            .next()
            .await
            .expect("local response")
            .expect("local frame");
        assert_eq!(response.into_text().expect("response text"), "pong");
        assert!(relay.latest_error().is_none());

        let _ = shutdown_tx.send(true);
        tokio::time::timeout(Duration::from_secs(2), relay.task)
            .await
            .expect("relay shutdown")
            .expect("relay task");
        remote.await.expect("remote task");
        proxy_task.abort();
        let _ = proxy_task.await;
    }
}
