//! Outbound TCP through the proxy this computer already uses. No address or port is built in.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use percent_encoding::percent_decode_str;
use reqwest::Url;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const MAX_PROXY_HEADER_BYTES: usize = 16 * 1024;

/// How one destination is reached. A configured proxy that cannot be used is never
/// replaced by a direct connection.
pub(crate) enum Route {
    Direct,
    Proxy(ProxyConfig),
    Unavailable,
}

impl Route {
    /// Environment first, then the system setting, read again for every call.
    pub(crate) fn for_target(host: &str, port: u16) -> Self {
        Self::select(
            |key| std::env::var(key).ok(),
            host,
            port,
            || {
                // An IPv6 literal needs brackets inside a URL.
                let host = if host.contains(':') {
                    format!("[{host}]")
                } else {
                    host.to_owned()
                };
                Url::parse(&format!("https://{host}:{port}/"))
                    .map_or(cccc_session_node::SystemProxy::Unavailable, |url| {
                        cccc_session_node::system_proxy(&url)
                    })
            },
        )
    }

    fn select(
        value: impl Fn(&str) -> Option<String>,
        host: &str,
        port: u16,
        system: impl FnOnce() -> cccc_session_node::SystemProxy,
    ) -> Self {
        use cccc_session_node::SystemProxy;
        // The provider is reached over HTTPS, so a plain-HTTP setting says nothing about it.
        let value = |key: &str| {
            (!key.eq_ignore_ascii_case("http_proxy"))
                .then(|| value(key))
                .flatten()
        };
        match ProxyConfig::from_values(value, host, port) {
            Ok(Some(proxy)) => return Self::Proxy(proxy),
            Err(_) => return Self::Unavailable,
            Ok(None) => {}
        }
        let excluded = ["no_proxy", "NO_PROXY"]
            .into_iter()
            .find_map(&value)
            .is_some_and(|rules| bypasses_proxy(&rules, host, port));
        // An explicitly empty setting turns the system proxy off.
        if excluded || PROXY_VARIABLES.into_iter().any(|key| value(key).is_some()) {
            return Self::Direct;
        }
        match system() {
            SystemProxy::Direct => Self::Direct,
            SystemProxy::Proxy(url) => ProxyConfig::from_url(&url, "system settings")
                .map_or(Self::Unavailable, Self::Proxy),
            SystemProxy::Unavailable => Self::Unavailable,
        }
    }
}

const PROXY_VARIABLES: [&str; 6] = [
    "https_proxy",
    "HTTPS_PROXY",
    "http_proxy",
    "HTTP_PROXY",
    "all_proxy",
    "ALL_PROXY",
];

#[derive(Clone, Copy)]
pub(crate) enum ProxyKind {
    Http,
    Socks5,
}

#[derive(Clone)]
pub(crate) struct ProxyConfig {
    pub(crate) kind: ProxyKind,
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) username: String,
    pub(crate) password: String,
}

impl ProxyConfig {
    pub(crate) fn from_env(target_host: &str, target_port: u16) -> Result<Option<Self>, String> {
        Self::from_values(|key| std::env::var(key).ok(), target_host, target_port)
    }

    pub(crate) fn from_values(
        value: impl Fn(&str) -> Option<String>,
        target_host: &str,
        target_port: u16,
    ) -> Result<Option<Self>, String> {
        let no_proxy = value("no_proxy").or_else(|| value("NO_PROXY"));
        if no_proxy
            .as_deref()
            .is_some_and(|rules| bypasses_proxy(rules, target_host, target_port))
        {
            return Ok(None);
        }
        let selected = PROXY_VARIABLES.into_iter().find_map(|key| {
            value(key)
                .filter(|candidate| !candidate.trim().is_empty())
                .map(|candidate| (key, candidate))
        });
        let Some((source, raw)) = selected else {
            return Ok(None);
        };
        let normalized = if raw.contains("://") {
            raw.trim().to_owned()
        } else {
            format!("http://{}", raw.trim())
        };
        let url = Url::parse(&normalized).map_err(|_| format!("invalid proxy URL in {source}"))?;
        Self::from_url(&url, source).map(Some)
    }

    fn from_url(url: &Url, source: &str) -> Result<Self, String> {
        let kind = match url.scheme() {
            "http" => ProxyKind::Http,
            "socks5" | "socks5h" => ProxyKind::Socks5,
            scheme => {
                return Err(format!(
                    "unsupported proxy scheme {scheme}; use http:// or socks5://"
                ));
            }
        };
        let host = url
            .host_str()
            .filter(|host| !host.is_empty())
            .ok_or_else(|| format!("proxy host is missing in {source}"))?;
        let port = url
            .port_or_known_default()
            .ok_or_else(|| format!("proxy port is missing in {source}"))?;
        Ok(Self {
            kind,
            // Connecting takes a bare IPv6 address; a URL and CONNECT take brackets.
            host: host.trim_matches(['[', ']']).to_owned(),
            port,
            username: decode_userinfo(url.username()),
            password: decode_userinfo(url.password().unwrap_or_default()),
        })
    }

    pub(crate) fn label(&self) -> String {
        let scheme = match self.kind {
            ProxyKind::Http => "http",
            ProxyKind::Socks5 => "socks5",
        };
        format!("{scheme}://{}", authority(&self.host, self.port))
    }

    pub(crate) async fn open_tunnel(
        &self,
        target_host: &str,
        target_port: u16,
    ) -> Result<TcpStream, String> {
        let stream = TcpStream::connect((self.host.as_str(), self.port))
            .await
            .map_err(|error| format!("could not connect to proxy {}: {error}", self.label()))?;
        match self.kind {
            ProxyKind::Http => {
                self.open_http_tunnel(stream, target_host, target_port)
                    .await
            }
            ProxyKind::Socks5 => {
                self.open_socks5_tunnel(stream, target_host, target_port)
                    .await
            }
        }
    }

    async fn open_http_tunnel(
        &self,
        mut stream: TcpStream,
        target_host: &str,
        target_port: u16,
    ) -> Result<TcpStream, String> {
        let authority = authority(target_host, target_port);
        let authorization = if self.username.is_empty() {
            String::new()
        } else {
            let credentials = STANDARD.encode(format!("{}:{}", self.username, self.password));
            format!("Proxy-Authorization: Basic {credentials}\r\n")
        };
        let request = format!(
            "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\nProxy-Connection: Keep-Alive\r\n{authorization}\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|error| format!("failed to write HTTP CONNECT request: {error}"))?;
        let header = read_http_header(&mut stream).await?;
        let status_line = header
            .lines()
            .next()
            .ok_or_else(|| "HTTP proxy returned an empty response".to_owned())?;
        let status = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|value| value.parse::<u16>().ok())
            .ok_or_else(|| "HTTP proxy returned an invalid status line".to_owned())?;
        if !(200..300).contains(&status) {
            return Err(format!(
                "HTTP proxy CONNECT was rejected with status {status}"
            ));
        }
        Ok(stream)
    }

    async fn open_socks5_tunnel(
        &self,
        mut stream: TcpStream,
        target_host: &str,
        target_port: u16,
    ) -> Result<TcpStream, String> {
        let has_credentials = !self.username.is_empty();
        let methods: &[u8] = if has_credentials {
            &[0x00, 0x02]
        } else {
            &[0x00]
        };
        let mut greeting = vec![0x05, methods.len() as u8];
        greeting.extend_from_slice(methods);
        stream
            .write_all(&greeting)
            .await
            .map_err(|error| format!("failed to write SOCKS5 greeting: {error}"))?;
        let mut choice = [0_u8; 2];
        stream
            .read_exact(&mut choice)
            .await
            .map_err(|error| format!("failed to read SOCKS5 greeting: {error}"))?;
        if choice[0] != 0x05 {
            return Err("SOCKS5 proxy returned an invalid protocol version".into());
        }
        match choice[1] {
            0x00 => {}
            0x02 if has_credentials => self.authenticate_socks5(&mut stream).await?,
            0xff => return Err("SOCKS5 proxy has no acceptable authentication method".into()),
            method => {
                return Err(format!(
                    "SOCKS5 proxy selected unsupported authentication method {method:#04x}"
                ));
            }
        }
        let host = target_host.as_bytes();
        if host.len() > u8::MAX as usize {
            return Err("target hostname is too long for SOCKS5".into());
        }
        let mut request = vec![0x05, 0x01, 0x00];
        match target_host.parse() {
            Ok(std::net::IpAddr::V4(address)) => {
                request.push(0x01);
                request.extend_from_slice(&address.octets());
            }
            Ok(std::net::IpAddr::V6(address)) => {
                request.push(0x04);
                request.extend_from_slice(&address.octets());
            }
            Err(_) => {
                request.extend_from_slice(&[0x03, host.len() as u8]);
                request.extend_from_slice(host);
            }
        }
        request.extend_from_slice(&target_port.to_be_bytes());
        stream
            .write_all(&request)
            .await
            .map_err(|error| format!("failed to write SOCKS5 CONNECT request: {error}"))?;
        read_socks5_connect_response(&mut stream).await?;
        Ok(stream)
    }

    async fn authenticate_socks5(&self, stream: &mut TcpStream) -> Result<(), String> {
        let username = self.username.as_bytes();
        let password = self.password.as_bytes();
        if username.len() > u8::MAX as usize || password.len() > u8::MAX as usize {
            return Err("SOCKS5 proxy credentials are too long".into());
        }
        let mut request = vec![0x01, username.len() as u8];
        request.extend_from_slice(username);
        request.push(password.len() as u8);
        request.extend_from_slice(password);
        stream
            .write_all(&request)
            .await
            .map_err(|error| format!("failed to write SOCKS5 authentication: {error}"))?;
        let mut response = [0_u8; 2];
        stream
            .read_exact(&mut response)
            .await
            .map_err(|error| format!("failed to read SOCKS5 authentication: {error}"))?;
        if response != [0x01, 0x00] {
            return Err("SOCKS5 proxy authentication failed".into());
        }
        Ok(())
    }
}

pub(crate) async fn read_http_header(stream: &mut TcpStream) -> Result<String, String> {
    let mut header = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !header.windows(4).any(|window| window == b"\r\n\r\n") {
        if header.len() >= MAX_PROXY_HEADER_BYTES {
            return Err("HTTP proxy response headers are too large".into());
        }
        let read = stream
            .read(&mut chunk)
            .await
            .map_err(|error| format!("failed to read HTTP proxy response: {error}"))?;
        if read == 0 {
            return Err("HTTP proxy closed before completing CONNECT".into());
        }
        header.extend_from_slice(&chunk[..read]);
    }
    String::from_utf8(header).map_err(|_| "HTTP proxy returned non-UTF-8 headers".into())
}

async fn read_socks5_connect_response(stream: &mut TcpStream) -> Result<(), String> {
    let mut header = [0_u8; 4];
    stream
        .read_exact(&mut header)
        .await
        .map_err(|error| format!("failed to read SOCKS5 CONNECT response: {error}"))?;
    if header[0] != 0x05 {
        return Err("SOCKS5 proxy returned an invalid protocol version".into());
    }
    if header[1] != 0x00 {
        return Err(format!(
            "SOCKS5 proxy CONNECT failed with status {:#04x}",
            header[1]
        ));
    }
    let address_bytes = match header[3] {
        0x01 => 4,
        0x04 => 16,
        0x03 => {
            let mut length = [0_u8; 1];
            stream
                .read_exact(&mut length)
                .await
                .map_err(|error| format!("failed to read SOCKS5 address length: {error}"))?;
            usize::from(length[0])
        }
        kind => {
            return Err(format!(
                "SOCKS5 proxy returned invalid address type {kind:#04x}"
            ));
        }
    };
    let mut remainder = vec![0_u8; address_bytes + 2];
    stream
        .read_exact(&mut remainder)
        .await
        .map_err(|error| format!("failed to read SOCKS5 bound address: {error}"))?;
    Ok(())
}

fn authority(host: &str, port: u16) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn decode_userinfo(value: &str) -> String {
    percent_decode_str(value).decode_utf8_lossy().into_owned()
}

fn bypasses_proxy(rules: &str, target_host: &str, target_port: u16) -> bool {
    let target_host = target_host.trim_matches(['[', ']']).to_ascii_lowercase();
    rules.split(',').any(|rule| {
        let mut rule = rule.trim().to_ascii_lowercase();
        if rule.is_empty() {
            return false;
        }
        if rule == "*" {
            return true;
        }
        if let Some((host, port)) = rule.rsplit_once(':')
            && port.parse::<u16>().is_ok()
        {
            if port.parse::<u16>().ok() != Some(target_port) {
                return false;
            }
            rule = host.to_owned();
        }
        let rule = rule.trim_start_matches('.');
        target_host == rule || target_host.ends_with(&format!(".{rule}"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cccc_session_node::SystemProxy;

    fn route(values: &[(&str, &str)], system: SystemProxy) -> String {
        let value = |key: &str| {
            values
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| (*value).to_owned())
        };
        match Route::select(value, "192.0.2.9", 443, || system) {
            Route::Direct => "direct".into(),
            Route::Proxy(proxy) => proxy.label(),
            Route::Unavailable => "unavailable".into(),
        }
    }

    fn system(url: &str) -> SystemProxy {
        SystemProxy::Proxy(Url::parse(url).expect("proxy URL"))
    }

    #[test]
    fn the_environment_wins_over_the_system_proxy_and_neither_falls_back_to_direct() {
        let used = || system("http://127.0.0.1:6152");
        assert_eq!(route(&[], used()), "http://127.0.0.1:6152");
        assert_eq!(
            route(&[], system("socks5://127.0.0.1:1086")),
            "socks5://127.0.0.1:1086"
        );
        assert_eq!(route(&[], SystemProxy::Direct), "direct");
        assert_eq!(route(&[], SystemProxy::Unavailable), "unavailable");
        assert_eq!(
            route(&[("ALL_PROXY", "socks5://proxy.invalid:1080")], used()),
            "socks5://proxy.invalid:1080"
        );
        assert_eq!(
            route(&[("HTTPS_PROXY", "ftp://proxy.invalid")], used()),
            "unavailable"
        );
        assert_eq!(route(&[("HTTPS_PROXY", "")], used()), "direct");
        for http in ["", "http://plain.invalid:80"] {
            assert_eq!(
                route(&[("http_proxy", http)], used()),
                "http://127.0.0.1:6152"
            );
        }
        assert_eq!(route(&[("NO_PROXY", "192.0.2.9")], used()), "direct");
        assert_eq!(
            route(&[("NO_PROXY", "other.invalid")], used()),
            "http://127.0.0.1:6152"
        );
    }

    #[tokio::test]
    async fn an_authenticated_socks5_proxy_opens_the_tunnel() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("proxy");
        let port = listener.local_addr().expect("address").port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let mut greeting = [0; 4];
            stream.read_exact(&mut greeting).await.expect("greeting");
            assert_eq!(greeting, [5, 2, 0, 2]);
            stream.write_all(&[5, 2]).await.expect("method");
            let mut login = [0; 7];
            stream.read_exact(&mut login).await.expect("login");
            assert_eq!(&login, b"\x01\x02me\x02pw");
            stream.write_all(&[1, 0]).await.expect("accepted");
            let mut request = [0; 10];
            stream.read_exact(&mut request).await.expect("request");
            assert_eq!(request, [5, 1, 0, 1, 192, 0, 2, 9, 1, 187]);
            stream
                .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0, b'k'])
                .await
                .expect("reply");
        });
        let proxy = ProxyConfig::from_url(
            &Url::parse(&format!("socks5://me:pw@127.0.0.1:{port}")).expect("URL"),
            "test",
        )
        .expect("proxy");
        let mut stream = proxy.open_tunnel("192.0.2.9", 443).await.expect("tunnel");
        assert_eq!(stream.read_u8().await.expect("payload"), b'k');
        server.await.expect("proxy task");
    }

    #[tokio::test]
    async fn ipv6_works_for_the_proxy_and_for_the_destination() {
        let Ok(listener) = tokio::net::TcpListener::bind("[::1]:0").await else {
            return; // This computer has no IPv6 loopback.
        };
        let port = listener.local_addr().expect("address").port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let request = read_http_header(&mut stream).await.expect("request");
            stream
                .write_all(b"HTTP/1.1 200 OK\r\n\r\n")
                .await
                .expect("reply");
            request
        });
        let url = format!("http://[::1]:{port}");
        let proxy = ProxyConfig::from_url(&Url::parse(&url).expect("URL"), "test").expect("proxy");
        assert_eq!(proxy.label(), url);
        proxy.open_tunnel("2001:db8::1", 443).await.expect("tunnel");
        assert!(
            server
                .await
                .expect("proxy task")
                .starts_with("CONNECT [2001:db8::1]:443 HTTP/1.1\r\nHost: [2001:db8::1]:443\r\n")
        );
    }
}
