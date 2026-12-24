use super::{Group, git_bin};
use anyhow::{Context, Result, bail};
use cccc_core::HomeLayout;
use std::{env, io::Read, net::SocketAddr, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::{oneshot, watch},
    task::JoinHandle,
};

pub(super) fn command(group: &Group, id: &str, endpoint: Option<SocketAddr>) -> Result<Command> {
    let mut cmd = cccc_runtime::background_tokio_command(env::current_exe()?);
    for (key, _) in env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"CCCC_") {
            cmd.env_remove(key);
        }
    }
    cmd.env("CCCC_HOME", group.home.root())
        .current_dir(group.home.root())
        .args(["shared", "workspace", "--group", id])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if group.is_owner() {
        let bin = git_bin()?;
        cmd.arg("--git").arg(cccc_runtime::compatible_path(&bin));
    } else {
        cmd.arg("--owner")
            .arg(endpoint.context("no joined project")?.to_string());
    }
    Ok(cmd)
}

pub(super) async fn output(cmd: &mut Command) -> Result<Vec<u8>> {
    let output = cmd.output().await?;
    if !output.status.success() {
        bail!(
            "workspace command failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}

pub(super) struct Job {
    exit: JoinHandle<()>,
    shutdown: oneshot::Sender<()>,
    error: watch::Receiver<Option<String>>,
    pub path: PathBuf,
}
impl Job {
    pub async fn spawn(cmd: &mut Command, wire: &str, path: PathBuf) -> Result<(Self, String)> {
        let mut child = cmd
            .stdin(Stdio::piped())
            .env("CCCC_WORKSPACE_CHILD", wire)
            .spawn()?;
        let mut out = BufReader::new(child.stdout.take().context("missing workspace output")?);
        let mut err =
            BufReader::new(child.stderr.take().context("missing workspace errors")?).lines();
        let (tx, error) = watch::channel(None);
        let messages = tx.clone();
        let errors = tokio::spawn(async move {
            while let Ok(Some(line)) = err.next_line().await {
                if !line.starts_with("new main ") {
                    messages.send_replace(Some(line));
                }
            }
        });
        let mut ready = String::new();
        if out.read_line(&mut ready).await? == 0 {
            let status = child.wait().await?;
            let _ = errors.await;
            bail!(
                "{}",
                error
                    .borrow()
                    .clone()
                    .unwrap_or_else(|| format!("workspace exited: {status}"))
            );
        }
        tokio::spawn(async move {
            let mut lines = out.lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.starts_with("synced ") {
                    tx.send_replace(None);
                }
            }
        });
        // Always reap a terminated process, even after the Group disappeared.
        // Child::wait closes stdin unless the parent takes it first. This
        // pipe doubles as the lifetime signal for the worker.
        let keepalive = child
            .stdin
            .take()
            .context("missing workspace lifetime pipe")?;
        let (shutdown, stop) = oneshot::channel();
        let exit = tokio::spawn(async move {
            let _keepalive = keepalive;
            tokio::select! {
                _ = child.wait() => {},
                _ = stop => {let _ = child.kill().await;}
            }
        });
        Ok((
            Self {
                exit,
                shutdown,
                error,
                path,
            },
            ready.trim_end().into(),
        ))
    }

    pub fn running(&self) -> bool {
        !self.exit.is_finished()
    }

    pub fn error(&self) -> Option<String> {
        self.error.borrow().clone()
    }

    pub async fn stop(self) {
        let _ = self.shutdown.send(());
        let _ = self.exit.await;
    }
}

// A private pipe also catches SIGKILL of the Web host. A detached reader
// avoids Tokio's blocking stdin preventing a failed child from shutting down.
pub(crate) async fn parent_closed() {
    let Ok(wire) = env::var("CCCC_WORKSPACE_CHILD") else {
        return std::future::pending::<()>().await;
    };
    let (tx, mut closed) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read(&mut [0u8]);
        let _ = tx.send(());
    });
    let Ok(home) = HomeLayout::resolve() else {
        return;
    };
    let Some(id) = env::args_os()
        .skip_while(|a| a != "--group")
        .nth(1)
        .and_then(|a| a.into_string().ok())
    else {
        return;
    };
    loop {
        tokio::select! {
            _ = &mut closed => return,
            _ = tokio::time::sleep(Duration::from_secs(2)) => {
                if !Group::open(home.clone(),&id).is_ok_and(|group|group.wire==wire) {return}
            }
        }
    }
}
