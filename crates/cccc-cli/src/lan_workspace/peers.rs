//! Sparse, read-only views of peer edits. One cache per sharing generation,
//! shared by all local watchers. Never install peer bytes in a working tree.
use super::files;
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use cccc_core::{
    actors,
    fs::{read_json, write_secret_json},
    shared_group::agents::draft_key,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

// Prefetch small files only. Explicit fetch still supports arbitrary sizes.
const SMALL: u64 = 1024 * 1024;
const PAGE: usize = 2 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
struct Index {
    revision: String,
    previous: Option<String>,
    directory: String,
    // None invalidates a formerly small file when it grows beyond SMALL.
    files: BTreeMap<String, Option<String>>,
    changed: Vec<String>,
}

#[derive(Serialize, Deserialize)]
pub struct Page {
    pub incremental: bool,
    pub files: Vec<(String, Option<(String, String)>)>,
    pub more: bool,
}

fn root(state: &Path, branch: &str) -> Result<PathBuf> {
    let actor = branch.strip_prefix("agent-").context("not a draft")?;
    ensure!(
        actor.is_ascii() && actors::validate_actor_id(actor)? == actor,
        "invalid draft"
    );
    Ok(state.join("peers").join(draft_key(actor)))
}

fn read(root: &Path) -> Result<Index> {
    let path = root.join("index.json");
    if !path.try_exists()? {
        return Ok(Index::default());
    }
    let index: Index = read_json(&path)?;
    ensure!(
        index.directory.starts_with("view-")
            && files::allowed(&index.directory)
            && !index.directory.contains('/'),
        "invalid peer cache"
    );
    Ok(index)
}

pub fn cached(state: &Path, branch: &str, revision: &str) -> Result<Option<PathBuf>> {
    let root = root(state, branch)?;
    let index = read(&root)?;
    let dir = root.join(index.directory);
    Ok((index.revision == revision && dir.is_dir()).then_some(dir))
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

// Build the next view in private. The index is the only publication point.
pub struct View {
    root: PathBuf,
    old: Index,
    next: Index,
    stage: tempfile::TempDir,
    lock: fs::File,
}

impl View {
    pub fn begin(state: &Path, branch: &str, revision: &str) -> Result<Self> {
        let root = root(state, branch)?;
        fs::create_dir_all(&root)?;
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("lock"))?;
        fs2::FileExt::try_lock_exclusive(&lock)?;
        let old = read(&root)?;
        let stage = tempfile::Builder::new().prefix("view-").tempdir_in(&root)?;
        let next = Index {
            revision: revision.into(),
            directory: stage
                .path()
                .file_name()
                .context("invalid preview directory")?
                .to_string_lossy()
                .into_owned(),
            ..Index::default()
        };
        Ok(Self {
            root,
            old,
            next,
            stage,
            lock,
        })
    }

    pub fn previous(&self) -> Option<String> {
        (!self.old.revision.is_empty()).then(|| self.old.revision.clone())
    }

    pub fn cached(&self) -> Option<PathBuf> {
        let dir = self.root.join(&self.old.directory);
        (self.old.revision == self.next.revision && dir.is_dir()).then_some(dir)
    }

    fn put(&mut self, name: String, bytes: Option<&[u8]>) -> Result<()> {
        ensure!(
            files::allowed(&name) && !self.next.files.contains_key(&name),
            "invalid peer path"
        );
        if let Some(data) = bytes {
            ensure!(data.len() as u64 <= SMALL, "oversized peer file");
            files::write_file(
                self.stage.path(),
                &name,
                &mut &data[..],
                data.len() as u64,
                0o600,
            )?;
            let path = self.stage.path().join(&name);
            let mut permissions = path.metadata()?.permissions();
            permissions.set_readonly(true);
            fs::set_permissions(path, permissions)?;
        }
        self.next.changed.push(name.clone());
        self.next.files.insert(name, bytes.map(digest));
        Ok(())
    }

    pub fn append(&mut self, page: Page) -> Result<()> {
        ensure!(!page.more || !page.files.is_empty(), "empty peer page");
        for (name, item) in page.files {
            if let Some((hash, encoded)) = item {
                let bytes = STANDARD.decode(encoded)?;
                ensure!(digest(&bytes) == hash, "invalid peer content");
                self.put(name, Some(&bytes))?;
            } else {
                self.put(name, None)?;
            }
        }
        Ok(())
    }

    pub fn finish(mut self, incremental: bool) -> Result<PathBuf> {
        if incremental {
            self.next.previous = self.previous();
            for (name, hash) in &self.old.files {
                if self.next.files.contains_key(name) {
                    continue;
                }
                if hash.is_some() {
                    ensure!(files::allowed(name), "invalid cached path");
                    let src = self.root.join(&self.old.directory).join(name);
                    let dst = self.stage.path().join(name);
                    fs::create_dir_all(dst.parent().context("invalid preview path")?)?;
                    #[cfg(unix)]
                    fs::hard_link(src, dst)?;
                    #[cfg(windows)]
                    {
                        ensure!(!dst.try_exists()?, "conflicting preview paths");
                        fs::copy(src, dst)?;
                    }
                }
                self.next.files.insert(name.clone(), hash.clone());
            }
        }
        write_secret_json(&self.root.join("index.json"), &self.next)?;
        let current = self.stage.keep();
        // Keep the preceding view for readers opening a file during a switch.
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = name.to_string_lossy();
                if name.starts_with("view-")
                    && name != self.next.directory
                    && name != self.old.directory
                {
                    // Windows refuses to unlink a file with the read-only
                    // attribute. Copies there never share file attributes.
                    #[cfg(windows)]
                    for item in walkdir::WalkDir::new(entry.path())
                        .follow_root_links(false)
                        .into_iter()
                        .flatten()
                    {
                        if item.file_type().is_file()
                            && let Ok(meta) = item.metadata()
                        {
                            let mut permissions = meta.permissions();
                            permissions.set_readonly(false);
                            let _ = fs::set_permissions(item.path(), permissions);
                        }
                    }
                    let _ = fs::remove_dir_all(entry.path());
                }
            }
        }
        // On Unix a concurrent child launch can briefly inherit the file
        // description. Release the completed view before the next save.
        let _ = fs2::FileExt::unlock(&self.lock);
        Ok(current)
    }
}

// Called under the existing project write lock, before the save notification.
// The source paths are the already validated private upload, never user paths.
pub fn record(
    state: &Path,
    branch: &str,
    base: &str,
    revision: &str,
    writes: &[(String, PathBuf)],
) -> Result<()> {
    let mut view = View::begin(state, branch, revision)?;
    let incremental = view.old.revision == base;
    for (name, path) in writes {
        let data = (path.metadata()?.len() <= SMALL)
            .then(|| fs::read(path))
            .transpose()?;
        view.put(name.trim_start_matches('/').into(), data.as_deref())?;
    }
    view.finish(incremental)?;
    Ok(())
}

// Serve only indexed paths from a committed view. A missed generation replays
// the sparse view, never an entire project or the truncated activity summary.
pub fn page(
    state: &Path,
    branch: &str,
    revision: &str,
    after: Option<&str>,
    start: usize,
) -> Result<Page> {
    let root = root(state, branch)?;
    let index = read(&root)?;
    ensure!(
        !revision.is_empty() && index.revision == revision,
        "draft changed"
    );
    let incremental = after.is_some() && index.previous.as_deref() == after;
    let names: Vec<_> = if incremental {
        index.changed.iter().collect()
    } else {
        index.files.keys().collect()
    };
    ensure!(start <= names.len(), "invalid offset");
    let mut files = vec![];
    let mut size = 0;
    for name in &names[start..] {
        ensure!(files::allowed(name), "invalid peer path");
        let item = if let Some(hash) = index.files.get(*name).context("missing preview entry")? {
            let path = root.join(&index.directory).join(name);
            let meta = path.symlink_metadata()?;
            ensure!(meta.is_file() && meta.len() <= SMALL, "invalid cached file");
            let data = fs::read(path)?;
            ensure!(digest(&data) == *hash, "changed peer content");
            size += data.len();
            Some((hash.clone(), STANDARD.encode(data)))
        } else {
            None
        };
        files.push(((*name).clone(), item));
        size += name.len() + 100;
        if size >= PAGE {
            break;
        }
    }
    Ok(Page {
        incremental,
        more: start + files.len() < names.len(),
        files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incremental_views_preserve_other_edits_and_retire_stale_small_files() -> Result<()> {
        let owner = tempfile::tempdir()?;
        let peer = tempfile::tempdir()?;
        let branch = "agent-bob-Dev_";
        let file = owner.path().join("upload");
        let save = |base, revision, name: &str, bytes: &[u8]| -> Result<()> {
            fs::write(&file, bytes)?;
            record(
                owner.path(),
                branch,
                base,
                revision,
                &[(name.into(), file.clone())],
            )
        };
        let receive = |revision, count| -> Result<PathBuf> {
            let mut view = View::begin(peer.path(), branch, revision)?;
            let page = page(
                owner.path(),
                branch,
                revision,
                view.previous().as_deref(),
                0,
            )?;
            assert_eq!(page.files.len(), count);
            let delta = page.incremental;
            view.append(page)?;
            view.finish(delta)
        };
        save("base", "a", "src/a", b"original")?;
        let first = receive("a", 1)?;
        save("a", "b", "b", b"other")?;
        let second = receive("b", 1)?;
        assert_eq!(fs::read(second.join("src/a"))?, b"original");
        assert!(first.exists());
        save("b", "c", "src/a", &vec![1; SMALL as usize + 1])?;
        let third = receive("c", 1)?;
        assert!(!third.join("src/a").exists());
        assert_eq!(fs::read(third.join("b"))?, b"other");
        assert!(!first.exists());
        let mut corrupt = View::begin(peer.path(), branch, "d")?;
        assert!(
            corrupt
                .append(Page {
                    incremental: true,
                    files: vec![("b".into(), Some(("wrong".into(), STANDARD.encode(b"new"))))],
                    more: false
                })
                .is_err()
        );
        assert_eq!(cached(peer.path(), branch, "c")?, Some(third));
        Ok(())
    }
}
