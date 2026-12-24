//! Join through the normal daemon, then fetch only after it has installed the replica.
use super::protocol;
use anyhow::{Context, Result, bail, ensure};
use cccc_core::{HomeLayout, shared_group::join_key::JoinKey};
use cccc_daemon::shared_group_net;
use serde_json::{Value, json};
use std::{
    fs,
    net::SocketAddr,
    path::PathBuf,
    time::{Duration, Instant},
};

pub(crate) struct WorkspaceJoin {
    group: String,
    owner: SocketAddr,
    parent: PathBuf,
}

impl WorkspaceJoin {
    pub(crate) fn prepare(
        home: &HomeLayout,
        key: &str,
        owner: SocketAddr,
        path: Option<String>,
    ) -> Result<Self> {
        ensure!(
            protocol::lan(owner.ip()) && owner.port() != 0,
            "expected a direct private IPv4 endpoint"
        );
        let group = JoinKey::decode(key)?.group_id;
        let parent = path
            .map(PathBuf::from)
            .unwrap_or_else(|| home.root().join("workspaces").join(&group));
        fs::create_dir_all(&parent)?;
        let parent = parent.canonicalize()?;
        ensure!(
            cccc_core::scope::detect(&parent)?.url == parent.to_string_lossy(),
            "choose a workspace directory outside an existing Git repository"
        );
        let dest = parent.join("project");
        ensure!(
            !dest.try_exists()? && !dest.is_symlink(),
            "{} already exists",
            dest.display()
        );
        Ok(Self {
            group,
            owner,
            parent,
        })
    }

    pub(crate) fn directory(&self) -> Result<String> {
        Ok(self
            .parent
            .to_str()
            .context("invalid workspace directory")?
            .to_owned())
    }

    pub(crate) fn endpoint(&self) -> SocketAddr {
        self.owner
    }

    pub(crate) async fn fetch(self, home: HomeLayout) -> Result<Value> {
        admit(&home, &self.group, "reopen the shared Group").await?;
        self.checkout(home).await
    }

    async fn checkout(self, home: HomeLayout) -> Result<Value> {
        let group = self.group;
        let start = Instant::now();
        let result =
            super::request(home, json!({"action":"workspace_joined","group_id":group})).await?;
        Ok(json!({
            "path": result["path"],
            "branch":"main",
            "revision":result["main"],
            "fetch_ms":start.elapsed().as_millis(),
        }))
    }
}

async fn admit(home: &HomeLayout, group: &str, retry: &str) -> Result<()> {
    let start = Instant::now();
    while let Some(pending) = shared_group_net::joining(home)
        .into_iter()
        .find(|p| p.key.group_id == group)
    {
        ensure!(
            !pending.refused,
            "admission refused for {group}; check cccc shared status"
        );
        if start.elapsed() >= Duration::from_secs(60) {
            bail!(
                "still joining {group}; check cccc shared status and after admission run {retry}"
            );
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    Ok(())
}

pub(crate) fn split(text: &str) -> Result<(&str, Option<SocketAddr>)> {
    match text.split_once("#workspace=") {
        None => Ok((text, None)),
        Some((key, suffix)) => {
            let endpoint: SocketAddr = suffix.parse().context("invalid workspace endpoint")?;
            ensure!(
                protocol::lan(endpoint.ip()) && endpoint.port() != 0,
                "invalid workspace endpoint"
            );
            Ok((key, Some(endpoint)))
        }
    }
}

/// The folder comes from whichever member is online, so the invitation has no address.
async fn direct(home: HomeLayout, key: &str, name: &Value) -> Result<Value> {
    let group = JoinKey::decode(key)?.group_id;
    let args = json!({"key":key,"name":name,"by":"user"});
    let result = cccc_client::DaemonClient::new(home.clone())
        .call(&cccc_contracts::DaemonRequest {
            v: 1,
            op: "shared_group_join".into(),
            args: args.as_object().cloned().context("invalid invitation")?,
        })
        .await?;
    if let Some(error) = result.error {
        bail!("{}", error.message)
    }
    admit(&home, &group, "reopen the shared Group").await?;
    // The daemon goes on by itself. This only tells the person when the files are here.
    let start = Instant::now();
    let workspace = loop {
        let body = json!({"action":"workspace_joined","group_id":group});
        match super::request(home.clone(), body).await {
            Ok(result) => break json!({"path": result["path"]}),
            Err(error) if start.elapsed() >= Duration::from_secs(60) => {
                break json!({"error": error.to_string()});
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(500)).await,
        }
    };
    Ok(json!({"group_id":group,"joining":false,"workspace":workspace}))
}

pub(super) async fn web(home: HomeLayout, body: Value) -> Result<Value> {
    let (key, addr) = split(body["key"].as_str().context("missing invitation")?.trim())?;
    let Some(addr) = addr else {
        return direct(home, key, &body["name"]).await;
    };
    let path = body["path"]
        .as_str()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    if let Some(p) = path {
        ensure!(
            std::path::Path::new(p).is_absolute(),
            "select an absolute directory"
        );
    }
    let join = WorkspaceJoin::prepare(&home, key, addr, path.map(str::to_owned))?;
    // New Web joins attach the verified checkout, not its parent. Keep the
    // explicit path for older clients which supplied their own work directory.
    let args = json!({"key":key,"name":body["name"],"path":path,"workspace":addr,"by":"user"});
    let result = cccc_client::DaemonClient::new(home.clone())
        .call(&cccc_contracts::DaemonRequest {
            v: 1,
            op: "shared_group_join".into(),
            args: args.as_object().cloned().context("invalid invitation")?,
        })
        .await?;
    if let Some(error) = result.error {
        bail!("{}", error.message)
    }
    ensure!(
        result.ok && result.result.get("group_id").and_then(Value::as_str) == Some(&join.group),
        "group admission not confirmed"
    );
    let group = join.group.clone();
    // The daemon persists the binding at admission. A disconnected Web
    // client need not supervise the checkout.
    admit(&home, &group, "reopen the shared Group").await?;
    let workspace = match join.checkout(home).await {
        Ok(value) => value,
        Err(error) => json!({"error":error.to_string()}),
    };
    Ok(json!({"group_id":group,"joining":false,"workspace":workspace}))
}
