//! The daemon owns the CLI children. A session is keyed by Home and the signed
//! sharing generation, so re-sharing a local Group cannot reuse its project.
mod git;
mod process;
mod sync;
mod upgrade;

pub(super) use git::{
    checked_git_bin, command as git_command, discover as git_bin, export_revision,
};

use super::{
    layer::Layer,
    protocol::{Group, lan},
};
use anyhow::{Context, Result, bail, ensure};
use cccc_core::{
    GroupStore, HomeLayout, actors,
    fs::{read_json, write_secret_json},
    group_scope, local_network,
};
use cccc_daemon::shared_group_net;
pub(super) use process::parent_closed;
use process::{Job, command, output};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::Mutex;

#[derive(Default)]
struct Session {
    server: Option<Job>,
    follower: Option<Job>,
    last_discovery: Option<std::time::Instant>,
    error: Option<String>,
    watchers: BTreeMap<String, Job>,
    endpoint: Option<SocketAddr>,
}

#[derive(Deserialize)]
struct Checkout {
    destination: PathBuf,
    head: String,
}

#[derive(Deserialize, serde::Serialize)]
struct Binding {
    endpoint: SocketAddr,
    path: PathBuf,
}

fn root(group: &Group) -> PathBuf {
    group
        .home
        .root()
        .join("state/lan_workspace")
        .join(&group.wire)
}

async fn session(path: &Path) -> Arc<Mutex<Session>> {
    static SESSIONS: Mutex<BTreeMap<PathBuf, Arc<Mutex<Session>>>> =
        Mutex::const_new(BTreeMap::new());
    SESSIONS
        .lock()
        .await
        .entry(path.to_owned())
        .or_default()
        .clone()
}

fn checkout_path(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.symlink_metadata()?.is_dir(),
        "invalid checkout directory"
    );
    Ok(path.canonicalize()?)
}

fn scope(group: &Group, id: &str) -> Result<Option<PathBuf>> {
    let doc = GroupStore::new(group.home.clone())?.load(id)?;
    if doc.active_scope_key.is_empty() {
        return Ok(None);
    }
    let scope = group_scope::effective_scope(&doc, None).context("select a project first")?;
    Ok(Some(Path::new(&scope.url).canonicalize()?))
}

async fn start(group: &Group, id: &str, state: &mut Session) -> Result<()> {
    ensure!(group.is_owner(), "only the owner can share a project");
    ensure!(
        !shared_group_net::has_folder(&group.home, &group.wire),
        "members exchange this folder directly"
    );
    if state.server.is_some() {
        return Ok(());
    }
    let ip = local_network::detect_lan_ipv4()
        .filter(|ip| ip.is_private())
        .context("no private LAN address")?;
    let bin = git_bin()?;
    let root = root(group);
    fs::create_dir_all(&root)?;
    let layer = root.join("layer");
    let origin = root.join("origin.json");
    // A legacy chat-only share has no authorization to import its local
    // checkout on upgrade. Give it an empty folder. Restarts always use the
    // stored seed, even if the owner has since switched working directories.
    let source: Option<PathBuf> = if layer.try_exists()? {
        read_json(&layer.join("source.json")).context("missing shared folder source")?
    } else if origin.is_file() {
        read_json(&origin)?
    } else {
        None
    };
    if layer.try_exists()? {
        Layer {
            bin,
            root: layer.clone(),
        }
        .migrate(group.home.root())
        .await?;
        group.current()?;
    } else {
        let tmp = tempfile::tempdir_in(&root)?;
        let seed = tmp.path().join("seed");
        fs::create_dir(&seed)?;
        // A blank Group gets an empty shared folder. Never seed it by
        // recursively copying an untracked local directory.
        if let Some(origin) = source.clone().filter(|dir| dir.join(".git").exists()) {
            let dest = seed.clone();
            tokio::task::spawn_blocking(move || git::export(&origin, &dest))
                .await?
                .context("export committed project")?;
        }
        let staged = tmp.path().join("layer");
        fs::create_dir(&staged)?;
        Layer {
            bin,
            root: staged.clone(),
        }
        .init(&seed)
        .await
        .context("initialize project store")?;
        write_secret_json(&staged.join("source.json"), &source)?;
        group.current()?;
        if source.is_some() {
            ensure!(scope(group, id)? == source, "active project changed");
        }
        #[cfg(windows)]
        cccc_windows_process::rename_noreplace(&staged, &layer)
            .context("activate project store")?;
        #[cfg(not(windows))]
        fs::rename(staged, &layer).context("activate project store")?;
    }
    let mut cmd = command(group, id, None)?;
    // Existing invitations contain the bound port. Never silently invalidate
    // them by picking another port on restart.
    let port_file = root.join("port.json");
    let previous: u16 = if port_file.try_exists()? {
        read_json(&port_file)?
    } else {
        0
    };
    cmd.args(["serve", "--members", "--port"])
        .arg(previous.to_string());
    let (server, line) = tokio::time::timeout(
        Duration::from_secs(30),
        Job::spawn(&mut cmd, &group.wire, source.unwrap_or_default()),
    )
    .await??;
    let port: u16 = line
        .strip_prefix(&format!("ready {} ", group.wire))
        .context("invalid workspace startup reply")?
        .parse()?;
    ensure!(port != 0, "missing workspace port");
    group.current()?;
    if previous == 0 {
        write_secret_json(&port_file, &port)?;
    }
    state.server = Some(server);
    state.endpoint = Some(SocketAddr::new(ip.into(), port));
    Ok(())
}

fn field<'a>(body: &'a Value, key: &str) -> Result<&'a str> {
    body[key].as_str().with_context(|| format!("missing {key}"))
}

pub(super) async fn handle(home: HomeLayout, body: Value) -> Result<Value> {
    let action = field(&body, "action")?;
    if matches!(action, "reconcile" | "retire") {
        sync::reconcile(&home, field(&body, "wire")?, action == "retire").await?;
        return Ok(json!({}));
    }
    let id = field(&body, "group_id")?;
    let group = Group::open(home, id)?;
    // Group::open has validated this sharing generation and membership.
    // Restore the saved launch directory without waiting on the LAN server;
    // the background reconciler resumes its watcher independently.
    if action == "launch" && body["restoring"] == true {
        return Ok(json!({"managed":false}));
    }
    let owner = group.is_owner();
    let root = root(&group);
    let slot = session(&root).await;
    let mut state = slot.lock().await;
    group.current()?;
    state.reap();
    if action == "share" && owner && !root.join("layer").exists() {
        write_secret_json(&root.join("origin.json"), &scope(&group, id)?)?;
    }
    let binding = sync::read_binding(&group)?;
    let remote = binding.as_ref().map(|b| b.endpoint);
    let mut path = binding.as_ref().map(|b| b.path.clone());
    let local = group.home.root().join("workspaces").join(&group.wire);
    if owner && action != "launch" {
        if !root.join("layer").exists() {
            upgrade::create(&group).await?;
        } else if action == "workspace_upgrade" {
            upgrade::run(&group, &mut state).await?;
        }
    }
    if shared_group_net::has_folder(&group.home, &group.wire) && action != "launch" {
        return upgrade::handle(&group, action);
    }
    if owner && action != "launch" {
        start(&group, id, &mut state).await?;
    }
    match action {
        "share" | "endpoint" => return Ok(json!({"endpoint":state.endpoint})),
        "launch" => return sync::prepare(&group, id, &mut state, remote, &body).await,
        "workspace_joined" => {
            let b = binding.as_ref().context("missing folder binding")?;
            let checkout = sync::checkout(&group, id, b).await?;
            return Ok(json!({"path":checkout.destination,"main":checkout.head}));
        }
        "workspace_status" => {}
        "workspace_fetch" => {
            ensure!(
                state.server.is_some() || remote.is_some(),
                "project is not shared"
            );
            let branch = field(&body, "branch")?;
            if branch != "main" {
                let actor = branch.strip_prefix("agent-").context("invalid branch")?;
                ensure!(actors::validate_actor_id(actor)? == actor, "invalid branch");
            }
            if let Some(b) = &binding
                && branch == "main"
                && !root.join("joined.json").is_file()
            {
                path = Some(sync::checkout(&group, id, b).await?.destination);
            } else {
                fs::create_dir_all(&local)?;
                let dest = local.join(format!("{branch}-{}", uuid::Uuid::new_v4()));
                output(
                    command(&group, id, remote)?
                        .args(["fetch", branch])
                        .arg(&dest),
                )
                .await?;
                path = Some(checkout_path(&dest)?);
            }
        }
        _ => bail!("unknown workspace action"),
    }
    let endpoint = state.endpoint.or(remote);
    let source = if owner {
        state
            .server
            .as_ref()
            .map(|s| s.path.clone())
            .or_else(|| scope(&group, id).ok().flatten())
            .filter(|dir| dir.is_absolute() && dir.join(".git").exists())
    } else {
        None
    };
    let available = !owner || git_bin().is_ok();
    let paths: BTreeMap<_, _> = state
        .watchers
        .iter()
        .filter_map(|(actor, job)| {
            checkout_path(&job.path)
                .ok()
                .filter(|p| p == &job.path)
                .map(|p| (actor, p))
        })
        .collect();
    let mut result = json!({
        "owner":owner, "active":endpoint.is_some(), "available":available,
        "watching":state.watchers.keys().collect::<Vec<_>>(), "paths":paths
    });
    if let Some(path) = path
        .as_deref()
        .and_then(|p| checkout_path(p).ok())
        .or_else(|| paths.values().next().cloned())
    {
        result["path"] = json!(path)
    }
    if let Some(source) = source {
        result["source"] = json!(source)
    }
    if let Some(addr) = endpoint {
        result["endpoint"] = json!(addr);
        let summary = async {
            let data = output(command(&group, id, remote)?.arg("summary")).await?;
            Ok::<Value, anyhow::Error>(serde_json::from_slice(&data)?)
        };
        match tokio::time::timeout(Duration::from_secs(12), summary).await {
            Ok(Ok(mut data)) => {
                result["main"] = data["branches"]["main"].clone();
                if !owner
                    && let Ok(progress) = read_json::<Checkout>(&root.join("main.json"))
                    && progress.destination.is_dir()
                {
                    result["update_available"] =
                        json!(result["main"].as_str() != Some(&progress.head));
                }
                result["branches"] = data["branches"].take();
                result["updates"] = data["updates"].take();
            }
            Ok(Err(e)) => result["error"] = json!(e.to_string()),
            Err(_) => result["error"] = json!("workspace status timed out"),
        }
    }
    if let Some(error) = state
        .error
        .clone()
        .or_else(|| state.watchers.values().find_map(Job::error))
    {
        result["error"] = json!(error)
    }
    Ok(result)
}
