//! Shared Group replication between member instances (CCCC_SHARED_GROUP_V1 §3, §5, §8).
//!
//! The QUIC/iroh endpoint lives outside this crate and is registered by the `cccc`
//! binary, like the Connect LAN endpoint. This module owns the policy: who may
//! ask for what, the join handshake on the owner, and the pull-based sync loop.
//! Every replica pulls what it lacks from each member it can reach; a sync
//! request also tells the receiver to pull back, so new events spread quickly.
use cccc_contracts::Event;
use cccc_core::instance_identity::InstanceIdentity;
use cccc_core::shared_group::import::{ImportOutcome, eligible_for_delivery, export, import_with};
use cccc_core::shared_group::join_key::{
    JoinKey, MAX_ADDRESSES, MAX_RELAYS, OwnerAddr, direct_address, relay_address, validate_group_id,
};
use cccc_core::shared_group::store::KeyRecord;
use cccc_core::shared_group::{Roster, RosterError, SharedGroupStore, VersionVector, missing};
use cccc_core::{GroupStore, HomeLayout, fs::read_json, fs::write_secret_json};
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

mod attachments;
mod conflicts;
pub(crate) mod presence;
mod workspace;

pub use attachments::fetch_attachment;
pub use workspace::{
    add_folder, compare_conflict, continue_draft, decide_deletions, folder_change, folder_history,
    folder_restore, folder_status, has_agent_folder, has_folder, members_to_update,
    open_agent_folder, ready as folder_ready, resolve_conflict, start_folder, waiting_decisions,
};

#[cfg(test)]
#[path = "shared_group_net_tests.rs"]
mod tests;

pub const MAX_FRAME: usize = 14 * 1024 * 1024;
pub(crate) const MAX_ATTACHMENT_BYTES: usize = 14 * 1024 * 1024;
const ROUND: Duration = Duration::from_secs(3);
const FETCH_BATCH: usize = 512;

/// Inbound requests, one per QUIC stream, from an authenticated peer key.
pub trait SharedGroupInbound: Send + Sync + 'static {
    fn handle(
        &self,
        peer_key: [u8; 32],
        paths: Vec<String>,
        request: Vec<u8>,
    ) -> BoxFuture<'static, Result<Vec<u8>, String>>;
}

/// The QUIC endpoint. Every method runs on the daemon runtime.
pub trait SharedGroupHost: Send + Sync + 'static {
    /// Bind with the instance key on `port` (0 picks one); returns the bound port.
    fn start(
        &self,
        home: HomeLayout,
        seed: [u8; 32],
        port: u16,
        inbound: Arc<dyn SharedGroupInbound>,
    ) -> BoxFuture<'static, anyhow::Result<u16>>;
    fn stop(&self, home: HomeLayout) -> BoxFuture<'static, ()>;
    /// One request on a fresh stream to the pinned key at the given direct
    /// addresses, or through the given relays (§12) when no direct path works.
    fn send(
        &self,
        home: HomeLayout,
        peer_key: [u8; 32],
        addresses: Vec<SocketAddr>,
        relays: Vec<String>,
        request: Vec<u8>,
    ) -> BoxFuture<'static, Result<Vec<u8>, String>>;
    /// The relays this endpoint may choose its home relay from, each with the
    /// auth token to present there, if any (§12).
    fn set_relays(&self, _home: HomeLayout, _relays: Vec<RelayRoute>) -> BoxFuture<'static, ()> {
        Box::pin(async {})
    }
    /// The relay this endpoint is reachable through now, to advertise (§12).
    fn home_relay(&self, _home: HomeLayout) -> BoxFuture<'static, Option<String>> {
        Box::pin(async { None })
    }
}

/// A relay this instance's endpoint uses (§12), and the auth token it presents
/// there: only a joiner presents one, its join key, at the owner's relay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayRoute {
    pub url: String,
    pub token: Option<String>,
}

/// Most relays one endpoint chooses its home relay from.
const MAX_HOME_CANDIDATES: usize = 8;

/// A member-hosted relay URL in its normal form, or `None` for anything else.
/// Relay URLs travel in the same `addresses` lists as `ip:port` entries; a
/// replica that predates relays keeps only the entries that parse as sockets.
fn relay_url(raw: &str) -> Option<String> {
    relay_address(raw)
}

/// This instance's own relay, while it hosts one (§12).
pub fn own_relay(home: &HomeLayout) -> Option<String> {
    cccc_core::session_nodes::relay_status(home)
        .ok()
        .filter(|status| status.effective)
        .and_then(|status| status.public_url)
}

/// What this instance advertises to other members: its direct addresses, then
/// the relay it is reachable through.
async fn advertised(home: &HomeLayout) -> Vec<String> {
    let mut list = local_addresses(home);
    let relay = match host() {
        Some(host) => host.home_relay(home.clone()).await,
        None => None,
    };
    list.extend(relay.or_else(|| own_relay(home)));
    list
}

/// Choose the relays this endpoint takes its home relay from (§12). A member
/// that hosts a relay is reachable through its own; any other member, through
/// the relays other members advertise. A pending join adds the owner's relays
/// with the join key as the token, since the joiner is in no roster yet.
async fn use_relays(home: &HomeLayout) {
    let Some(host) = host() else { return };
    let mut routes: Vec<RelayRoute> = Vec::new();
    let mut add = |url: String, token: Option<String>| {
        if let Some(existing) = routes.iter_mut().find(|route| route.url == url) {
            if token.is_some() {
                existing.token = token;
            }
        } else if routes.len() < MAX_HOME_CANDIDATES {
            routes.push(RelayRoute { url, token });
        }
    };
    for pending in joining(home).into_iter().filter(|pending| !pending.refused) {
        let key = &pending.key;
        let token =
            cccc_core::shared_group::relay_join_token(&key.group_id, &key.key_id, &key.secret);
        for url in key
            .owner_addr
            .relays
            .iter()
            .filter_map(|raw| relay_url(raw))
        {
            add(url, Some(token.clone()));
        }
    }
    if let Some(own) = own_relay(home) {
        add(own, None);
    } else {
        for group_id in SharedGroupStore::list(home).unwrap_or_default() {
            for list in load_peers(home, &group_id).addresses.values() {
                for url in list.iter().filter_map(|raw| relay_url(raw)) {
                    add(url, None);
                }
            }
        }
    }
    host.set_relays(home.clone(), routes).await;
}

static HOST: OnceLock<Arc<dyn SharedGroupHost>> = OnceLock::new();

/// Register the endpoint implementation for this process. Later registrations are ignored.
pub fn register(host: Arc<dyn SharedGroupHost>) {
    let _ = HOST.set(host);
}

fn host() -> Option<Arc<dyn SharedGroupHost>> {
    HOST.get().cloned()
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Request {
    // An older replica can acquire the folder binding without another join.
    Folder {
        group_id: String,
    },
    Join {
        group_id: String,
        key_id: String,
        secret: String,
        name: String,
        addresses: Vec<String>,
    },
    Sync {
        group_id: String,
        roster: Roster,
        vv: VersionVector,
        addresses: Vec<String>,
    },
    Compare {
        group_id: String,
        heads: conflicts::Heads,
    },
    Fetch {
        group_id: String,
        author: String,
        from_seq: u64,
        limit: usize,
    },
    /// Read one bounded chunk of a specific signed chat attachment (§14).
    Attachment {
        group_id: String,
        event_id: String,
        seq: u64,
        sha256: String,
        offset: usize,
    },
    /// A member asks the owner to remove it (§15), once the owner holds every
    /// event it wrote, up to `final_seq`.
    Leave {
        group_id: String,
        final_seq: u64,
    },
    Workspace {
        group_id: String,
        ask: workspace::Ask,
    },
    /// What the member's agents do now. Unknown up to version 0.4.85.
    Presence {
        group_id: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Response {
    Folder {
        endpoint: SocketAddr,
    },
    Joined {
        roster: Roster,
        title: String,
        topic: String,
    },
    Synced {
        roster: Roster,
        vv: VersionVector,
        peers: BTreeMap<String, Vec<String>>,
    },
    Events {
        events: Vec<Event>,
    },
    Attachment {
        offset: usize,
        data: String,
    },
    Left {
        roster: Roster,
    },
    Workspace {
        reply: workspace::Reply,
    },
    Presence {
        presence: presence::Presence,
    },
    Refused {
        reason: String,
    },
}

/// Where each member was last seen, by handle. Hints only: the QUIC handshake pins
/// the member's key, so a wrong address fails rather than reaching someone else.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Peers {
    #[serde(default)]
    addresses: BTreeMap<String, Vec<String>>,
    // Authenticated peer key -> verified high water mark for our author.
    // Never forwarded as part of another member's address hints.
    #[serde(default)]
    received: BTreeMap<String, VersionVector>,
}

fn shared_dir(home: &HomeLayout) -> PathBuf {
    home.root().join("state").join("shared_groups")
}

fn peers_path(home: &HomeLayout, group_id: &str) -> PathBuf {
    shared_dir(home).join(group_id).join("peers.json")
}

fn load_peers(home: &HomeLayout, group_id: &str) -> Peers {
    let mut peers = read_json::<Peers>(&peers_path(home, group_id)).unwrap_or_default();
    if let Ok(roster) = SharedGroupStore::new(home, group_id).and_then(|store| store.roster()) {
        peers
            .received
            .retain(|key, _| !roster.dissolved && roster.active().any(|m| m.key == *key));
        peers.addresses.retain(|handle, _| {
            !roster.dissolved && roster.member(handle).is_some_and(|m| m.removed.is_none())
        });
    }
    peers
}

/// Local observations only. No third-party gossip or local ledger position
/// can certify a recipient, and a conflicting author has no safe prefix here.
pub(crate) fn received(
    home: &HomeLayout,
    roster: &Roster,
    state: &cccc_core::shared_group::store::ReplicaState,
    own: &cccc_core::shared_group::RosterMember,
) -> BTreeMap<String, VersionVector> {
    if roster.dissolved || own.removed.is_some() || state.conflicts.contains_key(&own.handle) {
        return BTreeMap::new();
    }
    let peers = load_peers(home, &roster.group_id);
    let last = state.head(&own.handle).seq;
    roster
        .active()
        .filter(|m| m.key != own.key)
        .filter_map(|m| {
            let seq = *peers.received.get(&m.key)?.get(&own.handle)?;
            (seq > 0 && seq <= last).then(|| {
                (
                    m.handle.clone(),
                    VersionVector::from([(own.handle.clone(), seq)]),
                )
            })
        })
        .collect()
}

fn note_peer(home: &HomeLayout, group_id: &str, handle: &str, advertised: &[String]) {
    // Direct addresses first, then at most MAX_RELAYS relay URLs (§12).
    let mut addresses: Vec<String> = advertised
        .iter()
        .filter(|address| direct_address(address).is_some())
        .take(MAX_ADDRESSES)
        .cloned()
        .collect();
    addresses.extend(
        advertised
            .iter()
            .filter_map(|raw| relay_url(raw))
            .take(MAX_RELAYS),
    );
    if addresses.is_empty() {
        return;
    }
    let Ok(store) = SharedGroupStore::new(home, group_id) else {
        return;
    };
    if let Err(error) = store.locked(|| {
        let mut peers = load_peers(home, group_id);
        if peers.addresses.get(handle) != Some(&addresses) {
            peers.addresses.insert(handle.to_owned(), addresses);
            write_secret_json(&peers_path(home, group_id), &peers)?;
        }
        Ok(())
    }) {
        tracing::debug!(%error, "could not save shared Group peer addresses");
    }
}

/// The bound UDP port, while the endpoint runs.
fn bound_port() -> &'static Mutex<BTreeMap<PathBuf, u16>> {
    static PORTS: OnceLock<Mutex<BTreeMap<PathBuf, u16>>> = OnceLock::new();
    PORTS.get_or_init(Default::default)
}

pub fn local_addresses(home: &HomeLayout) -> Vec<String> {
    let port = bound_port()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(home.root())
        .copied();
    port.map(cccc_core::connect_lan::advertised)
        .unwrap_or_default()
}

fn port_path(home: &HomeLayout) -> PathBuf {
    shared_dir(home).join("port.json")
}

fn key_b64(key: [u8; 32]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(key)
}

fn key_bytes(key: &str) -> Option<[u8; 32]> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(key)
        .ok()?
        .try_into()
        .ok()
}

fn refused(reason: impl Into<String>) -> Response {
    Response::Refused {
        reason: reason.into(),
    }
}

/// Answer one request. Runs on a blocking thread: it reads and writes files.
pub(crate) fn answer(home: &HomeLayout, peer_key: [u8; 32], request: Request) -> Response {
    let peer = key_b64(peer_key);
    match request {
        Request::Attachment {
            group_id,
            event_id,
            seq,
            sha256,
            offset,
        } => attachments::serve(home, &peer, &group_id, &event_id, seq, &sha256, offset)
            .unwrap_or_else(|_| refused("attachment unavailable")),
        Request::Workspace { group_id, ask } => workspace::answer(home, peer_key, &group_id, ask),
        Request::Presence { group_id } => presence::serve(home, &peer, &group_id).map_or_else(
            |_| refused("unavailable"),
            |presence| Response::Presence { presence },
        ),
        Request::Folder { group_id } => {
            let endpoint = (|| {
                // Members exchange the folder directly now. The earlier service is gone.
                if has_folder(home, &group_id) {
                    return None;
                }
                let store = SharedGroupStore::new(home, &group_id).ok()?;
                active_member(&store, &peer)?;
                let me = InstanceIdentity::load(home).ok()?;
                if store.roster().ok()?.owner_key != me.public_key_b64 {
                    return None;
                }
                let port: u16 = read_json(
                    &home
                        .root()
                        .join("state/lan_workspace")
                        .join(&group_id)
                        .join("port.json"),
                )
                .ok()?;
                let ip = cccc_core::local_network::detect_lan_ipv4()?;
                Some(SocketAddr::new(ip.into(), port))
            })();
            endpoint.map_or_else(
                || refused("shared folder unavailable"),
                |endpoint| Response::Folder { endpoint },
            )
        }
        Request::Join {
            group_id,
            key_id,
            secret,
            name,
            addresses,
        } => match admit(home, &group_id, &key_id, &secret, &peer, &name) {
            Ok((roster, handle)) => {
                note_peer(home, &group_id, &handle, &addresses);
                let group = SharedGroupStore::new(home, &group_id)
                    .and_then(|s| s.local_id())
                    .and_then(|id| GroupStore::new(home.clone())?.load(&id));
                let (title, topic) = group.map_or_else(
                    |_| (String::new(), String::new()),
                    |group| (group.title, group.topic),
                );
                Response::Joined {
                    roster,
                    title,
                    topic,
                }
            }
            Err(error) => refused(error.to_string()),
        },
        Request::Sync {
            group_id,
            roster,
            vv: their_vv,
            addresses,
        } => {
            let Ok(store) = SharedGroupStore::new(home, &group_id) else {
                return refused("unknown Group");
            };
            let Some(handle) = active_member(&store, &peer) else {
                // A removed member, or any member of a dissolved Group, learns the
                // final roster and nothing else, so its replica turns read-only.
                return match store.roster() {
                    Ok(roster) if roster.member_by_key(&peer).is_some() => Response::Synced {
                        roster,
                        vv: VersionVector::new(),
                        peers: BTreeMap::new(),
                    },
                    _ => refused("not a member of this Group"),
                };
            };
            // A newer roster spreads from whoever has it; only the owner signs one.
            let Ok(current) = store.roster() else {
                return refused("this replica is unavailable");
            };
            let Ok(verified) = merge_roster(&store, &roster) else {
                return refused("invalid roster");
            };
            let mut news = verified.epoch > current.epoch;
            if !verified.active().any(|m| m.key == peer) || verified.dissolved {
                return Response::Synced {
                    roster: verified,
                    vv: VersionVector::new(),
                    peers: BTreeMap::new(),
                };
            }
            note_peer(home, &group_id, &handle, &addresses);
            // The peer is back: pull from it now rather than after its retry wait (§8),
            // but only when it holds something to pull. Waking on every sync would
            // have two idle members wake each other without end.
            note_reach(home, peer_key, true);
            let Ok(state) = store.state() else {
                return refused("this replica is unavailable");
            };
            let ours = state.version_vector();
            news |= wanted(&verified, &ours, &their_vv)
                .iter()
                .any(|(author, from, _)| {
                    // An event held here for the clock (§10) is not news: only
                    // time releases it, and the periodic round retries.
                    !state.conflicts.contains_key(author)
                        && !refused_before(home, &group_id, peer_key, author, *from)
                        && !cccc_core::shared_group::import::is_waiting(
                            home, &group_id, author, *from,
                        )
                });
            if news {
                wake(home);
            }
            Response::Synced {
                roster: verified,
                vv: ours,
                peers: load_peers(home, &group_id).addresses,
            }
        }
        Request::Compare { group_id, heads } => {
            match conflicts::compare(home, &group_id, &peer, &heads) {
                Ok(events) => Response::Events { events },
                Err(error) => refused(error.to_string()),
            }
        }
        Request::Fetch {
            group_id,
            author,
            from_seq,
            limit,
        } => {
            let Ok(store) = SharedGroupStore::new(home, &group_id) else {
                return refused("unknown Group");
            };
            if active_member(&store, &peer).is_none() {
                return refused("not a member of this Group");
            }
            if from_seq == 0
                || limit == 0
                || cccc_core::shared_group::validate_handle(&author).is_err()
            {
                return refused("invalid history range");
            }
            match export(home, &group_id, &author, from_seq, limit.min(FETCH_BATCH)) {
                Ok(events) => {
                    let page = history_page(events, MAX_FRAME);
                    if let Response::Events { events } = &page {
                        if let Some(last) =
                            events.last().and_then(cccc_core::shared_group::SgMeta::of)
                        {
                            clear_history_errors(home, &group_id, &author, from_seq, last.seq);
                        } else if store
                            .state()
                            .is_ok_and(|state| state.head(&author).seq >= from_seq)
                            && store.roster().is_ok_and(|roster| {
                                !cccc_core::shared_group::store::revoked(&roster, &author, from_seq)
                            })
                        {
                            note_history_error(
                                home,
                                &group_id,
                                &author,
                                from_seq,
                                "advertised event missing or failed export validation",
                            );
                        }
                    }
                    page
                }
                Err(error) => refused(error.to_string()),
            }
        }
        Request::Leave {
            group_id,
            final_seq,
        } => match apply_leave(home, &group_id, &peer, final_seq) {
            Ok(Some(roster)) => Response::Left { roster },
            Ok(None) => {
                wake(home);
                refused("the owner is still catching up with this member")
            }
            Err(error) => refused(error.to_string()),
        },
    }
}

// A page of large events may hit the wire byte limit before its count limit.
// Return a contiguous prefix so the next round can resume at the durable head.
fn history_page(mut events: Vec<Event>, max_bytes: usize) -> Response {
    let mut remaining = max_bytes.saturating_sub(32); // JSON envelope and delimiters
    for (index, event) in events.iter().enumerate() {
        let Ok(bytes) = serde_json::to_vec(event) else {
            return refused("invalid history event");
        };
        let Some(left) = remaining.checked_sub(bytes.len() + 1) else {
            if index == 0 {
                return refused("history event exceeds frame limit");
            }
            events.truncate(index);
            break;
        };
        remaining = left;
    }
    Response::Events { events }
}

/// The owner changes its roster (§15): `change` edits it with this replica's
/// state at hand, then the owner signs and saves it and tells the others.
pub fn owner_change(
    home: &HomeLayout,
    group_id: &str,
    change: impl FnOnce(
        &mut Roster,
        &cccc_core::shared_group::store::ReplicaState,
    ) -> Result<(), RosterError>,
) -> io::Result<Roster> {
    let store = SharedGroupStore::new(home, group_id)?;
    let identity = InstanceIdentity::load(home)?;
    let roster = store.locked(|| {
        let mut roster = store.roster()?;
        if roster.owner_key != identity.public_key_b64 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "only the owner changes the members of a shared Group",
            ));
        }
        let before = roster.epoch;
        change(&mut roster, &store.state()?)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        if roster.epoch != before {
            roster.sign(&identity)?;
            store.save_roster(&roster)?;
        }
        Ok(roster)
    })?;
    wake(home);
    Ok(roster)
}

/// The owner removes a leaving member once it holds that member's last event.
/// `None` means not yet: the owner pulls first and the member asks again.
fn apply_leave(
    home: &HomeLayout,
    group_id: &str,
    peer: &str,
    final_seq: u64,
) -> io::Result<Option<Roster>> {
    let store = SharedGroupStore::new(home, group_id)?;
    let roster = store.roster()?;
    let member = roster
        .member_by_key(peer)
        .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "not a member"))?;
    if member.removed.is_some() || roster.dissolved {
        return Ok(Some(roster));
    }
    let handle = member.handle.clone();
    if store.state()?.head(&handle).seq < final_seq || !workspace::may_leave(home, group_id, peer) {
        return Ok(None);
    }
    owner_change(home, group_id, |roster, state| {
        roster.remove(&handle, state.head(&handle).seq)
    })
    .map(Some)
}

fn merge_roster(store: &SharedGroupStore, incoming: &Roster) -> io::Result<Roster> {
    let current = store.roster()?;
    if incoming.group_id != current.group_id || incoming.owner_key != current.owner_key {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "wrong roster"));
    }
    if incoming.epoch <= current.epoch {
        return Ok(current);
    }
    store.locked(|| {
        let current = store.roster()?;
        if incoming.epoch <= current.epoch {
            return Ok(current);
        }
        store.save_roster(incoming)?;
        Ok(incoming.clone())
    })
}

fn active_member(store: &SharedGroupStore, peer: &str) -> Option<String> {
    let roster = store.roster().ok()?;
    roster
        .member_by_key(peer)
        .filter(|member| member.removed.is_none() && !roster.dissolved)
        .map(|member| member.handle.clone())
}

/// The owner admits a joiner (§5): check the key, add the member, sign the roster.
fn admit(
    home: &HomeLayout,
    group_id: &str,
    key_id: &str,
    secret: &str,
    peer: &str,
    name: &str,
) -> io::Result<(Roster, String)> {
    validate_group_id(group_id)?;
    let store = SharedGroupStore::new(home, group_id)?;
    if !store.is_shared() || name.len() > 256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid join request",
        ));
    }
    let identity = InstanceIdentity::load(home)?;
    store.locked(|| {
        let mut roster = store.roster()?;
        if roster.owner_key != identity.public_key_b64 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "only the owner admits members",
            ));
        }
        let mut keys = store.keys()?;
        let record = keys
            .iter_mut()
            .find(|record| record.key_id == key_id)
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::PermissionDenied, "this key is not valid")
            })?;
        let mut checked = record.clone();
        checked
            .admit(secret, peer, chrono::Utc::now())
            .map_err(|refusal| io::Error::new(io::ErrorKind::PermissionDenied, refusal))?;
        let name = name.trim();
        let name = if name.is_empty() { "Member" } else { name };
        let (handle, added) = roster
            .admit_avoiding(peer, name, &known_agent_ids(home, group_id))
            .map_err(|error| io::Error::new(io::ErrorKind::PermissionDenied, error))?;
        if added {
            roster.sign(&identity)?;
            // Reserve this use before publishing membership. If interrupted here,
            // KeyRecord::admit lets only the same key holder finish that use.
            *record = checked;
            store.save_keys(&keys)?;
            store.save_roster(&roster)?;
        }
        Ok((roster, handle))
    })
}

/// Every agent ID this Group has ever known (§6): current local agents, every
/// sealed event's author principal, and every agent card, removed ones included,
/// since the history keeps them and a new replica verifies that history.
fn known_agent_ids(home: &HomeLayout, group_id: &str) -> Vec<String> {
    let Ok(groups) = GroupStore::new(home.clone()) else {
        return Vec::new();
    };
    let Ok(local_id) = SharedGroupStore::new(home, group_id).and_then(|s| s.local_id()) else {
        return Vec::new();
    };
    let mut ids: std::collections::BTreeSet<String> = groups
        .load(&local_id)
        .map(|group| {
            cccc_core::actors::visible(&group)
                .map(|actor| actor.id.clone())
                .collect()
        })
        .unwrap_or_default();
    let events = groups
        .ledger_path(&local_id)
        .and_then(|ledger| cccc_core::ledger::read_all(&ledger))
        .unwrap_or_default();
    for event in events
        .iter()
        .filter(|event| cccc_core::shared_group::SgMeta::of(event).is_some())
    {
        if !event.by.is_empty() && event.by != "system" && !event.by.starts_with("user") {
            ids.insert(event.by.clone());
        }
        if let Some(id) = event
            .data
            .get("actor")
            .and_then(|actor| actor.get("id"))
            .and_then(serde_json::Value::as_str)
        {
            ids.insert(id.to_owned());
        }
    }
    ids.into_iter().collect()
}

/// A key the owner hands out (§5).
pub fn create_key(
    home: &HomeLayout,
    group_id: &str,
    expires_at: Option<chrono::DateTime<chrono::Utc>>,
    max_uses: Option<u32>,
) -> io::Result<JoinKey> {
    let store = SharedGroupStore::new(home, group_id)?;
    let identity = InstanceIdentity::load(home)?;
    let roster = store.roster()?;
    if roster.dissolved || roster.owner_key != identity.public_key_b64 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "only the owner of an active Group creates join keys",
        ));
    }
    let (record, key) = KeyRecord::issue(
        group_id,
        &identity,
        invitation_address(home),
        cccc_core::shared_group::join_key::expiry(expires_at),
        max_uses,
    )?;
    store.locked(|| {
        if store.roster()?.dissolved {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "sharing has stopped",
            ));
        }
        let mut keys = store.keys()?;
        keys.push(record);
        store.save_keys(&keys)
    })?;
    Ok(key)
}

fn invitation_address(home: &HomeLayout) -> OwnerAddr {
    OwnerAddr {
        addresses: local_addresses(home),
        relays: own_relay(home).into_iter().collect(),
    }
}

/// A copy never writes. A confirmed legacy reset replaces exactly one record
/// under the same lock used by admission, revocation and stopping sharing.
pub(crate) fn existing_key(
    home: &HomeLayout,
    store: &SharedGroupStore,
    key_id: &str,
    reset: bool,
) -> io::Result<JoinKey> {
    let identity = InstanceIdentity::load(home)?;
    store.locked(|| {
        let roster = store.roster()?;
        if roster.dissolved || roster.owner_key != identity.public_key_b64 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "only the active owner can copy an invitation",
            ));
        }
        let mut keys = store.keys()?;
        let record = keys
            .iter_mut()
            .find(|entry| entry.key_id == key_id)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "invitation not found"))?;
        if !reset {
            return record.copy_key(store.wire_id(), &identity);
        }
        if record.copy_status(chrono::Utc::now()) != "legacy" {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "only active legacy invitations can be reset",
            ));
        }
        let address = invitation_address(home);
        if address.addresses.is_empty() && address.relays.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::NotConnected,
                "shared Group endpoint unavailable",
            ));
        }
        let (mut replacement, key) = KeyRecord::issue(
            store.wire_id(),
            &identity,
            address,
            record.expires_at.clone(),
            record.max_uses,
        )?;
        replacement.used_by = std::mem::take(&mut record.used_by);
        *record = replacement;
        store.save_keys(&keys)?;
        Ok(key)
    })
}

/// A join waiting for the owner: kept until it succeeds or is refused.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Joining {
    pub key: JoinKey,
    pub name: String,
    /// The project directory on this computer to attach once the replica exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<SocketAddr>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub refused: bool,
}

fn joining_path(home: &HomeLayout, group_id: &str) -> io::Result<PathBuf> {
    validate_group_id(group_id)?;
    Ok(shared_dir(home)
        .join("joining")
        .join(format!("{group_id}.json")))
}

fn check_join_target(home: &HomeLayout, group_id: &str) -> io::Result<()> {
    validate_group_id(group_id)?;
    for path in [
        home.groups_dir().join(group_id),
        shared_dir(home).join(group_id),
    ] {
        match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "this Group already exists on this instance",
                ));
            }
        }
    }
    if cccc_core::registry::Registry::load(home)?
        .groups
        .contains_key(group_id)
    {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "this Group is already registered",
        ));
    }
    Ok(())
}

pub fn begin_join(
    home: &HomeLayout,
    key: JoinKey,
    name: &str,
    directory: Option<String>,
) -> io::Result<()> {
    begin_join_with_folder(home, key, name, directory, None)
}

pub(crate) fn begin_join_with_folder(
    home: &HomeLayout,
    key: JoinKey,
    name: &str,
    directory: Option<String>,
    workspace: Option<SocketAddr>,
) -> io::Result<()> {
    let path = joining_path(home, &key.group_id)?;
    if key_bytes(&key.owner_key).is_none() || name.len() > 256 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid owner key or member name",
        ));
    }
    cccc_core::fs::with_exclusive_lock(&shared_dir(home).join("joining.lock"), || {
        check_join_target(home, &key.group_id)?;
        if let Ok(existing) = read_json::<Joining>(&path)
            && !existing.refused
        {
            return if existing.key == key {
                Ok(())
            } else {
                Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "a join is already pending for this Group",
                ))
            };
        }
        write_secret_json(
            &path,
            &Joining {
                key,
                name: name.to_owned(),
                path: directory,
                workspace,
                error: None,
                refused: false,
            },
        )
    })?;
    wake(home);
    Ok(())
}

pub fn joining(home: &HomeLayout) -> Vec<Joining> {
    let Ok(entries) = std::fs::read_dir(shared_dir(home).join("joining")) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_file() {
                return None;
            }
            let record = read_json::<Joining>(&entry.path()).ok()?;
            (joining_path(home, &record.key.group_id).ok()? == entry.path()).then_some(record)
        })
        .collect()
}

pub(crate) fn cancel_join(home: &HomeLayout, group_id: &str) -> io::Result<()> {
    let path = joining_path(home, group_id)?;
    cccc_core::fs::with_exclusive_lock(&shared_dir(home).join("joining.lock"), || {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    })
}

fn addresses(list: &[String]) -> Vec<SocketAddr> {
    list.iter()
        .filter_map(|address| direct_address(address))
        .take(MAX_ADDRESSES)
        .collect()
}

async fn call(
    home: &HomeLayout,
    peer_key: [u8; 32],
    peer_addresses: &[String],
    request: &Request,
) -> Result<Response, String> {
    let host = host().ok_or("the shared Group endpoint is not available")?;
    let targets = addresses(peer_addresses);
    let relays: Vec<String> = peer_addresses
        .iter()
        .filter_map(|raw| relay_url(raw))
        .take(MAX_RELAYS)
        .collect();
    // The transport may already hold an authenticated inbound connection,
    // including when no observed address is usable for a fresh dial.
    let bytes = serde_json::to_vec(request).map_err(|error| error.to_string())?;
    let reply = tokio::time::timeout(
        PEER_BUDGET,
        host.send(home.clone(), peer_key, targets, relays, bytes),
    )
    .await
    .map_err(|_| "shared Group request timed out".to_owned())??;
    serde_json::from_slice(&reply).map_err(|error| error.to_string())
}

/// Request the workspace address only from the authenticated roster owner.
/// A failed lookup must not interrupt ordinary message replication.
pub async fn folder_endpoint(home: &HomeLayout, group_id: &str) -> Option<SocketAddr> {
    let store = SharedGroupStore::new(home, group_id).ok()?;
    let roster = store.roster().ok()?;
    let owner = roster.owner();
    let peers = load_peers(home, group_id);
    let direct: Vec<_> = peers
        .addresses
        .get(&owner.handle)?
        .iter()
        .filter(|a| direct_address(a).is_some())
        .cloned()
        .collect();
    let request = Request::Folder {
        group_id: group_id.to_owned(),
    };
    match call(home, key_bytes(&owner.key)?, &direct, &request)
        .await
        .ok()?
    {
        Response::Folder { endpoint } => Some(endpoint),
        _ => None,
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(io::Error::other)?
}

/// Finish a pending join: dial the owner, then create the local replica.
async fn complete_join(home: &HomeLayout, pending: Joining) {
    let key = pending.key.clone();
    let Some(owner) = key_bytes(&key.owner_key) else {
        return;
    };
    let request = Request::Join {
        group_id: key.group_id.clone(),
        key_id: key.key_id.clone(),
        secret: key.secret.clone(),
        name: pending.name.clone(),
        addresses: advertised(home).await,
    };
    let owner_route: Vec<String> = key
        .owner_addr
        .addresses
        .iter()
        .chain(&key.owner_addr.relays)
        .cloned()
        .collect();
    let outcome = call(home, owner, &owner_route, &request).await;
    let home = home.clone();
    let result = blocking(move || {
        cccc_core::fs::with_exclusive_lock(&shared_dir(&home).join("joining.lock"), || {
            let path = joining_path(&home, &key.group_id)?;
            // Do not resurrect a cancelled join or overwrite a replacement invitation.
            if !read_json::<Joining>(&path)
                .is_ok_and(|current| !current.refused && current.key == key)
            {
                return Ok(());
            }
            match outcome {
                Ok(Response::Joined {
                    roster,
                    title,
                    topic,
                }) => {
                    if let Err(error) = create_replica(&home, &key, &roster, &title, &topic) {
                        if error.kind() != io::ErrorKind::AlreadyExists {
                            return Err(error);
                        }
                        std::fs::remove_file(path)?;
                        return Ok(());
                    }
                    if let Some(endpoint) = pending.workspace {
                        let parent =
                            pending.path.as_ref().map(PathBuf::from).unwrap_or_else(|| {
                                home.root().join("workspaces").join(&key.group_id)
                            });
                        std::fs::create_dir_all(&parent)?;
                        let destination = parent.canonicalize()?.join("project");
                        let state = home.root().join("state/lan_workspace").join(&key.group_id);
                        write_secret_json(
                            &state.join("binding.json"),
                            &serde_json::json!({"endpoint":endpoint,"path":destination}),
                        )?;
                    } else if let Some(dir) = &pending.path {
                        attach_directory(&home, &key.group_id, dir);
                    }
                    std::fs::remove_file(path)?;
                    wake(&home);
                    Ok(())
                }
                Ok(Response::Refused { reason }) => {
                    let mut record = pending;
                    record.error = Some(reason.replace(&record.key.secret, "[redacted]"));
                    record.key.secret.clear();
                    record.refused = true;
                    write_secret_json(&path, &record)
                }
                Ok(_) => Ok(()),
                Err(error) => {
                    let mut record = pending;
                    record.error = Some(error);
                    write_secret_json(&path, &record)
                }
            }
        })
    })
    .await;
    if let Err(error) = result {
        tracing::warn!(%error, "could not finish joining a shared Group");
    }
}

/// Attach the directory chosen at join (§5 step 5). Best effort: the Group exists
/// either way, and the member can attach one later.
fn attach_directory(home: &HomeLayout, group_id: &str, dir: &str) {
    let attached = cccc_core::scope::detect(std::path::Path::new(dir)).and_then(|scope| {
        let store = GroupStore::new(home.clone())?;
        cccc_core::group_scope::attach(&store, group_id, scope)
    });
    if let Err(error) = attached {
        tracing::warn!(%error, group_id, "could not attach the directory chosen at join");
    }
}

fn create_replica(
    home: &HomeLayout,
    key: &JoinKey,
    roster: &Roster,
    title: &str,
    topic: &str,
) -> io::Result<()> {
    check_join_target(home, &key.group_id)?;
    roster
        .verify()
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if roster.group_id != key.group_id || roster.owner_key != key.owner_key {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the owner answered for another Group",
        ));
    }
    let identity = InstanceIdentity::load_or_create(home)?;
    if roster.member_by_key(&identity.public_key_b64).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the owner did not admit this instance",
        ));
    }
    let groups = GroupStore::new(home.clone())?;
    let now = cccc_contracts::utc_now();
    groups.import(cccc_core::GroupDoc {
        v: 1,
        group_id: key.group_id.clone(),
        generation: String::new(),
        title: if title.is_empty() {
            "Shared Group".into()
        } else {
            title.into()
        },
        topic: topic.into(),
        created_at: now.clone(),
        updated_at: now,
        running: false,
        state: cccc_contracts::GroupState::Active,
        active_scope_key: String::new(),
        scopes: Vec::new(),
        actors: Vec::new(),
        automation: serde_json::Map::new(),
        extra: serde_json::Map::new(),
    })?;
    let store = SharedGroupStore::new(home, &key.group_id)?;
    // The first roster publication also mirrors the join boundary into the Group.
    let mut state = store.state()?;
    state.joined_ms = u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0);
    store.save_state(&state)?;
    store.save_roster(roster)?;
    let owner_route: Vec<String> = key
        .owner_addr
        .addresses
        .iter()
        .chain(&key.owner_addr.relays)
        .cloned()
        .collect();
    note_peer(home, &key.group_id, &roster.owner().handle, &owner_route);
    Ok(())
}

/// A peer advertises hints, never the loop bounds. Only roster authors can be
/// missing, and a removed author's tail is not available for replication.
fn wanted(
    roster: &Roster,
    ours: &VersionVector,
    remote: &VersionVector,
) -> Vec<(String, u64, u64)> {
    let mut theirs = VersionVector::new();
    for member in &roster.members {
        if let Some(&seq) = remote.get(&member.handle) {
            let last = member
                .removed
                .as_ref()
                .map_or(seq, |end| seq.min(end.final_seq));
            theirs.insert(member.handle.clone(), last);
        }
    }
    missing(ours, &theirs)
}

const PEER_BUDGET: Duration = Duration::from_secs(10);
const MAX_FETCHES: usize = 8;
type PeerId = (PathBuf, String, [u8; 32]);

fn cursors() -> &'static Mutex<BTreeMap<PeerId, String>> {
    static CURSORS: OnceLock<Mutex<BTreeMap<PeerId, String>>> = OnceLock::new();
    CURSORS.get_or_init(Default::default)
}

/// Start after the last attempted author, including if that fetch timed out.
fn rotate_authors(work: &mut [(String, u64, u64)], after: &str) {
    let offset = work.partition_point(|(author, _, _)| author.as_str() <= after);
    work.rotate_left(offset);
}

fn validate_batch(
    events: &[Event],
    group_id: &str,
    author: &str,
    from: u64,
    last: u64,
    limit: usize,
) -> Result<(), (u64, &'static str)> {
    if events.is_empty() {
        return Err((from, "peer returned no events for advertised history"));
    }
    if events.len() > limit {
        return Err((from, "history page exceeds requested size"));
    }
    for (index, event) in events.iter().enumerate() {
        let expected = from
            .checked_add(index as u64)
            .ok_or((last, "history sequence overflow"))?;
        let Some(meta) = cccc_core::shared_group::SgMeta::of(event) else {
            return Err((expected, "missing shared history metadata"));
        };
        if event.group_id != group_id || meta.author != author {
            return Err((expected, "history group or author mismatch"));
        }
        if meta.seq != expected || meta.seq > last {
            return Err((expected, "missing or out-of-order history event"));
        }
    }
    Ok(())
}

/// Deliver the accepted prefix even if a later event has to wait or fails.
fn import_page(
    home: &HomeLayout,
    group_id: &str,
    peer_key: [u8; 32],
    author: &str,
    events: &[Event],
) -> io::Result<(u64, bool)> {
    let store = SharedGroupStore::new(home, group_id)?;
    let before = store.state()?;
    let mut fresh = Vec::new();
    let mut failure = None;
    for event in events {
        match import_with(home, group_id, event, &mut |local| {
            if eligible_for_delivery(local, before.joined_ms) {
                fresh.push(local.clone());
            }
        }) {
            Ok(ImportOutcome::Rejected(reason)) => {
                let seq = cccc_core::shared_group::SgMeta::of(event)
                    .expect("validated batch")
                    .seq;
                note_rejection(home, group_id, peer_key, author, seq, &reason.to_string());
                break;
            }
            Ok(ImportOutcome::Waiting) => break,
            Ok(_) => {}
            Err(error) => {
                if error.kind() != io::ErrorKind::WouldBlock
                    && let Some(meta) = cccc_core::shared_group::SgMeta::of(event)
                {
                    note_history_error(
                        home,
                        group_id,
                        author,
                        meta.seq,
                        "failed to store shared history",
                    );
                }
                failure = Some(error);
                break;
            }
        }
    }
    deliver(home, group_id, &fresh);
    if let Some(error) = failure {
        return Err(error);
    }
    let head = store.state()?.head(author).seq;
    clear_history_errors(home, group_id, author, 1, head);
    Ok((head, head > before.head(author).seq))
}

/// Sync only advertises a sequence. Read the corresponding signed event back
/// from this peer's ledger before counting the contiguous prefix as received.
/// Fetch also works on replicas predating device delivery indicators.
async fn confirm_received(
    home: &HomeLayout,
    group_id: &str,
    peer: [u8; 32],
    addresses: &[String],
    author: String,
    seq: u64,
    head: cccc_core::shared_group::chain::ChainHead,
) {
    let request = Request::Fetch {
        group_id: group_id.to_owned(),
        author: author.clone(),
        from_seq: seq,
        limit: 1,
    };
    let Ok(Response::Events { events }) = call(home, peer, addresses, &request).await else {
        return;
    };
    if validate_batch(&events, group_id, &author, seq, seq, 1).is_err() {
        return;
    }
    let (home, group_id) = (home.clone(), group_id.to_owned());
    let result = blocking(move || {
        let matches = if seq == head.seq {
            cccc_core::shared_group::event_hash(&events[0]) == head.hash
        } else {
            export(&home, &group_id, &author, seq, 1)? == events
        };
        if !matches {
            return Ok(());
        }
        let store = SharedGroupStore::new(&home, &group_id)?;
        let key = key_b64(peer);
        store.locked(|| {
            if active_member(&store, &key).is_none() {
                return Ok(());
            }
            let mut peers = load_peers(&home, &group_id);
            let last = peers
                .received
                .entry(key)
                .or_default()
                .entry(author)
                .or_default();
            if seq > *last {
                *last = seq;
                write_secret_json(&peers_path(&home, &group_id), &peers)?;
            }
            Ok(())
        })
    })
    .await;
    if let Err(error) = result {
        tracing::debug!(%error, "could not record shared Group delivery");
    }
}

/// Sync with one member: one bounded pass, resumed from durable heads on the next round.
async fn sync_member(
    home: &HomeLayout,
    group_id: &str,
    peer_key: [u8; 32],
    peer_addresses: Vec<String>,
    confirmed: u64,
) -> bool {
    let deadline = tokio::time::Instant::now() + PEER_BUDGET;
    let snapshot = {
        let (home, group_id) = (home.clone(), group_id.to_owned());
        blocking(move || {
            let store = SharedGroupStore::new(&home, &group_id)?;
            Ok((store.roster()?, store.state()?.version_vector()))
        })
        .await
    };
    let Ok((roster, vv)) = snapshot else {
        return true;
    };
    let request = Request::Sync {
        group_id: group_id.to_owned(),
        roster,
        vv,
        addresses: advertised(home).await,
    };
    let Ok(Response::Synced {
        roster: theirs,
        vv: their_vv,
        peers,
    }) = call(home, peer_key, &peer_addresses, &request).await
    else {
        return false;
    };
    let snapshot = {
        let (home, group_id) = (home.clone(), group_id.to_owned());
        blocking(move || {
            let store = SharedGroupStore::new(&home, &group_id)?;
            let roster = merge_roster(&store, &theirs)?;
            let own = InstanceIdentity::load(&home)?;
            if store.read_only(&roster, roster.member_by_key(&own.public_key_b64))
                || !roster.active().any(|m| m.key == key_b64(peer_key))
            {
                return Ok((Vec::new(), None, None));
            }
            // Third-party hints only bootstrap discovery via the owner. A
            // directly authenticated peer always replaces an older hint.
            if roster.owner_key == key_b64(peer_key) {
                let known = load_peers(&home, &group_id);
                for member in roster
                    .active()
                    .filter(|m| m.key != own.public_key_b64 && m.key != roster.owner_key)
                {
                    if !known.addresses.contains_key(&member.handle)
                        && let Some(addrs) = peers.get(&member.handle)
                    {
                        note_peer(&home, &group_id, &member.handle, addrs);
                    }
                }
            }
            let state = store.state()?;
            let mut work = wanted(&roster, &state.version_vector(), &their_vv);
            work.retain(|(author, from, _)| {
                !state.conflicts.contains_key(author)
                    && roster
                        .member(author)
                        .is_some_and(|member| member.key != own.public_key_b64)
                    && !refused_before(&home, &group_id, peer_key, author, *from)
            });
            let audit = if work.is_empty() && roster.owner_key == own.public_key_b64 {
                conflicts::request(&home, &roster, peer_key, &state)
            } else {
                None
            };
            let confirmation = roster.member_by_key(&own.public_key_b64).and_then(|me| {
                let seq = *their_vv.get(&me.handle)?;
                let head = state.head(&me.handle);
                if seq == 0 || seq > head.seq || state.conflicts.contains_key(&me.handle) {
                    return None;
                }
                (seq > confirmed).then(|| (me.handle.clone(), seq, head))
            });
            Ok((work, audit, confirmation))
        })
        .await
    };
    let Ok((mut work, audit, confirmation)) = snapshot else {
        return false;
    };
    if let Some(request) = audit {
        let _ = tokio::time::timeout_at(
            deadline,
            conflicts::check(home, group_id, peer_key, &peer_addresses, request),
        )
        .await;
    }
    let peer = (home.root().to_path_buf(), group_id.to_owned(), peer_key);
    if let Some(after) = cursors()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&peer)
    {
        rotate_authors(&mut work, after);
    }
    let limit = FETCH_BATCH / work.len().clamp(1, MAX_FETCHES);
    for (author, from_seq, last) in work.into_iter().take(MAX_FETCHES) {
        if tokio::time::Instant::now() >= deadline {
            break;
        }
        cursors()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(peer.clone(), author.clone());
        // Newer writes may already exist on the sender. Request only the
        // range advertised by this sync, not a moving tail.
        let limit = limit.min(usize::try_from(last - from_seq + 1).unwrap_or(usize::MAX));
        let fetch = Request::Fetch {
            group_id: group_id.to_owned(),
            author: author.clone(),
            from_seq,
            limit,
        };
        let response =
            tokio::time::timeout_at(deadline, call(home, peer_key, &peer_addresses, &fetch)).await;
        let Ok(Ok(Response::Events { events })) = response else {
            // A time budget or an offline peer says nothing about the ledger.
            // Do not echo arbitrary text from a peer's refusal into local status.
            if let Ok(Ok(reply)) = response {
                let reason = match reply {
                    Response::Refused { reason }
                        if reason == "history event exceeds frame limit" =>
                    {
                        "history event exceeds frame limit"
                    }
                    Response::Refused { .. } => "peer refused advertised history",
                    _ => "unexpected history response",
                };
                note_history_error(home, group_id, &author, from_seq, reason);
            }
            defer_fetch(home, group_id, peer_key, &author, from_seq);
            continue;
        };
        if let Err((seq, reason)) =
            validate_batch(&events, group_id, &author, from_seq, last, limit)
        {
            note_history_error(home, group_id, &author, seq, reason);
            defer_fetch(home, group_id, peer_key, &author, from_seq);
            continue;
        }
        let imported = {
            let (home, group_id, author) = (home.clone(), group_id.to_owned(), author.clone());
            blocking(move || import_page(&home, &group_id, peer_key, &author, &events)).await
        };
        match imported {
            Ok((head, true)) if head < last => wake(home),
            Ok((head, _)) if head >= from_seq => {}
            Ok(_)
                if cccc_core::shared_group::import::is_waiting(
                    home, group_id, &author, from_seq,
                ) => {}
            _ => defer_fetch(home, group_id, peer_key, &author, from_seq),
        }
    }
    // Normal imports take priority over optional receipt reads.
    if let Some((author, seq, head)) = confirmation
        && tokio::time::Instant::now() < deadline
    {
        let _ = tokio::time::timeout_at(
            deadline,
            confirm_received(home, group_id, peer_key, &peer_addresses, author, seq, head),
        )
        .await;
    }
    true
}

/// Hand other members' new messages to this replica's own agents, through the
/// same path as a local message. Mail waits in the Inbox as it does locally.
fn deliver(home: &HomeLayout, group_id: &str, events: &[Event]) {
    let messages: Vec<&Event> = events
        .iter()
        .filter(|event| event.kind == "chat.message")
        .filter(|event| {
            event
                .data
                .get("message_mode")
                .and_then(serde_json::Value::as_str)
                != Some("mail")
        })
        .collect();
    if messages.is_empty() {
        return;
    }
    let Some(local_id) = messages.first().map(|event| &event.group_id) else {
        return;
    };
    let Ok(Some(current)) = SharedGroupStore::for_local(home, local_id) else {
        return;
    };
    if current.wire_id() != group_id {
        return;
    }
    let Ok(group) = GroupStore::new(home.clone()).and_then(|store| store.load(local_id)) else {
        return;
    };
    for event in messages {
        let _ = crate::ops::actor_delivery::dispatch(home, &group, event);
    }
}

/// An event a peer served that failed verification, so that author is not
/// fetched from that peer again at that seq (§7: never partly applied).
type Refusals =
    Mutex<BTreeMap<(PathBuf, String, [u8; 32], String), (u64, Option<std::time::Instant>)>>;

fn defer_fetch(home: &HomeLayout, group_id: &str, peer: [u8; 32], author: &str, seq: u64) {
    let mut all = refusals().lock().unwrap_or_else(|p| p.into_inner());
    let key = (
        home.root().to_path_buf(),
        group_id.to_owned(),
        peer,
        author.to_owned(),
    );
    if all.get(&key) == Some(&(seq, None)) {
        return;
    }
    all.insert(key, (seq, Some(std::time::Instant::now() + ROUND)));
}

fn refusals() -> &'static Refusals {
    static REFUSALS: OnceLock<Refusals> = OnceLock::new();
    REFUSALS.get_or_init(Default::default)
}

fn refused_before(
    home: &HomeLayout,
    group_id: &str,
    peer: [u8; 32],
    author: &str,
    from: u64,
) -> bool {
    refusals()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&(
            home.root().to_path_buf(),
            group_id.to_owned(),
            peer,
            author.to_owned(),
        ))
        .is_some_and(|(seq, until)| {
            *seq == from && until.is_none_or(|until| until > std::time::Instant::now())
        })
}

/// The latest rejections per Group, newest last, for `shared_group_status` (§17).
type Errors = Mutex<BTreeMap<(PathBuf, String), Vec<serde_json::Value>>>;

fn errors() -> &'static Errors {
    static ERRORS: OnceLock<Errors> = OnceLock::new();
    ERRORS.get_or_init(Default::default)
}

const KEPT_ERRORS: usize = 20;

fn note_rejection(
    home: &HomeLayout,
    group_id: &str,
    peer: [u8; 32],
    author: &str,
    seq: u64,
    reason: &str,
) {
    refusals()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .insert(
            (
                home.root().to_path_buf(),
                group_id.to_owned(),
                peer,
                author.to_owned(),
            ),
            (seq, None),
        );
    note_history_error(home, group_id, author, seq, reason);
}

fn note_history_error(home: &HomeLayout, group_id: &str, author: &str, seq: u64, reason: &str) {
    let mut all = errors().lock().unwrap_or_else(|poison| poison.into_inner());
    let list = all
        .entry((home.root().to_path_buf(), group_id.to_owned()))
        .or_default();
    if list
        .iter()
        .any(|e| e["author"] == author && e["seq"] == seq)
    {
        return;
    }
    tracing::warn!(
        group_id,
        author,
        seq,
        reason,
        "shared Group history stalled"
    );
    list.push(serde_json::json!({
        "at": cccc_contracts::utc_now(),
        "author": author,
        "seq": seq,
        "reason": reason,
    }));
    if list.len() > KEPT_ERRORS {
        list.remove(0);
    }
}

fn clear_history_errors(home: &HomeLayout, group_id: &str, author: &str, first: u64, last: u64) {
    let mut all = errors().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(list) = all.get_mut(&(home.root().to_owned(), group_id.to_owned())) {
        list.retain(|e| {
            e["author"] != author
                || !e["seq"]
                    .as_u64()
                    .is_some_and(|seq| (first..=last).contains(&seq))
        });
    }
}

/// Recent rejected events in this Group on this replica, newest last.
pub fn recent_errors(home: &HomeLayout, group_id: &str) -> Vec<serde_json::Value> {
    errors()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&(home.root().to_path_buf(), group_id.to_owned()))
        .cloned()
        .unwrap_or_default()
}

const PARALLEL_PEERS: usize = 2;
const FIRST_RETRY: Duration = Duration::from_secs(30);
const LONGEST_RETRY: Duration = Duration::from_secs(300);

struct Cooldown {
    wait: Duration,
    until: std::time::Instant,
}

/// Members that could not be reached wait before the next attempt (§8).
type Cooldowns = Mutex<BTreeMap<(PathBuf, [u8; 32]), Cooldown>>;

fn cooldowns() -> &'static Cooldowns {
    static COOLDOWNS: OnceLock<Cooldowns> = OnceLock::new();
    COOLDOWNS.get_or_init(Default::default)
}

fn note_reach(home: &HomeLayout, key: [u8; 32], reached: bool) {
    let mut all = cooldowns()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let entry = (home.root().to_path_buf(), key);
    if reached {
        all.remove(&entry);
        return;
    }
    let wait = all.get(&entry).map_or(FIRST_RETRY, |cooldown| {
        (cooldown.wait * 2).min(LONGEST_RETRY)
    });
    all.insert(
        entry,
        Cooldown {
            wait,
            until: std::time::Instant::now() + wait,
        },
    );
}

/// One pass over every shared Group and pending join.
pub async fn round(home: &HomeLayout) {
    use_relays(home).await;
    let joins =
        futures_util::stream::iter(joining(home).into_iter().filter(|pending| !pending.refused))
            .for_each_concurrent(2, |pending| {
                let home = home.clone();
                async move { complete_join(&home, pending).await }
            });
    let groups = async {
        let Ok(identity) = InstanceIdentity::load(home) else {
            return;
        };
        let Ok(groups) = SharedGroupStore::list(home) else {
            return;
        };
        // A slow peer or a join in another Group must not serialize all replicas.
        futures_util::stream::iter(groups)
            .for_each_concurrent(4, |group_id| {
                let home = home.clone();
                let own_key = identity.public_key_b64.clone();
                async move { sync_group(&home, &own_key, group_id).await }
            })
            .await;
    };
    tokio::join!(joins, groups);
}

async fn sync_group(home: &HomeLayout, own_key: &str, group_id: String) {
    crate::shared_workspace::reconcile(home, &group_id);
    let Ok(store) = SharedGroupStore::new(home, &group_id) else {
        return;
    };
    let Ok(roster) = store.roster() else { return };
    let Some(own) = roster.member_by_key(own_key) else {
        return;
    };
    if roster.dissolved || own.removed.is_some() {
        return;
    }
    let peers = load_peers(home, &group_id);
    if !store.is_leaving() {
        workspace::spawn_update(home, &group_id);
    }
    {
        let (home, group_id) = (home.clone(), group_id.clone());
        if let Err(error) =
            blocking(move || cccc_core::shared_group::agents::publish(&home, &group_id)).await
        {
            tracing::debug!(%error, "could not publish shared Group agents");
        }
    }
    {
        // Events held for the clock come due with time alone (§10), even
        // while the member that sent them is offline.
        let (home, group_id) = (home.clone(), group_id.clone());
        let released = blocking(move || {
            let joined_ms = SharedGroupStore::new(&home, &group_id)?.state()?.joined_ms;
            let mut fresh = Vec::new();
            let count =
                cccc_core::shared_group::import::release_due(&home, &group_id, &mut |local| {
                    if let Some(meta) = cccc_core::shared_group::SgMeta::of(local) {
                        clear_history_errors(&home, &group_id, &meta.author, 1, meta.seq);
                    }
                    if eligible_for_delivery(local, joined_ms) {
                        fresh.push(local.clone());
                    }
                })?;
            deliver(&home, &group_id, &fresh);
            Ok(count)
        })
        .await;
        if let Err(error) = released {
            tracing::debug!(%error, "could not release held shared Group events");
        }
    }
    if store.is_leaving() {
        ask_to_leave(home, &store, &roster, &peers).await;
        return;
    }
    let others = roster
        .active()
        .filter(|member| member.key != own_key)
        .filter_map(|member| {
            Some((
                key_bytes(&member.key)?,
                peers
                    .addresses
                    .get(&member.handle)
                    .cloned()
                    .unwrap_or_default(),
                peers
                    .received
                    .get(&member.key)
                    .and_then(|vv| vv.get(&own.handle))
                    .copied()
                    .unwrap_or_default(),
            ))
        });
    let due: Vec<_> = others.filter(|(key, _, _)| due(home, *key)).collect();
    futures_util::stream::iter(due)
        .for_each_concurrent(PARALLEL_PEERS, |(key, addresses, confirmed)| {
            let group_id = group_id.clone();
            async move {
                // A member without hints can still have an incoming stream.
                // A cache miss alone says nothing about its other Groups.
                let has_route = !addresses.is_empty();
                let reached = sync_member(home, &group_id, key, addresses.clone(), confirmed).await;
                if reached {
                    workspace::spawn_pull(home, &group_id, key, addresses.clone());
                    presence::ask(home, &group_id, key, &addresses).await;
                }
                if reached || has_route {
                    note_reach(home, key, reached);
                }
            }
        })
        .await;
}

/// A leaving member asks the owner to apply it, and stops pulling meanwhile (§15).
/// The owner still pulls this member's last events through its own rounds.
async fn ask_to_leave(home: &HomeLayout, store: &SharedGroupStore, roster: &Roster, peers: &Peers) {
    let owner = roster.owner();
    let (Some(key), Some(addresses)) = (key_bytes(&owner.key), peers.addresses.get(&owner.handle))
    else {
        return;
    };
    let identity = match InstanceIdentity::load(home) {
        Ok(identity) => identity,
        Err(_) => return,
    };
    let Some(own) = roster.member_by_key(&identity.public_key_b64) else {
        return;
    };
    let Ok(state) = store.state() else { return };
    if !due(home, key) {
        return;
    }
    let request = Request::Leave {
        group_id: roster.group_id.clone(),
        final_seq: state.head(&own.handle).seq,
    };
    let answer = call(home, key, addresses, &request).await;
    note_reach(home, key, answer.is_ok());
    if let Ok(Response::Left { roster }) = answer
        && let Err(error) = store.save_roster(&roster)
    {
        tracing::debug!(%error, "could not save the roster after leaving");
    }
}

/// Whether a member is out of its retry wait (§8).
fn due(home: &HomeLayout, key: [u8; 32]) -> bool {
    let now = std::time::Instant::now();
    cooldowns().lock().map_or(true, |all| {
        all.get(&(home.root().to_path_buf(), key))
            .is_none_or(|cooldown| cooldown.until <= now)
    })
}

fn wakers() -> &'static Mutex<BTreeMap<PathBuf, Arc<tokio::sync::Notify>>> {
    static WAKERS: OnceLock<Mutex<BTreeMap<PathBuf, Arc<tokio::sync::Notify>>>> = OnceLock::new();
    WAKERS.get_or_init(Default::default)
}

fn waker(home: &HomeLayout) -> Arc<tokio::sync::Notify> {
    wakers()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .entry(home.root().to_path_buf())
        .or_default()
        .clone()
}

/// Run the next round now instead of at the next tick.
pub(crate) fn wake(home: &HomeLayout) {
    waker(home).notify_one();
}

struct Inbound {
    home: HomeLayout,
}

impl SharedGroupInbound for Inbound {
    fn handle(
        &self,
        peer_key: [u8; 32],
        paths: Vec<String>,
        request: Vec<u8>,
    ) -> BoxFuture<'static, Result<Vec<u8>, String>> {
        let home = self.home.clone();
        Box::pin(async move {
            let mut request: Request =
                serde_json::from_slice(&request).map_err(|_| "malformed request".to_owned())?;
            // Ignore unverified address claims. Use paths observed by QUIC instead.
            if let Request::Join { addresses, .. } | Request::Sync { addresses, .. } = &mut request
            {
                *addresses = paths;
            }
            let response = tokio::task::spawn_blocking(move || answer(&home, peer_key, request))
                .await
                .map_err(|error| error.to_string())?;
            serde_json::to_vec(&response).map_err(|error| error.to_string())
        })
    }
}

#[derive(Default, Serialize, Deserialize)]
struct PortFile {
    port: u16,
}

/// Start the endpoint and the sync loop while this instance has a shared Group or a join.
pub(crate) fn spawn(home: &HomeLayout) {
    let Some(host) = host() else { return };
    let home = home.clone();
    tokio::spawn(async move {
        // Refresh every replica's Group document mirror, so fields added since a
        // roster last changed (such as revocations) appear after an upgrade.
        let refresh = home.clone();
        let _ = blocking(move || {
            for group_id in SharedGroupStore::list(&refresh)? {
                if validate_group_id(&group_id).is_err() {
                    continue;
                }
                // Older replicas saved an unused copy after joining. Reconnects use
                // the instance identity and the roster, never the invitation.
                let _ = std::fs::remove_file(
                    shared_dir(&refresh).join(&group_id).join("join_key.json"),
                );
                if let Err(error) = SharedGroupStore::new(&refresh, &group_id)?.refresh_mirror() {
                    tracing::debug!(%error, group_id, "could not refresh a shared Group mirror");
                }
            }
            Ok(())
        })
        .await;
        let wake = waker(&home);
        let mut started = false;
        loop {
            let needed = !SharedGroupStore::list(&home).unwrap_or_default().is_empty()
                || !joining(&home).is_empty();
            if needed && !started {
                started = start(&host, &home).await;
            }
            if started {
                round(&home).await;
            }
            tokio::select! {
                () = tokio::time::sleep(ROUND) => {}
                () = wake.notified() => {}
            }
        }
    });
}

/// Start the registered endpoint now, without the sync loop. For tools and tests
/// that drive rounds themselves.
pub async fn start_endpoint(home: &HomeLayout) -> bool {
    match host() {
        Some(host) => start(&host, home).await,
        None => false,
    }
}

async fn start(host: &Arc<dyn SharedGroupHost>, home: &HomeLayout) -> bool {
    let Ok(identity) = InstanceIdentity::load_or_create(home) else {
        return false;
    };
    let saved: PortFile = read_json(&port_path(home)).unwrap_or_default();
    let inbound = Arc::new(Inbound { home: home.clone() });
    match host
        .start(home.clone(), identity.secret_seed(), saved.port, inbound)
        .await
    {
        Ok(port) => {
            bound_port()
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .insert(home.root().to_path_buf(), port);
            if port != saved.port {
                let _ = write_secret_json(&port_path(home), &PortFile { port });
            }
            true
        }
        Err(error) => {
            tracing::warn!(%error, "could not start the shared Group endpoint");
            false
        }
    }
}

pub async fn shutdown(home: &HomeLayout) {
    cursors()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(root, _, _), _| root != home.root());
    refusals()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(root, _, _, _), _| root != home.root());
    if let Some(host) = host() {
        host.stop(home.clone()).await;
    }
    workspace::close(home);
    bound_port()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .remove(home.root());
}
