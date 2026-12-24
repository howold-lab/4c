mod activity;
mod cleanup;
mod client;
mod files;
mod host;
pub(crate) mod join;
#[path = "git_layer.rs"]
mod layer;
mod peers;
mod protocol;
mod review;
pub(crate) use client::Args;

use cccc_core::HomeLayout;
use serde_json::Value;

pub(crate) async fn run(home: HomeLayout, args: Args) -> anyhow::Result<()> {
    tokio::select! {
        result=client::run(home,args)=>result,
        _=host::parent_closed()=>Ok(()),
    }
}

pub(crate) fn daemon_action(home: HomeLayout, body: Value) -> cccc_daemon::shared_workspace::Reply {
    Box::pin(async move {
        let result = match body["action"].as_str().unwrap_or("") {
            "workspace_review" | "workspace_publish" => review::handle(home, body).await,
            _ => host::handle(home, body).await,
        };
        result.map_err(|e| format!("{e:#}"))
    })
}

async fn request(home: HomeLayout, mut body: Value) -> anyhow::Result<Value> {
    body["by"] = "user".into();
    let result = cccc_client::DaemonClient::new(home)
        .with_timeout(std::time::Duration::from_secs(300))
        .call(&cccc_contracts::DaemonRequest {
            v: 1,
            op: "shared_group_workspace".into(),
            args: serde_json::from_value(body)?,
        })
        .await?;
    if let Some(error) = result.error {
        anyhow::bail!("{}", error.message)
    }
    Ok(Value::Object(result.result))
}

pub(crate) fn web_action(home: HomeLayout, body: Value) -> cccc_web::WorkspaceReply {
    Box::pin(async move {
        let result = if body["action"] == "join" {
            join::web(home, body).await
        } else {
            request(home, body).await
        };
        result.map_err(|e| format!("{e:#}"))
    })
}
