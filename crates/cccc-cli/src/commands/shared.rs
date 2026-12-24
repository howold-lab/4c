use super::common::{call, print};
use crate::args::SharedAction;
use anyhow::Result;
use cccc_client::DaemonClient;
use serde_json::json;

pub async fn run(
    client: &DaemonClient,
    home: cccc_core::HomeLayout,
    action: SharedAction,
) -> Result<()> {
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    let _ = home;
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    let mut checkout = None;
    let (op, mut args) = match action {
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        SharedAction::Workspace(args) => {
            anyhow::ensure!(args.home.is_none(), "set CCCC_HOME instead of --home");
            return crate::lan_workspace::run(home, args).await;
        }
        SharedAction::Status { group_id } => ("shared_group_status", json!({"group_id": group_id})),
        SharedAction::Folder {
            group_id,
            path,
            agent,
            confirm_deletions,
            upgrade,
        } => {
            let action = if path.is_some() {
                "add"
            } else if confirm_deletions {
                "confirm_deletions"
            } else if upgrade {
                "upgrade"
            } else {
                "status"
            };
            let path = path.map(std::path::absolute).transpose()?;
            (
                "shared_group_folder",
                json!({"group_id": group_id, "action": action, "path": path, "agent": agent}),
            )
        }
        SharedAction::Share { group_id, name } => (
            "shared_group_share",
            json!({"group_id": group_id, "name": name}),
        ),
        SharedAction::Invite {
            group_id,
            expires_in,
            max_uses,
        } => (
            "shared_group_key_create",
            json!({"group_id": group_id, "expires_in_seconds": expires_in, "max_uses": max_uses}),
        ),
        SharedAction::Keys { group_id } => ("shared_group_key_list", json!({"group_id": group_id})),
        SharedAction::Revoke { group_id, key_id } => (
            "shared_group_key_revoke",
            json!({"group_id": group_id, "key_id": key_id}),
        ),
        SharedAction::Join {
            name,
            path,
            #[cfg(any(target_os = "macos", target_os = "linux", windows))]
            workspace,
        } => {
            use tokio::io::AsyncReadExt;
            let mut input = String::new();
            tokio::io::stdin()
                .take(4097)
                .read_to_string(&mut input)
                .await?;
            anyhow::ensure!(input.len() <= 4096, "The key is too large");
            #[cfg(any(target_os = "macos", target_os = "linux", windows))]
            let (input, embedded) = crate::lan_workspace::join::split(input.trim())?;
            #[cfg(any(target_os = "macos", target_os = "linux", windows))]
            let path = if let Some(owner) = workspace.or(embedded) {
                let join = crate::lan_workspace::join::WorkspaceJoin::prepare(
                    &home,
                    input.trim(),
                    owner,
                    path,
                )?;
                let directory = join.directory()?;
                checkout = Some(join);
                Some(directory)
            } else {
                path
            };
            ("shared_group_join", join_request(input.trim(), name, path)?)
        }
        SharedAction::CancelJoin { group_id } => {
            ("shared_group_join_cancel", json!({"group_id": group_id}))
        }
        SharedAction::Leave { group_id } => ("shared_group_leave", json!({"group_id": group_id})),
        SharedAction::Remove { group_id, handle } => (
            "shared_group_remove_member",
            json!({"group_id": group_id, "handle": handle}),
        ),
        SharedAction::StopSharing { group_id } => {
            ("shared_group_stop_sharing", json!({"group_id": group_id}))
        }
    };
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    if let Some(join) = &checkout {
        args["workspace"] = json!(join.endpoint());
    }
    args["by"] = json!("user");
    let response = call(client, op, args).await?;
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    if response.ok
        && let Some(join) = checkout
    {
        let mut response = response;
        response
            .result
            .insert("workspace".into(), join.fetch(home).await?);
        response.result.insert("joining".into(), json!(false));
        return print(response);
    }
    print(response)
}

/// The join request. A relative `--path` names a directory from where the
/// command runs, not from the daemon's working directory, so it is made
/// absolute here.
fn join_request(
    key: &str,
    name: Option<String>,
    path: Option<String>,
) -> std::io::Result<serde_json::Value> {
    let path = path
        .map(|path| std::path::absolute(path).map(|path| path.to_string_lossy().into_owned()))
        .transpose()?;
    Ok(json!({"key": key, "name": name, "path": path}))
}

#[cfg(test)]
mod tests {
    use super::join_request;

    #[test]
    fn a_relative_join_path_resolves_where_the_command_runs() {
        let request = join_request("k", None, Some(".".into())).expect("request");
        let here = std::env::current_dir().expect("cwd");
        let sent = std::path::PathBuf::from(request["path"].as_str().expect("path"));
        assert!(sent.is_absolute());
        assert_eq!(sent.components().collect::<std::path::PathBuf>(), here);
        let request = join_request("k", None, None).expect("request");
        assert!(request["path"].is_null());
    }
}
