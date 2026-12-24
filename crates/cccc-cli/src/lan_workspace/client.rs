use super::{
    files::{self, Hashes},
    layer::Layer,
    protocol::{self, Group, Reply, Request, Server},
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use cccc_core::{
    HomeLayout,
    fs::{read_json, write_secret_json},
};
use clap::{Parser, Subcommand};
use notify::{RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    io::{Read, Seek, Write},
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

#[derive(Debug, Parser)]
#[command(about = "Share or retrieve a LAN project for an existing 4C shared Group.")]
pub(crate) struct Args {
    /// Explicit 4C home of this instance, never inferred.
    #[arg(long, hide = true)]
    pub(crate) home: Option<PathBuf>,
    #[arg(long)]
    pub(crate) group: String,
    /// Owner only: absolute path to the Git executable.
    #[arg(long, conflicts_with = "owner")]
    pub(crate) git: Option<PathBuf>,
    /// Member only: pinned Group owner's LAN endpoint, e.g. 192.168.1.2:19800.
    #[arg(long)]
    pub(crate) owner: Option<SocketAddr>,
    #[command(subcommand)]
    pub(crate) command: Action,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Action {
    /// Import a clean project export (no .git or local credentials).
    Init { source: PathBuf },
    /// Serve this project over CCCC QUIC with relays disabled.
    Serve {
        #[arg(long, default_value_t = 19800)]
        port: u16,
        /// Restrict this service to the listed LAN addresses.
        #[arg(long, required_unless_present = "members", conflicts_with = "members")]
        allow: Vec<IpAddr>,
        /// Accept direct LAN connections from authenticated members of this Group.
        #[arg(long)]
        members: bool,
    },
    /// Compare an agent checkout (or the last main checkout) with the current publication.
    Status { actor: Option<String> },
    #[command(hide = true)]
    Summary,
    #[command(hide = true)]
    Follow,
    /// List shared draft branches and published main, with revision IDs.
    List,
    /// Materialize a branch in a new folder. Never overwrites a working copy.
    Fetch {
        branch: String,
        destination: PathBuf,
    },
    /// Create an agent checkout once. Save changes automatically until interrupted.
    Watch {
        actor: String,
        destination: PathBuf,
        #[arg(long)]
        once: bool,
    },
    /// Publish the reviewed revision only. Stale main is a conflict.
    Publish {
        branch: String,
        #[arg(long)]
        at: String,
        #[arg(long)]
        expected: String,
    },
}

#[derive(Clone)]
enum Connection {
    Local(Arc<Server>),
    Remote(Arc<Group>, SocketAddr),
}
impl Connection {
    async fn call(&self, req: Request) -> Result<Reply> {
        match self {
            Self::Local(server) => {
                server
                    .process(&server.group.identity.public_key_b64, req)
                    .await
            }
            Self::Remote(group, addr) => protocol::call(group, *addr, req).await,
        }
    }
}

impl Connection {
    async fn updates(&self, after: Option<String>) -> Result<super::activity::Activity> {
        let Reply::Changes { activity } = self.call(Request::Updates { after }).await? else {
            bail!("missing updates")
        };
        Ok(activity)
    }

    async fn preview(&self, branch: &str, revision: &str) -> Result<PathBuf> {
        use super::peers;
        if matches!(self, Self::Local(_)) {
            return peers::cached(&self.state_dir().join("layer"), branch, revision)?
                .context("newer local draft available");
        }
        let mut view = peers::View::begin(&self.state_dir(), branch, revision)?;
        if let Some(path) = view.cached() {
            return Ok(path);
        }
        let after = view.previous();
        let mut start = 0;
        let mut incremental = None;
        loop {
            let Reply::Draft { page } = self
                .call(Request::Draft {
                    branch: branch.into(),
                    revision: revision.into(),
                    after: after.clone(),
                    start,
                })
                .await?
            else {
                bail!("missing peer files")
            };
            ensure!(
                (!page.incremental || after.is_some())
                    && *incremental.get_or_insert(page.incremental) == page.incremental,
                "inconsistent peer preview"
            );
            let more = page.more;
            start += page.files.len();
            view.append(page)?;
            if !more {
                return view.finish(incremental == Some(true));
            }
        }
    }

    async fn listen(self, actor: String) {
        let own = format!("agent-{actor}");
        let key = cccc_core::shared_group::agents::draft_key(&actor);
        let recent = self.state_dir().join(format!("{key}.updates.json"));
        let mut changes = std::collections::VecDeque::new();
        let mut seen = std::collections::BTreeMap::new();
        let mut cursor = None;
        let mut delay = Duration::from_millis(150);
        loop {
            let Ok(activity) = self.updates(cursor.clone()).await else {
                tokio::time::sleep(Duration::from_secs(2)).await;
                continue;
            };
            let mut retry = false;
            for (branch, change) in &activity.branches {
                if branch == &own || seen.get(branch) == Some(&change.revision) {
                    continue;
                }
                let path = if change.preview {
                    match self.preview(branch, &change.revision).await {
                        Ok(path) => Some(path),
                        // Another local watcher may be fetching this view, or
                        // the owner may have advanced while we read a page.
                        Err(_) => {
                            retry = true;
                            continue;
                        }
                    }
                } else {
                    None
                };
                if actor.is_empty() {
                    seen.insert(branch.clone(), change.revision.clone());
                    continue;
                }
                changes.retain(|v: &serde_json::Value| v["branch"] != *branch);
                changes.push_front(serde_json::json!({
                    "branch":branch, "revision":change.revision, "preview_path":path,
                    "file_count":change.file_count,"files":change.files.iter().take(5).collect::<Vec<_>>(),
                }));
                changes.truncate(4);
                if write_secret_json(&recent, &changes).is_err() {
                    retry = true;
                    continue;
                }
                println!(
                    "{}",
                    serde_json::json!({
                        "event":"workspace.updated","branch":branch,"change":change, "preview_path":path
                    })
                );
                seen.insert(branch.clone(), change.revision.clone());
            }
            if retry {
                cursor = None;
                tokio::time::sleep(delay).await;
                delay = (delay * 2).min(Duration::from_secs(5));
            } else {
                delay = Duration::from_millis(150);
                cursor = Some(activity.cursor);
            }
        }
    }

    async fn main_head(&self) -> Result<String> {
        let Reply::Heads { mut branches } = self.call(Request::List).await? else {
            bail!("missing version")
        };
        branches.remove("main").context("missing main")
    }

    fn state_dir(&self) -> PathBuf {
        let group = match self {
            Self::Local(s) => &s.group,
            Self::Remote(g, _) => g,
        };
        group
            .home
            .root()
            .join("state/lan_workspace")
            .join(&group.wire)
    }

    async fn fetch(&self, branch: String, dest: &Path) -> Result<String> {
        ensure!(!dest.try_exists()?, "destination must not already exist");
        let state = self.state_dir();
        std::fs::create_dir_all(&state)?;
        // One verified archive per Group. It remains available after a failed
        // checkout (for instance if the destination volume ran out of space).
        let mut options = std::fs::File::options();
        options.create(true).read(true).write(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(0o600)
                .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(
                windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
            );
        }
        let mut file = options.open(state.join("snapshot.part"))?;
        ensure!(file.metadata()?.is_file(), "invalid download cache");
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
            ensure!(
                file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
                    && winapi_util::file::information(&file)?.number_of_links() == 1,
                "invalid download cache"
            );
        }
        fs2::FileExt::try_lock_exclusive(&file).context("another checkout is running")?;
        let main = branch == "main";
        let Reply::Ready {
            id,
            head,
            digest,
            size,
        } = self.call(Request::Fetch { branch }).await?
        else {
            bail!("missing snapshot")
        };
        let tag = state.join("snapshot.json");
        let cached: Option<String> = if tag.try_exists()? {
            Some(read_json(&tag)?)
        } else {
            None
        };
        if cached.as_ref() != Some(&digest) || file.metadata()?.len() > size {
            file.set_len(0)?;
            write_secret_json(&tag, &digest)?;
        }
        let mut offset = file.seek(std::io::SeekFrom::End(0))?;
        files::require_space(&state, size - offset)?;
        while offset < size {
            let Reply::Chunk { data } = self
                .call(Request::Next {
                    id: id.clone(),
                    offset,
                })
                .await?
            else {
                bail!("missing archive block")
            };
            let bytes = STANDARD.decode(data)?;
            ensure!(
                !bytes.is_empty() && bytes.len() as u64 <= size - offset,
                "invalid archive block"
            );
            file.write_all(&bytes)?;
            offset += bytes.len() as u64;
        }
        if protocol::digest(&mut file)? != digest {
            file.set_len(0)?;
            bail!("incomplete archive; retry the checkout");
        }
        files::unpack(&mut file, dest)?;
        if main {
            let checkout = Progress {
                destination: dest.canonicalize()?,
                head: head.clone(),
                synced: files::hashes(dest)?,
                pending: None,
                base: head.clone(),
            };
            write_secret_json(&state.join("main.json"), &checkout)?;
        }
        Ok(head)
    }

    async fn save(&self, actor: &str, base: &str, mut file: std::fs::File) -> Result<String> {
        let len = file.metadata()?.len();
        let id = protocol::digest(&mut file)?;
        // Single-frame edits can be committed in one round trip.
        if len > protocol::UPLOAD as u64 {
            match self
                .call(Request::Begin {
                    actor: actor.into(),
                    base: base.into(),
                    id: id.clone(),
                    size: len,
                })
                .await?
            {
                Reply::Offset { bytes } if bytes < len => {
                    file.seek(std::io::SeekFrom::Start(bytes))?;
                }
                Reply::Conflict { head } => {
                    bail!("conflict at {head}; fetch to a separate directory")
                }
                _ => bail!("unexpected upload position"),
            }
        }
        let mut bytes = vec![0; protocol::UPLOAD];
        loop {
            let offset = file.stream_position()?;
            let count = file.read(&mut bytes)?;
            ensure!(count > 0, "missing upload bytes");
            let last = file.stream_position()? == len;
            let req = Request::Save {
                actor: actor.into(),
                base: base.into(),
                id: id.clone(),
                offset,
                data: STANDARD.encode(&bytes[..count]),
                last,
            };
            match self.call(req).await? {
                Reply::Continue if !last => continue,
                Reply::Saved { head } if last => return Ok(head),
                Reply::Conflict { head } => {
                    bail!("conflict at {head}; fetch to a separate directory")
                }
                _ => bail!("unexpected save reply"),
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Progress {
    #[serde(default)]
    base: String,
    destination: PathBuf,
    head: String,
    synced: Hashes,
    pending: Option<Hashes>,
}

impl Progress {
    async fn open(conn: &Connection, actor: &str, dest: &Path, path: &Path) -> Result<Self> {
        let Reply::Saved { head } = conn
            .call(Request::Open {
                actor: actor.into(),
            })
            .await?
        else {
            bail!("cannot open draft")
        };
        let branch = format!("agent-{actor}");
        if path.try_exists()? {
            let mut previous: Self = read_json(path)?;
            ensure!(
                previous.destination == dest.canonicalize()?,
                "different working directory; use fetch"
            );
            if previous.head != head {
                // A timed-out save may already have committed. Check before retrying.
                let tmp = tempfile::tempdir()?;
                let copy = tmp.path().join("remote");
                let revision = conn.fetch(branch, &copy).await?;
                let synced = files::hashes(&copy)?;
                ensure!(
                    previous.pending.as_ref() == Some(&synced)
                        || files::draft_hashes(dest, &previous.synced)? == synced,
                    "branch moved while offline; fetch a new snapshot and review"
                );
                previous.head = revision;
                previous.synced = synced;
                previous.pending = None;
                write_secret_json(path, &previous)?;
            }
            return Ok(previous);
        }
        if dest.try_exists()? {
            let canonical = dest.canonicalize()?;
            let joined: Self = read_json(&conn.state_dir().join("joined.json"))
                .ok()
                .filter(|v: &Self| v.destination == canonical)
                .map(Ok)
                .unwrap_or_else(|| read_json(&conn.state_dir().join("main.json")))
                .context("not a joined project directory")?;
            ensure!(
                joined.destination == dest.canonicalize()? && joined.head == head,
                "draft and checkout differ; use a fresh directory"
            );
            write_secret_json(path, &joined)?;
            return Ok(joined);
        }
        let head = conn.fetch(branch, dest).await?;
        let state = Self {
            base: head.clone(),
            destination: dest.canonicalize()?,
            head,
            synced: files::hashes(dest)?,
            pending: None,
        };
        write_secret_json(path, &state)?;
        Ok(state)
    }

    async fn sync(
        &mut self,
        conn: &Connection,
        actor: &str,
        path: &Path,
        changed: Option<Vec<String>>,
    ) -> Result<()> {
        if self.pending.is_some() {
            *self = Self::open(conn, actor, &self.destination, path).await?;
        }
        let next = match changed {
            Some(names)
                if !names.is_empty() && names.iter().all(|p| self.synced.contains_key(p)) =>
            {
                let mut next = self.synced.clone();
                next.extend(files::hashes_for(&self.destination, &names)?);
                next
            }
            _ => files::draft_hashes(&self.destination, &self.synced)?,
        };
        if next == self.synced {
            if self.pending.take().is_some() {
                write_secret_json(path, self)?;
            }
            return Ok(());
        }
        ensure!(
            self.synced.keys().all(|k| next.contains_key(k)),
            "local deletion is not automatic; restore the file or review manually"
        );
        let changes: Vec<_> = next
            .iter()
            .filter(|(p, v)| self.synced.get(*p) != Some(*v))
            .map(|(p, _)| p.clone())
            .collect();
        let mut file = tempfile::tempfile()?;
        files::pack_checked(&self.destination, &mut file, &changes, &next)?;
        self.pending = Some(next.clone());
        write_secret_json(path, self)?;
        self.head = conn.save(actor, &self.head, file).await?;
        self.synced = next;
        self.pending = None;
        write_secret_json(path, self)?;
        println!(
            "synced agent-{actor} {} ({} files)",
            self.head,
            changes.len()
        );
        Ok(())
    }
}

pub(crate) async fn run(home: HomeLayout, args: Args) -> Result<()> {
    let group = Arc::new(Group::open(home, &args.group)?);
    let state = group
        .home
        .root()
        .join("state/lan_workspace")
        .join(&group.wire);
    let git = match args.git {
        None if group.is_owner() && args.owner.is_none() => Some(super::host::git_bin()?),
        bin => bin,
    };
    let conn = if let Some(bin) = git {
        ensure!(
            group.is_owner(),
            "only the active owner can manage project versions"
        );
        let bin = super::host::checked_git_bin(&bin)?;
        let layer = Layer {
            bin,
            root: state.join("layer"),
        };
        std::fs::create_dir_all(&layer.root)?;
        layer.migrate(group.home.root()).await?;
        match args.command {
            Action::Init { source } => {
                println!("{}", layer.init(&source).await?);
                return Ok(());
            }
            Action::Serve {
                allow,
                port,
                members,
            } => {
                ensure!(members || !allow.is_empty(), "specify member access");
                ensure!(
                    allow.iter().all(|a| protocol::lan(*a)),
                    "allow direct private IPv4 addresses only"
                );
                layer.heads().await?;
                let server = Arc::new(Server::new(group.clone(), layer, allow));
                let bound = protocol::start(&group, port, Some(server.clone())).await?;
                ensure!(port == 0 || bound == port, "requested LAN port unavailable");
                println!("ready {} {bound}", group.wire);
                loop {
                    tokio::select! {
                        result=tokio::signal::ctrl_c()=>{result?;break;}
                        _=tokio::time::sleep(Duration::from_secs(5))=>{
                            group.current()?;
                            server.expire().await
                        },
                    }
                }
                return Ok(());
            }
            Action::Publish {
                branch,
                at,
                expected,
            } => {
                ensure!(branch.starts_with("agent-"), "publish a draft only");
                println!("{}", layer.publish(&branch, &at, &expected).await?);
                return Ok(());
            }
            _ => Connection::Local(Arc::new(Server::new(group.clone(), layer, Vec::new()))),
        }
    } else {
        let addr = args.owner.context("provide --owner on a member")?;
        ensure!(!group.is_owner(), "omit --owner on the group owner");
        protocol::start(&group, 0, None).await?;
        Connection::Remote(group.clone(), addr)
    };
    match args.command {
        Action::Status { actor } => {
            let path = match actor {
                Some(actor) => {
                    group.authorize(&group.identity.public_key_b64, Some(&actor))?;
                    state.join(format!(
                        "{}.json",
                        cccc_core::shared_group::agents::draft_key(&actor)
                    ))
                }
                None => state.join("main.json"),
            };
            let status: Progress = read_json(&path).context("no local checkout")?;
            let latest = conn.main_head().await?;
            let updates = conn.updates(None).await?;
            println!(
                "{}",
                serde_json::json!({"updates":updates.branches,"path":status.destination,"revision":status.head,"base":status.base,"main":latest,"update_available":status.base!=latest,"pending":status.pending.is_some()||files::draft_hashes(&status.destination,&status.synced)?!=status.synced})
            );
        }
        Action::Follow => {
            println!("following");
            conn.listen(String::new()).await;
        }
        Action::Summary => {
            let Reply::Heads { branches } = conn.call(Request::List).await? else {
                bail!("missing list")
            };
            let updates = conn.updates(None).await?;
            println!(
                "{}",
                serde_json::json!({"branches":branches,"updates":updates.branches})
            );
        }
        Action::List => {
            let Reply::Heads { branches } = conn.call(Request::List).await? else {
                bail!("missing list")
            };
            println!("{}", serde_json::to_string(&branches)?);
        }
        Action::Fetch {
            branch,
            destination,
        } => {
            let head = conn.fetch(branch, &destination).await?;
            println!("{head}");
        }
        Action::Watch {
            actor,
            destination,
            once,
        } => {
            group.authorize(&group.identity.public_key_b64, Some(&actor))?;
            std::fs::create_dir_all(&state)?;
            let path = state.join(format!(
                "{}.json",
                cccc_core::shared_group::agents::draft_key(&actor)
            ));
            let lock = std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(path.with_extension("lock"))?;
            fs2::FileExt::try_lock_exclusive(&lock).context("already watching this agent")?;
            // Restore an existing managed checkout even when the owner is
            // offline. Save still checks the exact base revision, and sync()
            // reconciles an unconfirmed write before it can send anything.
            let mut progress =
                if !once && std::env::var_os("CCCC_WORKSPACE_CHILD").is_some() && path.is_file() {
                    let saved: Progress = read_json(&path)?;
                    ensure!(
                        destination.symlink_metadata()?.is_dir()
                            && saved.destination == destination.canonicalize()?,
                        "managed draft directory changed"
                    );
                    saved
                } else {
                    Progress::open(&conn, &actor, &destination, &path).await?
                };
            println!("checkout agent-{actor} {}", progress.head);
            if once {
                return progress.sync(&conn, &actor, &path, None).await;
            }
            // Coalesce editor bursts. A periodic scan also covers missed events.
            let root = progress.destination.clone();
            let changes = Arc::new(std::sync::Mutex::new(Some(BTreeSet::<String>::new())));
            let batch = changes.clone();
            let wake = Arc::new(tokio::sync::Notify::new());
            let changed = wake.clone();
            let watcher =
                notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                    if matches!(&event,Ok(e) if e.kind.is_access()) {
                        return;
                    }
                    let mut dirty = batch.lock().unwrap_or_else(|e| e.into_inner());
                    match event {
                        Ok(event) if !event.need_rescan() && !event.paths.is_empty() => {
                            for path in event.paths {
                                let Some(name) = path
                                    .strip_prefix(&root)
                                    .ok()
                                    .and_then(|path| files::relative_name(path).ok())
                                else {
                                    *dirty = None;
                                    break;
                                };
                                if let Some(set) = dirty.as_mut() {
                                    set.insert(name);
                                }
                            }
                        }
                        _ => *dirty = None,
                    }
                    changed.notify_one();
                })
                .and_then(|mut w| {
                    w.watch(&progress.destination, RecursiveMode::Recursive)?;
                    Ok(w)
                });
            let mut last_error = String::new();
            let _listener = tokio::spawn(conn.clone().listen(actor.clone()));
            let mut observed = progress.base.clone();
            let mut poll = tokio::time::interval(Duration::from_secs(15));
            poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut reconcile = tokio::time::interval_at(
                tokio::time::Instant::now() + Duration::from_secs(60),
                Duration::from_secs(60),
            );
            let mut paths = None;
            loop {
                match progress.sync(&conn, &actor, &path, paths.take()).await {
                    Ok(()) => last_error.clear(),
                    Err(e) => {
                        if last_error != e.to_string() {
                            last_error = e.to_string();
                            eprintln!("sync paused: {last_error}");
                        }
                    }
                }
                if watcher.is_err() || !last_error.is_empty() {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
                loop {
                    tokio::select! {
                        _=wake.notified()=>{
                            tokio::time::sleep(Duration::from_millis(35)).await;
                            let mut batch=changes.lock().unwrap_or_else(|e|e.into_inner());
                            paths=batch.replace(BTreeSet::new()).map(|s|s.into_iter().collect());
                            break;
                        }
                        _=reconcile.tick()=>break,
                        _=poll.tick()=>{
                            if let Ok(latest)=conn.main_head().await && latest!=observed {
                                eprintln!("new main {latest} available; your working copy is unchanged");
                                observed=latest;
                            }
                        }
                    }
                }
            }
        }
        _ => bail!("only the active owner can initialize, serve or publish"),
    }
    Ok(())
}
