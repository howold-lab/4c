//! Folders that members exchange directly: how one starts, and how a folder of the earlier
//! version, which only the owner's computer served, becomes one.
use super::*;

/// A new share. It starts with the committed files of the owner's project, if it has any.
pub(super) async fn create(group: &Group) -> Result<()> {
    if shared_group_net::has_folder(&group.home, &group.wire) {
        return Ok(());
    }
    let origin = root(group).join("origin.json");
    // A share that never chose a project has no permission to include local files.
    let source: Option<PathBuf> = if origin.is_file() {
        read_json(&origin)?
    } else {
        None
    };
    group.current()?;
    let (home, wire) = (group.home.clone(), group.wire.clone());
    tokio::task::spawn_blocking(move || {
        let tmp = tempfile::tempdir()?;
        if let Some(origin) = source.filter(|dir| dir.join(".git").exists()) {
            git::export(&origin, tmp.path()).context("export committed project")?;
        }
        let versions = [tmp.path().to_owned()];
        shared_group_net::start_folder(&home, &wire, &versions, &BTreeMap::new())?;
        Ok(())
    })
    .await?
}

/// Nothing of the earlier store changes, so it stays as a backup.
pub(super) async fn run(group: &Group, state: &mut Session) -> Result<()> {
    ensure!(
        group.is_owner(),
        "only the owner can update the shared folder"
    );
    if shared_group_net::has_folder(&group.home, &group.wire) {
        return Ok(());
    }
    // No upload can arrive after this.
    state.stop().await;
    let layer = Layer {
        bin: git_bin()?,
        root: root(group).join("layer"),
    };
    layer.migrate(group.home.root()).await?;
    group.current()?;
    let (home, wire) = (group.home.clone(), group.wire.clone());
    tokio::task::spawn_blocking(move || {
        let tmp = tempfile::tempdir()?;
        let (versions, drafts) = layer.versions(tmp.path())?;
        shared_group_net::start_folder(&home, &wire, &versions, &drafts)?;
        Ok(())
    })
    .await?
}

pub(super) fn project(group: &Group) -> Result<PathBuf> {
    let home = group.home.root().canonicalize()?;
    Ok(home.join("workspaces").join(&group.wire).join("project"))
}

pub(super) fn handle(group: &Group, action: &str) -> Result<Value> {
    ensure!(
        matches!(
            action,
            "share"
                | "endpoint"
                | "workspace_upgrade"
                | "workspace_status"
                | "workspace_joined"
                | "workspace_fetch"
        ),
        "members exchange this folder directly"
    );
    let mut result = json!({
        "direct":true, "owner":group.is_owner(), "available":true, "active":true
    });
    if shared_group_net::has_agent_folder(&group.home, &group.wire, "user")
        && let Ok(path) = checkout_path(&project(group)?)
    {
        result["path"] = json!(path);
    } else {
        ensure!(
            !matches!(action, "workspace_joined" | "workspace_fetch"),
            "the shared folder is still arriving"
        );
    }
    Ok(result)
}
