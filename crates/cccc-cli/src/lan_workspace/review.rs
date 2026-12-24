//! Compare immutable revisions. Publishing checks both heads under Layer's write lock.
use super::{host, layer::Layer, protocol::Group};
use anyhow::{Context, Result, bail, ensure};
use cccc_core::{HomeLayout, actors};
use serde_json::{Value, json};

pub(super) async fn handle(home: HomeLayout, body: Value) -> Result<Value> {
    let group_id = body["group_id"].as_str().context("missing group")?;
    let branch = body["branch"].as_str().context("missing draft")?;
    let actor = branch
        .strip_prefix("agent-")
        .context("expected an agent draft")?;
    ensure!(
        actor.is_ascii() && actors::validate_actor_id(actor)? == actor,
        "invalid draft"
    );
    let group = Group::open(home.clone(), group_id)?;
    ensure!(
        group.is_owner(),
        "only the group owner can review or publish"
    );
    ensure!(
        !cccc_daemon::shared_group_net::has_folder(&home, &group.wire),
        "members exchange this folder directly"
    );
    let status = json!({"action":"workspace_status","group_id":group_id});
    let mut state = host::handle(home.clone(), status.clone()).await?;
    ensure!(
        state["active"] == true && state["owner"] == true,
        "workspace not active"
    );
    let layer = Layer {
        bin: host::git_bin()?,
        root: home
            .root()
            .join("state/lan_workspace")
            .join(&group.wire)
            .join("layer"),
    };
    group.current()?;
    match body["action"].as_str() {
        Some("workspace_publish") => {
            let at = body["at"].as_str().context("missing reviewed revision")?;
            let expected = body["expected"].as_str().context("missing reviewed main")?;
            layer.publish(branch, at, expected).await?;
            host::handle(home, status).await
        }
        Some("workspace_review") => {
            let heads = layer.heads().await?;
            let at = heads.get(branch).context("unknown draft")?;
            let expected = heads.get("main").context("missing main")?;
            let (files, diff, truncated) = layer.review(expected, at).await?;
            group.current()?;
            state["review"] = json!({ "branch": branch, "at": at, "expected": expected,
                "files": files, "diff": diff, "truncated": truncated });
            Ok(state)
        }
        _ => bail!("unknown workspace action"),
    }
}
