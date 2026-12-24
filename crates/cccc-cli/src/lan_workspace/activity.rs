//! The Git branch is authoritative. Keep the most recent save per branch
//! here so a disconnected watcher can discover changes on its next request.
use anyhow::Result;
use cccc_core::fs::{read_json, write_secret_json};
use notify::{RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::sync::watch;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Update {
    pub revision: String,
    pub files: Vec<String>,
    pub file_count: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preview: bool,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Activity {
    pub cursor: String,
    pub branches: BTreeMap<String, Update>,
}

fn read(path: &Path) -> Result<Activity> {
    if !path.try_exists()? {
        return Ok(Activity::default());
    }
    Ok(read_json(path)?)
}

// The caller holds the project write lock. A notification failure must not
// turn a successful commit into an ambiguous retry.
pub fn record(
    root: &Path,
    branch: &str,
    head: &str,
    base: Option<&str>,
    paths: &[(String, PathBuf)],
) {
    let target = root.join("activity.json");
    let mut activity = read(&target).unwrap_or_default();
    let mut files = Vec::new();
    let mut left = 8192usize;
    for (name, _) in paths {
        let Some(rest) = left.checked_sub(name.len()) else {
            break;
        };
        left = rest;
        files.push(name.trim_start_matches('/').into());
    }
    let preview =
        base.is_some_and(
            |parent| match super::peers::record(root, branch, parent, head, paths) {
                Ok(()) => true,
                Err(error) => {
                    eprintln!("saved {head}, preview unavailable: {error}");
                    false
                }
            },
        );
    activity.cursor = uuid::Uuid::new_v4().to_string();
    activity.branches.insert(
        branch.into(),
        Update {
            revision: head.into(),
            files,
            file_count: paths.len(),
            preview,
        },
    );
    if let Err(e) = write_secret_json(&target, &activity) {
        eprintln!("saved {head}, could not update workspace notifications: {e}")
    }
}

pub struct Feed {
    path: PathBuf,
    _watcher: Option<notify::RecommendedWatcher>,
    signal: watch::Receiver<()>,
}
impl Feed {
    pub fn new(root: &Path) -> Self {
        let (tx, signal) = watch::channel(());
        let watcher = notify::recommended_watcher(move |e: notify::Result<notify::Event>| {
            if !matches!(&e, Ok(event) if event.kind.is_access()) {
                tx.send_replace(());
            }
        })
        .and_then(|mut w| {
            w.watch(root, RecursiveMode::NonRecursive)?;
            Ok(w)
        })
        .ok();
        Self {
            path: root.join("activity.json"),
            _watcher: watcher,
            signal,
        }
    }
    pub async fn updates(&self, after: Option<String>) -> Result<Activity> {
        let mut rx = self.signal.clone();
        rx.borrow_and_update();
        let current = read(&self.path)?;
        if after.as_ref() != Some(&current.cursor) {
            return Ok(current);
        }
        if self._watcher.is_some() {
            let _ = tokio::time::timeout(Duration::from_secs(12), async {
                while rx.changed().await.is_ok() {
                    if read(&self.path).is_ok_and(|a| a.cursor != current.cursor) {
                        break;
                    }
                }
            })
            .await;
        } else {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        read(&self.path)
    }
}
