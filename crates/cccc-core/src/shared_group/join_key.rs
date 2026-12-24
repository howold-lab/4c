//! Join keys (§5): `cccc-group:` plus base64url JSON. The owner keeps only a
//! digest of the secret; the key itself is shared through a trusted channel.
use super::{sha256_hex, store::KeyRecord};
use crate::instance_identity::InstanceIdentity;
use aws_lc_rs::hkdf::{HKDF_SHA256, Salt};
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use std::io;
use std::net::SocketAddr;

pub const PREFIX: &str = "cccc-group:";
const MAX_ENCODED: usize = 4096;
pub const NEVER: &str = "never";
pub const MAX_ADDRESSES: usize = 16;
pub const MAX_RELAYS: usize = 2;

/// Direct invitations support LAN and same-machine replicas, never wildcard,
/// multicast, link-local, or zero-port destinations.
pub fn direct_address(raw: &str) -> Option<SocketAddr> {
    let addr: SocketAddr = raw.parse().ok()?;
    let ip = addr.ip();
    (addr.port() != 0 && (ip.is_loopback() || crate::local_network::is_shareable(ip)))
        .then_some(addr)
}

/// A relay has an origin only. The local relay fixture also uses loopback HTTP.
pub fn relay_address(raw: &str) -> Option<String> {
    if raw.len() > 512 || raw.bytes().any(|b| b.is_ascii_control() || b == b'\\') {
        return None;
    }
    let normalized = crate::session_nodes::normalize_relay_url(raw).ok()?;
    let url = url::Url::parse(&normalized).ok()?;
    match url.host()? {
        url::Host::Ipv4(ip)
            if !ip.is_loopback() && !crate::local_network::is_shareable(ip.into()) =>
        {
            None
        }
        url::Host::Ipv6(ip)
            if !ip.is_loopback() && !crate::local_network::is_shareable(ip.into()) =>
        {
            None
        }
        _ if raw.trim_end_matches('/') == normalized.trim_end_matches('/') => Some(normalized),
        _ => None,
    }
}

pub fn validate_group_id(group_id: &str) -> io::Result<()> {
    crate::group::validate_group_id(group_id)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid shared Group ID"))
}

/// Where the owner can be dialed: direct `ip:port` addresses and relay URLs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerAddr {
    #[serde(default)]
    pub addresses: Vec<String>,
    #[serde(default)]
    pub relays: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JoinKey {
    pub v: u8,
    pub group_id: String,
    pub owner_key: String,
    pub owner_addr: OwnerAddr,
    pub key_id: String,
    pub secret: String,
    /// RFC 3339, or `never`.
    pub expires_at: String,
    #[serde(default)]
    pub max_uses: Option<u32>,
}

impl KeyRecord {
    /// Rebuild the original encoded invitation without storing a bearer secret.
    /// All inputs except the instance seed are stable public fields. In
    /// particular, address discovery and use counts must not affect a copy.
    fn derive_key(&self, group_id: &str, identity: &InstanceIdentity) -> io::Result<JoinKey> {
        let owner_addr = self.copy_addr_v1.clone().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "legacy invitation requires a reset",
            )
        })?;
        let context = serde_json::to_vec(&(
            group_id,
            &self.key_id,
            &owner_addr,
            &self.expires_at,
            self.max_uses,
        ))
        .map_err(io::Error::other)?;
        let mut secret = [0u8; 32];
        Salt::new(HKDF_SHA256, b"cccc/shared-group/invitation/v1")
            .extract(&identity.secret_seed())
            .expand(&[&context], HKDF_SHA256)
            .and_then(|key| key.fill(&mut secret))
            .map_err(|_| io::Error::other("could not derive invitation"))?;
        Ok(JoinKey {
            v: 1,
            group_id: group_id.into(),
            owner_key: identity.public_key_b64.clone(),
            owner_addr,
            key_id: self.key_id.clone(),
            secret: URL_SAFE_NO_PAD.encode(secret),
            expires_at: self.expires_at.clone(),
            max_uses: self.max_uses,
        })
    }

    pub fn issue(
        group_id: &str,
        identity: &InstanceIdentity,
        addr: OwnerAddr,
        expires_at: String,
        max_uses: Option<u32>,
    ) -> io::Result<(Self, JoinKey)> {
        let mut record = Self {
            key_id: format!("sgk-{}", uuid::Uuid::new_v4().simple()),
            secret_digest: String::new(),
            copy_addr_v1: Some(addr),
            expires_at,
            max_uses,
            used_by: Vec::new(),
            revoked: false,
            created_at: cccc_contracts::utc_now(),
        };
        let key = record.derive_key(group_id, identity)?;
        record.secret_digest = key.secret_digest();
        Ok((record, key))
    }

    pub fn copy_key(&self, group_id: &str, identity: &InstanceIdentity) -> io::Result<JoinKey> {
        if self.copy_status(chrono::Utc::now()) != "ready" {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "invitation unavailable",
            ));
        }
        let key = self.derive_key(group_id, identity)?;
        if key.secret_digest() != self.secret_digest {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invitation does not match the owner record",
            ));
        }
        Ok(key)
    }
}

pub fn expiry(at: Option<chrono::DateTime<chrono::Utc>>) -> String {
    at.map_or_else(
        || NEVER.into(),
        |at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    )
}

impl JoinKey {
    #[must_use]
    pub fn create(
        group_id: &str,
        owner_key: &str,
        owner_addr: OwnerAddr,
        expires_at: Option<chrono::DateTime<chrono::Utc>>,
        max_uses: Option<u32>,
    ) -> Self {
        let mut secret = [0u8; 32];
        SystemRandom::new()
            .fill(&mut secret)
            .expect("system random source unavailable");
        Self {
            v: 1,
            group_id: group_id.into(),
            owner_key: owner_key.into(),
            owner_addr,
            key_id: format!("sgk-{}", uuid::Uuid::new_v4().simple()),
            secret: URL_SAFE_NO_PAD.encode(secret),
            expires_at: expiry(expires_at),
            max_uses,
        }
    }

    #[must_use]
    pub fn encode(&self) -> String {
        let json = serde_json::to_vec(self).expect("a join key always serializes");
        format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(json))
    }

    pub fn decode(text: &str) -> io::Result<Self> {
        let invalid = |reason: &str| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("not a shared Group key: {reason}"),
            )
        };
        let text = text.trim();
        if text.len() > MAX_ENCODED {
            return Err(invalid("too long"));
        }
        let body = text
            .strip_prefix(PREFIX)
            .ok_or_else(|| invalid("it must start with cccc-group:"))?;
        let json = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|_| invalid("damaged encoding"))?;
        let key: Self = serde_json::from_slice(&json).map_err(|_| invalid("damaged content"))?;
        if key.v != 1 {
            return Err(invalid("made by a newer CCCC; upgrade to join"));
        }
        validate_group_id(&key.group_id)?;
        if key.owner_addr.addresses.len() > MAX_ADDRESSES
            || key.owner_addr.relays.len() > MAX_RELAYS
            || key
                .owner_addr
                .addresses
                .iter()
                .any(|a| direct_address(a).is_none())
            || key
                .owner_addr
                .relays
                .iter()
                .any(|a| relay_address(a).is_none())
        {
            return Err(invalid("invalid owner address"));
        }
        if key.expires_at != NEVER && chrono::DateTime::parse_from_rfc3339(&key.expires_at).is_err()
        {
            return Err(invalid("bad expiry"));
        }
        Ok(key)
    }

    #[must_use]
    pub fn secret_digest(&self) -> String {
        sha256_hex(self.secret.as_bytes())
    }

    #[must_use]
    pub fn expired(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        expired(&self.expires_at, now)
    }
}

#[must_use]
pub fn expired(expires_at: &str, now: chrono::DateTime<chrono::Utc>) -> bool {
    expires_at != NEVER
        && chrono::DateTime::parse_from_rfc3339(expires_at).map_or(true, |at| at <= now)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_requires_a_group_id_and_dialable_routes() {
        let mut key = JoinKey::create("g_join", "owner", OwnerAddr::default(), None, None);
        for id in [
            "",
            ".",
            "g_a",
            "not_a_group",
            "g_a/b",
            "g_a\\b",
            "g_..",
            "g_abc.json",
        ] {
            key.group_id = id.into();
            assert!(JoinKey::decode(&key.encode()).is_err(), "{id}");
        }
        key.group_id = "g_join".into();
        for addr in [
            "0.0.0.0:80",
            "10.0.0.1:0",
            "[::]:443",
            "224.0.0.1:9",
            "169.254.1.2:443",
            "https://relay.example/",
        ] {
            key.owner_addr.addresses = vec![addr.into()];
            assert!(JoinKey::decode(&key.encode()).is_err(), "{addr}");
        }
        key.owner_addr.addresses = vec!["192.168.1.1:443".into(), "127.0.0.1:5000".into()];
        for relay in [
            "http://example.org/",
            "https://relay.example/ui",
            "https://relay.example/?q=1",
            "https://[::]/",
        ] {
            key.owner_addr.relays = vec![relay.into()];
            assert!(JoinKey::decode(&key.encode()).is_err(), "{relay}");
        }
        key.owner_addr.relays = vec!["https://relay.example/".into()];
        assert_eq!(JoinKey::decode(&key.encode()).expect("LAN plus relay"), key);
    }
}
