//! Shared folder storage on all platforms. Only the owner's private
//! bare repository changes. No checkout, hooks, filters, remotes or user index.
use super::{activity, files, host};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use walkdir::WalkDir;

#[cfg(unix)]
#[path = "migration.rs"]
mod migration;

pub type Versions = (Vec<PathBuf>, BTreeMap<String, (String, usize)>);

#[derive(Clone)]
pub struct Layer {
    pub bin: PathBuf,
    pub root: PathBuf,
}

// Encode user-facing names, including case, independently of NTFS ref names.
fn reference(branch: &str) -> String {
    if branch == "main" {
        return "refs/heads/main".into();
    }
    let mut suffix = String::new();
    for b in branch.bytes() {
        use std::fmt::Write;
        let _ = write!(suffix, "{b:02x}");
    }
    format!("refs/heads/d-{suffix}")
}

fn imported(id: &str) -> bool {
    id.len() == 66 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn revision(id: &str) -> Result<&str> {
    ensure!(
        id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid workspace revision"
    );
    Ok(id)
}

fn run(cmd: &mut Command) -> Result<Vec<u8>> {
    let output = cmd.output()?;
    ensure!(
        output.status.success(),
        "Git workspace operation failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output.stdout)
}

fn oid(cmd: &mut Command) -> Result<String> {
    Ok(revision(std::str::from_utf8(&run(cmd)?)?.trim())?.to_owned())
}

impl Layer {
    #[cfg(windows)]
    pub async fn migrate(&self, _home: &Path) -> Result<()> {
        Ok(())
    }

    fn repo(&self) -> PathBuf {
        self.root.join("history.git")
    }

    fn git(&self) -> Command {
        let mut cmd = host::git_command(&self.bin, &self.repo());
        cmd.arg("--git-dir=.")
            .args(["-c", "core.ignorecase=false", "-c", "core.quotePath=false"])
            .env("GIT_AUTHOR_NAME", "4C")
            .env("GIT_AUTHOR_EMAIL", "workspace@localhost")
            .env("GIT_COMMITTER_NAME", "4C")
            .env("GIT_COMMITTER_EMAIL", "workspace@localhost")
            .stdin(Stdio::null());
        cmd
    }

    // Old checkouts and in-flight edits still address their exact original head.
    fn resolve(&self, id: &str) -> Result<String> {
        if imported(id) {
            return oid(self
                .git()
                .args(["rev-parse", "--verify", &format!("refs/imported/{id}")]));
        }
        Ok(revision(id)?.to_owned())
    }

    fn branches(&self) -> Result<BTreeMap<String, String>> {
        let output = run(self.git().args([
            "for-each-ref",
            "--format=%(refname:strip=2) %(objectname)",
            "refs/heads/",
            "refs/imported/",
        ]))?;
        let mut aliases = BTreeMap::new();
        let mut heads = BTreeMap::new();
        for row in std::str::from_utf8(&output)?.lines() {
            let (name, head) = row.split_once(' ').context("invalid branch")?;
            if imported(name) {
                aliases.insert(revision(head)?, name);
                continue;
            }
            let name = if name == "main" {
                "main".into()
            } else {
                let hex = name.strip_prefix("d-").context("unknown workspace ref")?;
                ensure!(
                    hex.is_ascii() && hex.len() % 2 == 0,
                    "invalid workspace ref"
                );
                let bytes = (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
                    .collect::<Result<Vec<_>, _>>()?;
                String::from_utf8(bytes)?
            };
            heads.insert(name, revision(head)?.to_owned());
        }
        for head in heads.values_mut() {
            if let Some(alias) = aliases.get(head.as_str()) {
                *head = (*alias).to_owned();
            }
        }
        Ok(heads)
    }

    pub async fn heads(&self) -> Result<BTreeMap<String, String>> {
        let layer = self.clone();
        tokio::task::spawn_blocking(move || layer.branches()).await?
    }

    /// Export the main version and each earlier one that a draft builds on, oldest first,
    /// with the last version and the base of every draft. Drafts themselves stay with
    /// their authors.
    pub fn versions(&self, dest: &Path) -> Result<Versions> {
        let _lock = files::ProjectWriteLock::acquire(&self.root)?;
        let mut heads = self.branches()?;
        let main = self.resolve(&heads.remove("main").context("missing main")?)?;
        let mut bases = BTreeMap::new();
        for (branch, head) in heads {
            let Some(agent) = branch.strip_prefix("agent-") else {
                continue;
            };
            let found = self
                .git()
                .args(["merge-base", &main, &self.resolve(&head)?])
                .output()?;
            // Without a common version the author's files count as new.
            if found.status.success() {
                let base = revision(std::str::from_utf8(&found.stdout)?.trim())?.to_owned();
                bases.insert(agent.to_owned(), (head, base));
            }
        }
        // Every base is an ancestor of the main version, which has one line of history.
        let mut order = Vec::new();
        for id in bases.values().map(|(_, base)| base).chain([&main]) {
            let count = run(self.git().args(["rev-list", "--count", id]))?;
            order.push((
                std::str::from_utf8(&count)?.trim().parse::<u64>()?,
                id.clone(),
            ));
        }
        order.sort();
        order.dedup();
        let mut folders = Vec::new();
        for (at, (_, id)) in order.iter().enumerate() {
            let folder = dest.join(at.to_string());
            std::fs::create_dir(&folder)?;
            host::export_revision(&self.bin, &self.repo(), id, &folder)?;
            folders.push(folder);
        }
        let drafts = bases
            .into_iter()
            .filter_map(|(agent, (head, base))| {
                let at = order.iter().position(|(_, id)| *id == base)?;
                Some((agent, (head, at)))
            })
            .collect();
        Ok((folders, drafts))
    }

    fn create_repo(&self) -> Result<()> {
        let repo = self.repo();
        if !repo.try_exists()? {
            std::fs::create_dir(&repo)?;
            run(host::git_command(&self.bin, &repo).args([
                "init",
                "--bare",
                "--initial-branch=main",
                "--object-format=sha256",
                "--template=",
                ".",
            ]))
            .context("initialize Git workspace with SHA-256 support")?;
        }
        Ok(())
    }

    pub async fn init(&self, source: &Path) -> Result<String> {
        let (layer, source) = (self.clone(), source.to_owned());
        tokio::task::spawn_blocking(move || {
            let _lock = files::ProjectWriteLock::acquire(&layer.root)?;
            let temp = tempfile::tempdir_in(&layer.root)?;
            let seed = temp.path().join("seed");
            files::copy_seed(&source, &seed).context("stage initial project")?;
            layer.create_repo()?;
            ensure!(
                !layer.branches()?.contains_key("main"),
                "workspace already initialized"
            );
            layer
                .save("main", None, &seed)
                .context("commit initial project")
        })
        .await?
    }

    pub async fn export(&self, _branch: &str, at: &str, dest: &Path) -> Result<()> {
        let (layer, at, dest) = (self.clone(), at.to_owned(), dest.to_owned());
        tokio::task::spawn_blocking(move || {
            std::fs::create_dir(&dest)?;
            host::export_revision(&layer.bin, &layer.repo(), &layer.resolve(&at)?, &dest)
        })
        .await?
    }

    pub async fn fork(&self, _agent: &str, branch: &str) -> Result<String> {
        let _lock = files::ProjectWriteLock::acquire(&self.root)?;
        let main = self.branches()?.remove("main").context("missing main")?;
        run(self
            .git()
            .args(["update-ref", &reference(branch), &self.resolve(&main)?, ""]))?;
        Ok(main)
    }

    pub async fn apply(
        &self,
        _agent: &str,
        branch: &str,
        base: &str,
        changes: &Path,
    ) -> Result<String> {
        let (layer, branch, base, changes) = (
            self.clone(),
            branch.to_owned(),
            base.to_owned(),
            changes.to_owned(),
        );
        tokio::task::spawn_blocking(move || {
            let _lock = files::ProjectWriteLock::acquire(&layer.root)?;
            ensure!(
                layer.branches()?.get(&branch) == Some(&base),
                "branch moved while offline"
            );
            layer.save(&branch, Some(&base), &changes)
        })
        .await?
    }

    // Hash byte-for-byte with one Git invocation for the whole batch. Build a
    // temporary index from the supplied revision, then compare-and-swap its ref.
    fn write_tree(
        &self,
        base: Option<&str>,
        changes: &Path,
        writes: &mut Vec<(String, PathBuf)>,
    ) -> Result<String> {
        let mut names = tempfile::tempfile_in(&self.root)?;
        for item in WalkDir::new(changes).follow_root_links(false) {
            let item = item?;
            if item.file_type().is_dir() {
                continue;
            }
            let path = item.into_path();
            let name = files::relative_name(path.strip_prefix(changes)?)?;
            ensure!(
                files::allowed(&name) && path.symlink_metadata()?.is_file(),
                "invalid change path"
            );
            let full = cccc_runtime::compatible_path(&path)
                .to_str()
                .context("invalid checkout path")?;
            ensure!(!full.contains(['\r', '\n']), "invalid checkout path");
            writeln!(names, "{full}")?;
            writes.push((format!("/{name}"), path));
        }
        ensure!(base.is_none() || !writes.is_empty(), "empty save");
        names.rewind()?;
        let output = run(self
            .git()
            .args(["hash-object", "-w", "--no-filters", "--stdin-paths"])
            .stdin(names))?;
        let mut ids = std::str::from_utf8(&output)?.lines();
        let mut entries = tempfile::tempfile_in(&self.root)?;
        for (path, file) in writes.iter() {
            let id = revision(ids.next().context("missing Git object")?)?;
            let mode = if files::executable(file)? {
                "100755"
            } else {
                "100644"
            };
            write!(entries, "{mode} {id}\t{}\0", &path[1..])?;
        }
        ensure!(ids.next().is_none(), "unexpected Git object");
        entries.rewind()?;
        let temp = tempfile::tempdir_in(&self.root)?;
        let index = temp.path().join("index");
        let indexed = || {
            let mut cmd = self.git();
            cmd.env("GIT_INDEX_FILE", cccc_runtime::compatible_path(&index));
            cmd
        };
        if let Some(parent) = base {
            run(indexed().args(["read-tree", parent]))?;
        }
        run(indexed()
            .args(["update-index", "-z", "--index-info"])
            .stdin(entries))?;
        oid(indexed().arg("write-tree"))
    }

    fn commit_tree(&self, tree: &str, parent: Option<&str>, message: &str) -> Result<String> {
        let mut commit = self.git();
        commit.args(["commit-tree", tree, "-m", message]);
        if let Some(parent) = parent {
            commit.args(["-p", parent]);
        }
        oid(&mut commit)
    }

    fn save(&self, branch: &str, base: Option<&str>, changes: &Path) -> Result<String> {
        let parent = base.map(|id| self.resolve(id)).transpose()?;
        let mut writes = Vec::new();
        let tree = self.write_tree(parent.as_deref(), changes, &mut writes)?;
        let head = self.commit_tree(&tree, parent.as_deref(), "Save workspace")?;
        run(self.git().args([
            "update-ref",
            &reference(branch),
            &head,
            parent.as_deref().unwrap_or(""),
        ]))?;
        if base.is_some() {
            activity::record(&self.root, branch, &head, base, &writes);
        }
        Ok(head)
    }

    pub async fn publish(&self, branch: &str, at: &str, expected: &str) -> Result<String> {
        let _lock = files::ProjectWriteLock::acquire(&self.root)?;
        let heads = self.branches()?;
        ensure!(
            heads.get(branch).is_some_and(|h| h == at)
                && heads.get("main").is_some_and(|h| h == expected),
            "stale review; refresh the diff"
        );
        let from = self.resolve(expected)?;
        let to = self.resolve(at)?;
        if !self
            .git()
            .args(["merge-base", "--is-ancestor", &from, &to])
            .status()?
            .success()
        {
            bail!("branch publish: Conflict")
        }
        run(self
            .git()
            .args(["update-ref", "refs/heads/main", &to, &from]))?;
        activity::record(&self.root, "main", at, None, &[]);
        Ok(at.into())
    }

    pub async fn review(&self, expected: &str, at: &str) -> Result<(Vec<String>, String, bool)> {
        let (layer, expected, at) = (self.clone(), expected.to_owned(), at.to_owned());
        tokio::task::spawn_blocking(move || {
            let expected = layer.resolve(&expected)?;
            let at = layer.resolve(&at)?;
            let diff = || {
                let mut cmd = layer.git();
                cmd.args([
                    "diff",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-renames",
                    "--no-color",
                    &expected,
                    &at,
                ]);
                cmd
            };
            let names = run(diff().args(["--name-only", "-z", "--"]))?;
            let mut paths = std::str::from_utf8(&names)?.split_terminator('\0');
            let files = paths.by_ref().take(100).map(str::to_owned).collect();
            let mut child = diff().arg("--").stdout(Stdio::piped()).spawn()?;
            let mut bytes = Vec::new();
            let mut stream = child.stdout.take().context("missing Git diff")?;
            const LIMIT: usize = 96 * 1024;
            stream
                .by_ref()
                .take((LIMIT + 1) as u64)
                .read_to_end(&mut bytes)?;
            let truncated = bytes.len() > LIMIT || paths.next().is_some();
            if bytes.len() > LIMIT {
                let _ = child.kill();
            }
            let status = child.wait()?;
            ensure!(status.success() || bytes.len() > LIMIT, "Git diff failed");
            bytes.truncate(LIMIT);
            Ok((
                files,
                String::from_utf8_lossy(&bytes).into_owned(),
                truncated,
            ))
        })
        .await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn blank_group_can_publish_its_first_file() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let layer = Layer {
            bin: host::git_bin()?,
            root: tmp.path().join("store"),
        };
        let seed = tmp.path().join("empty");
        std::fs::create_dir(&layer.root)?;
        std::fs::create_dir(&seed)?;
        let base = layer.init(&seed).await?;
        layer.fork("a", "agent-a").await?;
        std::fs::write(seed.join("README.md"), "hello")?;
        let draft = layer.apply("a", "agent-a", &base, &seed).await?;
        layer.publish("agent-a", &draft, &base).await?;
        Ok(())
    }

    #[tokio::test]
    async fn independent_drafts_publish_only_reviewed_descendants() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let layer = Layer {
            bin: host::git_bin()?,
            root: tmp.path().join("private store"),
        };
        let seed = tmp.path().join("seed");
        std::fs::create_dir(&layer.root)?;
        std::fs::create_dir(&seed)?;
        let file = seed.join("示例 file.txt");
        std::fs::write(&file, "before\n")?;
        std::fs::write(seed.join("data.bin"), [0, 255, 13, 10])?;
        let base = layer.init(&seed).await?;
        for name in ["agent-A", "agent-a"] {
            layer.fork(name, name).await?;
        }
        assert_eq!(layer.heads().await?.len(), 3);
        std::fs::write(&file, "approved\n")?;
        let a = layer.apply("A", "agent-A", &base, &seed).await?;
        let (paths, diff, truncated) = layer.review(&base, &a).await?;
        assert!(!truncated && diff.contains("+approved"));
        assert_eq!(paths, ["示例 file.txt"]);
        assert!(layer.publish("agent-A", &base, &base).await.is_err());
        std::fs::write(&file, "other\n")?;
        let b = layer.apply("a", "agent-a", &base, &seed).await?;
        let main = layer.publish("agent-A", &a, &base).await?;
        assert!(layer.publish("agent-a", &b, &main).await.is_err());
        let dest = tmp.path().join("result");
        layer.export("main", &main, &dest).await?;
        assert_eq!(std::fs::read(dest.join("示例 file.txt"))?, b"approved\n");
        assert_eq!(std::fs::read(dest.join("data.bin"))?, [0, 255, 13, 10]);
        Ok(())
    }

    #[tokio::test]
    async fn versions_come_with_the_base_of_every_draft() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let layer = Layer {
            bin: host::git_bin()?,
            root: tmp.path().to_owned(),
        };
        let write = |text: &str| -> Result<tempfile::TempDir> {
            let dir = tempfile::tempdir()?;
            std::fs::write(dir.path().join("a"), text)?;
            Ok(dir)
        };
        let first = layer.init(write("1")?.path()).await?;
        layer.fork("old", "agent-old").await?;
        layer.fork("bob", "agent-bob").await?;
        let next = layer
            .apply("bob", "agent-bob", &first, write("2")?.path())
            .await?;
        layer.publish("agent-bob", &next, &first).await?;
        let last = layer
            .apply("bob", "agent-bob", &next, write("3")?.path())
            .await?;
        let out = tempfile::tempdir()?;
        let (folders, drafts) = layer.versions(out.path())?;
        let texts: Vec<_> = folders
            .iter()
            .map(|dir| std::fs::read_to_string(dir.join("a")))
            .collect::<std::io::Result<_>>()?;
        assert_eq!(texts, ["1", "2"]);
        assert_eq!(drafts["old"], (first, 0));
        assert_eq!(drafts["bob"], (last, 1));
        Ok(())
    }
}
