//! A separate CCCC QUIC endpoint with no discovery or relays. Read the signed
//! membership on each operation; a caller cannot select its own author.
use super::{files, layer::Layer};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use cccc_core::{
    GroupStore, HomeLayout, actors,
    instance_identity::InstanceIdentity,
    shared_group::{Roster, SharedGroupStore, agent_owner, join_key::validate_group_id},
};
use cccc_daemon::shared_group_net::{SharedGroupHost, SharedGroupInbound};
use cccc_session_node::SharedGroupEndpoint;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    future::Future,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    sync::Arc,
    time::Duration,
};
use std::{
    fs::File,
    io::Read,
    io::{Seek, Write},
    time::Instant,
};
use tokio::sync::Mutex;

pub fn lan(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v) if v.is_loopback() || v.is_private() || v.is_link_local())
}

pub struct Group {
    pub home: HomeLayout,
    pub wire: String,
    pub identity: InstanceIdentity,
    pub owner: [u8; 32],
}

impl Group {
    pub fn open(home: HomeLayout, group: &str) -> Result<Self> {
        validate_group_id(group)?;
        let identity = InstanceIdentity::load(&home)?;
        let store =
            SharedGroupStore::for_local(&home, group)?.context("join the shared Group first")?;
        let roster = store.roster()?;
        let owner = STANDARD
            .decode(&roster.owner_key)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("bad owner"))?;
        let result = Self {
            home,
            wire: store.wire_id().into(),
            identity,
            owner,
        };
        result.current()?;
        Ok(result)
    }

    pub fn current(&self) -> Result<(SharedGroupStore, Roster)> {
        let store = SharedGroupStore::new(&self.home, &self.wire)?;
        let roster = store.roster()?;
        roster.verify()?;
        ensure!(
            roster.group_id == self.wire
                && roster.owner_key == STANDARD.encode(self.owner)
                && !store.read_only(&roster, roster.member_by_key(&self.identity.public_key_b64)),
            "inactive membership"
        );
        let current = SharedGroupStore::for_local(&self.home, &store.local_id()?)?
            .context("sharing ended")?;
        ensure!(current.wire_id() == self.wire, "sharing session changed");
        Ok((store, roster))
    }
    pub fn is_owner(&self) -> bool {
        self.identity.public_key_b64 == STANDARD.encode(self.owner)
    }

    pub fn authorize(&self, peer: &str, actor: Option<&str>) -> Result<()> {
        let (store, roster) = self.current()?;
        let member = roster
            .member_by_key(peer)
            .filter(|m| m.removed.is_none())
            .context("not a member")?;
        if let Some(id) = actor {
            ensure!(
                actors::validate_actor_id(id)? == id
                    && id.is_ascii()
                    && agent_owner(id, &roster) == member.handle,
                "wrong actor"
            );
            let active = if peer == self.identity.public_key_b64 {
                let group = GroupStore::new(self.home.clone())?.load(&store.local_id()?)?;
                actors::visible(&group).any(|a| a.id == id && a.enabled)
            } else {
                store
                    .remote_agents()?
                    .agents
                    .get(id)
                    .is_some_and(|(handle, card)| {
                        handle == &member.handle && card.id == id && card.enabled
                    })
            };
            ensure!(
                active && !store.agent_limit().1.iter().any(|item| item == id),
                "agent unavailable or not published yet"
            );
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Packet {
    pub project_v3: String,
    pub request: Request,
}
// A transfer is a private temporary file on each end. Only individual
// frames are bounded by the existing shared Group transport.
pub const UPLOAD: usize = 180 * 1024;
const DOWNLOAD: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Draft {
        branch: String,
        revision: String,
        after: Option<String>,
        start: usize,
    },
    Updates {
        after: Option<String>,
    },
    Poll {
        id: String,
    },
    List,
    Open {
        actor: String,
    },
    Fetch {
        branch: String,
    },
    Next {
        id: String,
        offset: u64,
    },
    Begin {
        actor: String,
        base: String,
        id: String,
        size: u64,
    },
    Save {
        actor: String,
        base: String,
        id: String,
        offset: u64,
        data: String,
        last: bool,
    },
}
impl Request {
    fn actor(&self) -> Option<&str> {
        match self {
            Self::Begin { actor, .. } | Self::Save { actor, .. } | Self::Open { actor } => {
                Some(actor)
            }
            _ => None,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    Draft {
        page: super::peers::Page,
    },
    Changes {
        activity: super::activity::Activity,
    },
    Working {
        id: String,
    },
    Heads {
        branches: BTreeMap<String, String>,
    },
    Ready {
        id: String,
        head: String,
        digest: String,
        size: u64,
    },
    Chunk {
        data: String,
    },
    Offset {
        bytes: u64,
    },
    NoSpace,
    Continue,
    Saved {
        head: String,
    },
    Conflict {
        head: String,
    },
    Refused,
}

pub fn digest(file: &mut File) -> Result<String> {
    file.rewind()?;
    let mut hash = Sha256::new();
    std::io::copy(file, &mut hash)?;
    file.rewind()?;
    Ok(format!("{:x}", hash.finalize()))
}

struct Archive {
    head: String,
    digest: String,
    file: File,
}

struct Transfer {
    size: u64,
    peer: String,
    actor: Option<String>,
    head: String,
    file: File,
    touched: Instant,
}

// A slow export or commit must survive the transport's per-request deadline.
// Keep the future between polls, so abandoning the transfer cancels the work.
type Job = Pin<Box<dyn Future<Output = Result<Reply>> + Send>>;

pub struct Server {
    feed: super::activity::Feed,
    jobs: Mutex<BTreeMap<(String, String), (Instant, Job)>>,
    pub group: Arc<Group>,
    layer: Layer,
    archive: Mutex<Option<Archive>>,
    transfers: Mutex<BTreeMap<String, Transfer>>,
    allow: Vec<IpAddr>,
}

impl Server {
    pub fn new(group: Arc<Group>, layer: Layer, allow: Vec<IpAddr>) -> Self {
        Self {
            group,
            feed: super::activity::Feed::new(&layer.root),
            layer,
            archive: Mutex::default(),
            allow,
            transfers: Mutex::default(),
            jobs: Mutex::default(),
        }
    }

    pub async fn expire(&self) {
        self.jobs
            .lock()
            .await
            .retain(|_, (t, _)| t.elapsed() < Duration::from_secs(120));
        self.transfers
            .lock()
            .await
            .retain(|_, t| t.touched.elapsed() < Duration::from_secs(120));
    }

    async fn respond(self: &Arc<Self>, peer: String, request: Request) -> Result<Reply> {
        let (id, mut job) = match request {
            Request::Poll { id } => {
                self.group.authorize(&peer, None)?;
                let (_, job) = self
                    .jobs
                    .lock()
                    .await
                    .remove(&(peer.clone(), id.clone()))
                    .context("operation expired")?;
                (id, job)
            }
            Request::Fetch { .. } | Request::Save { last: true, .. } => {
                let server = self.clone();
                let key = peer.clone();
                let job: Job = Box::pin(async move { server.process(&key, request).await });
                (uuid::Uuid::new_v4().to_string(), job)
            }
            _ => return self.process(&peer, request).await,
        };
        match tokio::time::timeout(Duration::from_secs(3), &mut job).await {
            Ok(result) => result,
            Err(_) => {
                self.jobs
                    .lock()
                    .await
                    .insert((peer, id.clone()), (Instant::now(), job));
                Ok(Reply::Working { id })
            }
        }
    }

    // Project revisions are immutable. Concurrent fetches share the most
    // recent export, while each reader holds a separate handle pinned to it.
    async fn snapshot(&self, peer: &str, branch: &str) -> Result<Reply> {
        let head = self
            .layer
            .heads()
            .await?
            .remove(branch)
            .context("unknown branch")?;
        let mut cache = self.archive.lock().await;
        if cache.as_ref().is_none_or(|v| v.head != head) {
            let temp = tempfile::tempdir_in(&self.layer.root)?;
            let path = temp.path().join("snapshot");
            self.layer.export(branch, &head, &path).await?;
            let rev = head.clone();
            *cache = Some(
                tokio::task::spawn_blocking(move || -> Result<Archive> {
                    let mut file = tempfile::tempfile_in(temp.path())?;
                    files::pack(&path, &mut file, None)?;
                    Ok(Archive {
                        head: rev,
                        digest: digest(&mut file)?,
                        file,
                    })
                })
                .await??,
            );
        }
        self.group.authorize(peer, None)?;
        let archive = cache.as_ref().context("missing snapshot")?;
        let file = archive.file.try_clone()?;
        let size = file.metadata()?.len();
        let digest = archive.digest.clone();
        let id = uuid::Uuid::new_v4().to_string();
        self.transfers.lock().await.insert(
            id.clone(),
            Transfer {
                size,
                peer: peer.into(),
                actor: None,
                head: head.clone(),
                file,
                touched: Instant::now(),
            },
        );
        Ok(Reply::Ready {
            id,
            head,
            digest,
            size,
        })
    }

    async fn download(&self, peer: &str, id: String, offset: u64) -> Result<Reply> {
        let mut transfers = self.transfers.lock().await;
        let t = transfers.get_mut(&id).context("download expired")?;
        ensure!(
            t.peer == peer && t.actor.is_none() && offset < t.size,
            "invalid download"
        );
        let mut buf = vec![0; (t.size - offset).min(DOWNLOAD as u64) as usize];
        // The transfer lock serializes seeks across handles cloned from the cache.
        t.file.seek(std::io::SeekFrom::Start(offset))?;
        t.file.read_exact(&mut buf)?;
        t.touched = Instant::now();
        if offset + buf.len() as u64 == t.size {
            transfers.remove(&id);
        }
        drop(transfers);
        Ok(Reply::Chunk {
            data: STANDARD.encode(buf),
        })
    }

    pub async fn process(&self, peer: &str, req: Request) -> Result<Reply> {
        self.group.authorize(peer, req.actor())?;
        match req {
            Request::Poll { .. } => bail!("unexpected poll"),
            Request::Draft {
                branch,
                revision,
                after,
                start,
            } => {
                let root = self.layer.root.clone();
                let page = tokio::task::spawn_blocking(move || {
                    super::peers::page(&root, &branch, &revision, after.as_deref(), start)
                })
                .await??;
                self.group.authorize(peer, None)?;
                Ok(Reply::Draft { page })
            }
            Request::Updates { after } => {
                let activity = self.feed.updates(after).await?;
                self.group.authorize(peer, None)?;
                Ok(Reply::Changes { activity })
            }
            Request::List => Ok(Reply::Heads {
                branches: self.layer.heads().await?,
            }),
            Request::Open { actor } => {
                let branch = format!("agent-{actor}");
                let head = match self.layer.heads().await?.remove(&branch) {
                    Some(h) => h,
                    None => self.layer.fork(&actor, &branch).await?,
                };
                Ok(Reply::Saved { head })
            }
            Request::Fetch { branch } => self.snapshot(peer, &branch).await,
            Request::Begin {
                actor,
                base,
                id,
                size,
            } => {
                ensure!(
                    size > 0 && id.len() == 64 && id.bytes().all(|v| v.is_ascii_hexdigit()),
                    "bad archive"
                );
                let head = self
                    .layer
                    .heads()
                    .await?
                    .remove(&format!("agent-{actor}"))
                    .context("open a checkout first")?;
                if head != base {
                    return Ok(Reply::Conflict { head });
                }
                let key = format!("{actor}/{id}");
                let mut transfers = self.transfers.lock().await;
                if let Some(t) = transfers.get_mut(&key)
                    && t.peer == peer
                    && t.head == base
                    && t.size == size
                {
                    let bytes = t.file.stream_position()?;
                    files::require_space(&self.layer.root, size - bytes)?;
                    t.touched = Instant::now();
                    return Ok(Reply::Offset { bytes });
                }
                transfers.retain(|_, t| t.peer != peer || t.actor.as_ref() != Some(&actor));
                files::require_space(&self.layer.root, size)?;
                transfers.insert(
                    key,
                    Transfer {
                        peer: peer.into(),
                        actor: Some(actor),
                        head: base,
                        file: tempfile::tempfile_in(&self.layer.root)?,
                        size,
                        touched: Instant::now(),
                    },
                );
                Ok(Reply::Offset { bytes: 0 })
            }
            Request::Next { id, offset } => self.download(peer, id, offset).await,
            Request::Save {
                actor,
                base,
                id,
                offset,
                data,
                last,
            } => {
                let branch = format!("agent-{actor}");
                let key = format!("{actor}/{id}");
                let bytes = STANDARD.decode(data)?;
                let mut transfers = self.transfers.lock().await;
                if last && offset == 0 {
                    ensure!(
                        !bytes.is_empty() && bytes.len() <= UPLOAD && id.len() == 64,
                        "invalid upload"
                    );
                    files::require_space(&self.layer.root, bytes.len() as u64)?;
                    transfers.insert(
                        key.clone(),
                        Transfer {
                            peer: peer.into(),
                            actor: Some(actor.clone()),
                            head: base.clone(),
                            file: tempfile::tempfile_in(&self.layer.root)?,
                            size: bytes.len() as u64,
                            touched: Instant::now(),
                        },
                    );
                }
                let t = transfers.get_mut(&key).context("upload expired")?;
                ensure!(
                    t.peer == peer
                        && t.actor.as_ref() == Some(&actor)
                        && t.head == base
                        && t.file.stream_position()? == offset,
                    "invalid upload"
                );
                ensure!(
                    offset <= t.size
                        && !bytes.is_empty()
                        && bytes.len() as u64 <= t.size - offset
                        && last == (bytes.len() as u64 == t.size - offset),
                    "invalid chunk"
                );
                t.file.write_all(&bytes)?;
                t.touched = Instant::now();
                if !last {
                    return Ok(Reply::Continue);
                }
                let mut upload = transfers.remove(&key).context("upload expired")?;
                drop(transfers);
                let temp = tempfile::tempdir_in(&self.layer.root)?;
                let changes = temp.path().join("changes");
                let dest = changes.clone();
                tokio::task::spawn_blocking(move || {
                    ensure!(digest(&mut upload.file)? == id, "corrupt upload");
                    files::unpack(&mut upload.file, &dest)
                })
                .await??;
                self.group.authorize(peer, Some(&actor))?;
                let head = self.layer.apply(&actor, &branch, &base, &changes).await?;
                println!("saved {branch} {head}");
                Ok(Reply::Saved { head })
            }
        }
    }
}

type ResponseFuture = Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + Send + 'static>>;
struct Service(Option<Arc<Server>>);
impl SharedGroupInbound for Service {
    fn handle(&self, key: [u8; 32], paths: Vec<String>, bytes: Vec<u8>) -> ResponseFuture {
        let server = self.0.clone();
        Box::pin(async move {
            let server = server.ok_or("client only")?;
            if paths.is_empty()
                || !paths.iter().all(|path| {
                    path.parse::<SocketAddr>().is_ok_and(|addr| {
                        lan(addr.ip())
                            && (server.allow.is_empty() || server.allow.contains(&addr.ip()))
                    })
                })
            {
                return Err("direct LAN path required".into());
            }
            let packet: Packet = serde_json::from_slice(&bytes).map_err(|_| "bad request")?;
            if packet.project_v3 != server.group.wire {
                return Err("wrong project".into());
            }
            let reply = server
                .respond(STANDARD.encode(key), packet.request)
                .await
                .unwrap_or_else(|e| {
                    eprintln!("request refused: {e}");
                    if e.downcast_ref::<std::io::Error>()
                        .is_some_and(|io| io.kind() == std::io::ErrorKind::StorageFull)
                    {
                        Reply::NoSpace
                    } else {
                        Reply::Refused
                    }
                });
            serde_json::to_vec(&reply).map_err(|_| "encoding failed".into())
        })
    }
}

pub async fn start(group: &Group, port: u16, server: Option<Arc<Server>>) -> Result<u16> {
    SharedGroupEndpoint
        .start(
            group.home.clone(),
            group.identity.secret_seed(),
            port,
            Arc::new(Service(server)),
        )
        .await
}

pub async fn call(group: &Group, addr: SocketAddr, mut request: Request) -> Result<Reply> {
    loop {
        match send(group, addr, request).await? {
            Reply::Working { id } => request = Request::Poll { id },
            reply => return Ok(reply),
        }
    }
}

async fn send(group: &Group, addr: SocketAddr, request: Request) -> Result<Reply> {
    ensure!(
        lan(addr.ip()) && addr.port() != 0,
        "expected a direct private IPv4 endpoint"
    );
    group.authorize(&group.identity.public_key_b64, request.actor())?;
    let listening = matches!(request, Request::Updates { .. });
    let budget = match request {
        Request::Updates { .. } => Duration::from_secs(20),
        Request::Fetch { .. } | Request::Save { last: true, .. } | Request::Poll { .. } => {
            Duration::from_secs(35)
        }
        _ => Duration::from_secs(6),
    };
    let bytes = serde_json::to_vec(&Packet {
        project_v3: group.wire.clone(),
        request,
    })?;
    let send = SharedGroupEndpoint.send(group.home.clone(), group.owner, vec![addr], vec![], bytes);
    let answer = tokio::time::timeout(budget, send)
        .await
        .map_err(anyhow::Error::from)
        .and_then(|r| r.map_err(anyhow::Error::msg));
    if answer.is_err() && !listening {
        // Drop the stale QUIC session before watch reconciles a lost reply.
        start(group, 0, None).await?;
    }
    let answer = answer?;
    group.current()?;
    let reply = serde_json::from_slice(&answer)?;
    if matches!(reply, Reply::NoSpace) {
        bail!("owner disk full; free space and retry")
    }
    if matches!(reply, Reply::Refused) {
        bail!("project request refused; check membership and owner logs")
    }
    Ok(reply)
}
