//! One-time import of pre-Git Unix workspaces. The old store is kept intact.
use super::{Layer, files, host, imported, reference, run};
use anyhow::{Context, Result, ensure};
use cccc_core::{actors, blobs, shared_group::agents::draft_key};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Stdio,
};

const PROJECT: &str = "team/project";

#[derive(Deserialize, PartialEq)]
struct Branches {
    items: Vec<Branch>,
    next_cursor: Option<String>,
}

#[derive(Deserialize, PartialEq)]
struct Branch {
    branch: String,
    commit: String,
    forked_from: Option<String>,
}

#[derive(Deserialize)]
struct Published {
    source_branch: Option<String>,
    source_commit: Option<String>,
}

fn exporter(home: &Path) -> Result<PathBuf> {
    if let Some(bin) = std::env::var_os("CCCC_LAYERFS_BIN") {
        let bin = PathBuf::from(bin);
        ensure!(
            bin.is_absolute() && bin.is_file(),
            "invalid legacy workspace exporter"
        );
        return Ok(bin);
    }
    // Previous releases installed a content-addressed copy in a private directory.
    let dir = home.join("state/tools");
    let owned = |meta: &fs::Metadata| meta.uid() == rustix::process::geteuid().as_raw();
    if let Ok(meta) = dir.symlink_metadata()
        && meta.is_dir()
        && owned(&meta)
        && meta.mode() & 0o077 == 0
    {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let Some(digest) = path
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("layerfs-"))
            else {
                continue;
            };
            let meta = path.symlink_metadata()?;
            if digest.len() == 64
                && meta.is_file()
                && owned(&meta)
                && meta.nlink() == 1
                && meta.mode() & 0o7777 == 0o500
                && blobs::digest_file(&path)?.0 == digest
            {
                return Ok(path);
            }
        }
    }
    for bin in [
        "/opt/homebrew/bin/layerfs",
        "/usr/local/bin/layerfs",
        "/usr/bin/layerfs",
    ] {
        if Path::new(bin).is_file() {
            return Ok(bin.into());
        }
    }
    anyhow::bail!(
        "legacy workspace import needs the previous exporter; set CCCC_LAYERFS_BIN to its absolute path once"
    )
}

fn visible(name: &str) -> Result<String> {
    if name == "main" {
        return Ok(name.to_owned());
    }
    let id = if let Some(encoded) = name.strip_prefix("draft-") {
        let (lower, bits) = encoded.rsplit_once('.').context("invalid draft name")?;
        ensure!(lower.len() <= 32 && lower.is_ascii(), "invalid draft name");
        let mut mask = u32::from_str_radix(bits, 16)?;
        let mut bytes = lower.as_bytes().to_vec();
        for ch in bytes.iter_mut().rev() {
            if mask & 1 != 0 {
                ch.make_ascii_uppercase()
            }
            mask >>= 1;
        }
        String::from_utf8(bytes)?
    } else {
        name.strip_prefix("agent-")
            .context("unexpected draft name")?
            .to_owned()
    };
    ensure!(
        id.is_ascii() && actors::validate_actor_id(&id)? == id && draft_key(&id) == name,
        "invalid draft name"
    );
    Ok(format!("agent-{id}"))
}

struct Exporter {
    bin: PathBuf,
    root: PathBuf,
}

impl Exporter {
    fn call(&self, args: &[&str]) -> Result<Vec<u8>> {
        let out = cccc_runtime::background_command(&self.bin)
            .args(args)
            .arg("--json")
            .env_clear()
            .current_dir(&self.root)
            .env("LAYERFS_ROOT", &self.root)
            .env("LAYERFS_CALLER", "owner")
            .env("HOME", &self.root)
            .env("PATH", "/usr/bin:/bin")
            .stdin(Stdio::null())
            .output()?;
        ensure!(
            out.status.success(),
            "previous workspace exporter failed during {} {}",
            args[0],
            args[1]
        );
        Ok(out.stdout)
    }

    fn heads(&self) -> Result<Branches> {
        let branches: Branches = serde_json::from_slice(
            &self.call(&["branch", "list", PROJECT, "--detail", "--limit", "300"])?,
        )?;
        ensure!(
            branches.next_cursor.is_none() && branches.items.iter().all(|b| imported(&b.commit)),
            "invalid previous workspace heads"
        );
        Ok(branches)
    }
}

impl Layer {
    pub async fn migrate(&self, home: &Path) -> Result<()> {
        if self.repo().try_exists()? || !self.root.join("home").try_exists()? {
            return Ok(());
        }
        let old = Exporter {
            root: self.root.clone(),
            bin: exporter(home)?,
        };
        let layer = self.clone();
        tokio::task::spawn_blocking(move || layer.import_heads(&old))
            .await?
            .context("legacy workspace import")
    }

    fn import_heads(&self, old: &Exporter) -> Result<()> {
        let _lock = files::ProjectWriteLock::acquire(&self.root)?;
        if self.repo().try_exists()? {
            return Ok(());
        }
        let branches = old.heads()?;
        let main = branches
            .items
            .iter()
            .find(|b| b.branch == "main")
            .context("missing shared main")?;
        let published: Published = serde_json::from_slice(&old.call(&[
            "commit",
            "get",
            PROJECT,
            &main.commit,
            "--detail",
        ])?)?;
        let tmp = tempfile::tempdir_in(&self.root)?;
        let git = Layer {
            bin: self.bin.clone(),
            root: tmp.path().to_owned(),
        };
        git.create_repo()?;
        let mut ids = BTreeMap::new();
        let mut expected = BTreeMap::new();
        for b in std::iter::once(main).chain(branches.items.iter().filter(|b| b.branch != "main")) {
            let name = visible(&b.branch)?;
            ensure!(
                expected.insert(name.clone(), b.commit.clone()).is_none(),
                "ambiguous workspace branch"
            );
            if !ids.contains_key(&b.commit) {
                let stage = tempfile::tempdir_in(tmp.path())?;
                let src = stage.path().join("snapshot");
                old.call(&[
                    "project",
                    "export",
                    PROJECT,
                    src.to_str().context("invalid export directory")?,
                    "--branch",
                    &b.branch,
                    "--at",
                    &b.commit,
                ])?;
                // Never attach an unrelated draft to the current main. This keeps
                // the fast-forward check meaningful even after several publications.
                let follows = b.forked_from.as_ref() == Some(&main.commit)
                    || (published.source_branch.as_deref() == Some(b.branch.as_str())
                        && published.source_commit.as_deref().is_some_and(|id| {
                            imported(id)
                                && old
                                    .call(&["commit", "get", PROJECT, id, "--branch", &b.branch])
                                    .is_ok()
                        }));
                let parent = if follows {
                    ids.get(&main.commit).map(String::as_str)
                } else {
                    None
                };
                let tree = git.write_tree(None, &src, &mut Vec::new())?;
                let head = git.commit_tree(&tree, parent, &format!("Import {}", b.commit))?;
                let check = stage.path().join("check");
                fs::create_dir(&check)?;
                host::export_revision(&git.bin, &git.repo(), &head, &check)?;
                ensure!(
                    files::hashes(&check)? == files::hashes(&src)?,
                    "workspace import changed files"
                );
                run(git.git().args([
                    "update-ref",
                    &format!("refs/imported/{}", b.commit),
                    &head,
                    "",
                ]))?;
                ids.insert(b.commit.clone(), head);
            }
            run(git
                .git()
                .args(["update-ref", &reference(&name), &ids[&b.commit], ""]))?;
        }
        ensure!(
            git.branches()? == expected && old.heads()? == branches,
            "workspace heads changed during import"
        );
        fs::rename(git.repo(), self.repo())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn old_checkout_can_resume_only_at_the_imported_head() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let git = Layer {
            bin: host::git_bin()?,
            root: tmp.path().to_owned(),
        };
        let seed = tempfile::tempdir()?;
        let first = git.init(seed.path()).await?;
        let old = format!("32{first}");
        run(git
            .git()
            .args(["update-ref", &format!("refs/imported/{old}"), &first]))?;
        let actor = "alice-Dev_";
        let branch = visible(&draft_key(actor))?;
        assert_eq!(branch, "agent-alice-Dev_");
        assert_eq!(git.fork(actor, &branch).await?, old);
        fs::write(seed.path().join("offline.txt"), "saved")?;
        let next = git.apply(actor, &branch, &old, seed.path()).await?;
        assert!(git.apply(actor, &branch, &old, seed.path()).await.is_err());
        assert_eq!(git.publish(&branch, &next, &old).await?, next);
        Ok(())
    }
}
