//! Read committed blobs only. Checking out or archiving a worktree can run
//! repository-configured filters, even if its hooks have been disabled.
use super::super::files;
use anyhow::{Context, Result, ensure};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[cfg(windows)]
use std::path::{Component, Prefix};

#[cfg(unix)]
pub(crate) fn checked_git_bin(path: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    ensure!(path.is_absolute(), "expected an absolute Git path");
    let resolved = path.canonicalize()?;
    let meta = resolved.metadata()?;
    ensure!(
        meta.is_file() && meta.permissions().mode() & 0o111 != 0,
        "Git is not executable"
    );
    Ok(resolved)
}

#[cfg(unix)]
pub(crate) fn discover() -> Result<PathBuf> {
    // Do not search a shared project or its local PATH for an executable.
    [
        "/opt/homebrew/bin/git",
        "/usr/local/bin/git",
        "/usr/bin/git",
        "/bin/git",
    ]
    .into_iter()
    .find_map(|path| checked_git_bin(Path::new(path)).ok())
    .context("install Git to share a project")
}

#[cfg(windows)]
fn local_drive(path: &Path) -> bool {
    path.is_absolute()
        && matches!(
            path.components().next(),
            Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        )
}

#[cfg(windows)]
pub(crate) fn checked_git_bin(path: &Path) -> Result<PathBuf> {
    // Never dispatch a batch shim, a drive-relative name or a network path.
    let git = |p: &Path| {
        p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("git.exe"))
    };
    ensure!(
        local_drive(path) && git(path) && path.symlink_metadata()?.is_file(),
        "expected an absolute local Git for Windows git.exe"
    );
    let resolved = path.canonicalize()?;
    ensure!(
        local_drive(&resolved) && git(&resolved),
        "invalid Git for Windows path"
    );
    Ok(resolved)
}

#[cfg(windows)]
pub(crate) fn discover() -> Result<PathBuf> {
    use std::env;
    let installed = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
        .into_iter()
        .filter_map(env::var_os)
        .map(PathBuf::from)
        .chain(env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs")))
        .flat_map(|parent| {
            [
                parent.join("Git/cmd/git.exe"),
                parent.join("Git/bin/git.exe"),
            ]
        });
    // A portable Git installation may be on PATH. Do not search the current
    // project or accept an arbitrary standalone executable from it.
    let portable = env::var_os("PATH")
        .into_iter()
        .flat_map(|value| env::split_paths(&value).collect::<Vec<_>>())
        .filter(|dir| {
            local_drive(dir)
                && dir
                    .file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("cmd") || n.eq_ignore_ascii_case("bin"))
        })
        .filter(|dir| {
            dir.parent().is_some_and(|p| {
                p.join("mingw64/libexec/git-core").is_dir()
                    || p.join("mingw32/libexec/git-core").is_dir()
            })
        })
        .map(|dir| dir.join("git.exe"));
    installed
        .chain(portable)
        .find_map(|p| checked_git_bin(&p).ok())
        .context("install Git for Windows to share a project")
}

pub(crate) fn command(bin: &Path, root: &Path) -> Command {
    let bin = cccc_runtime::compatible_path(bin);
    let mut cmd = cccc_runtime::background_command(bin);
    cmd.env_clear();
    #[cfg(windows)]
    {
        for key in ["SystemRoot", "WINDIR", "SystemDrive", "TEMP", "TMP"] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        // Load Git in its installation directory. Only change to the
        // source directory once the executable and its DLLs are loaded.
        if let Some(dir) = bin.parent() {
            cmd.current_dir(dir).env("PATH", dir);
        }
        cmd.env("NoDefaultCurrentDirectoryInExePath", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .arg("-c")
            .arg("core.longpaths=true");
    }
    #[cfg(unix)]
    cmd.env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_GLOBAL", "/dev/null");
    cmd.env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .arg("-C")
        .arg(cccc_runtime::compatible_path(root))
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.autocrlf=false",
            "-c",
        ])
        // A regular executable can never contain a hooks directory.
        .arg(format!("core.hooksPath={}", bin.display()));
    cmd
}

pub(super) fn export(root: &Path, dest: &Path) -> Result<()> {
    ensure!(
        root.is_absolute() && root.join(".git").exists(),
        "select a Git project root"
    );
    let bin = discover()?;
    // A new repository with no refs has no committed files to seed.
    if command(&bin, root)
        .args(["show-ref", "--head", "--quiet"])
        .output()?
        .status
        .code()
        == Some(1)
    {
        return Ok(());
    }
    export_revision(&bin, root, "HEAD", dest)
}

pub(crate) fn export_revision(bin: &Path, root: &Path, revision: &str, dest: &Path) -> Result<()> {
    ensure!(
        revision == "HEAD"
            || matches!(revision.len(), 40 | 64) && revision.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid Git revision"
    );
    ensure!(
        root.is_absolute() && dest.symlink_metadata()?.is_dir(),
        "invalid export directory"
    );
    let git = || command(bin, root);
    let tree = git()
        .args(["ls-tree", "-rz", "--full-tree", revision])
        .output()?;
    ensure!(
        tree.status.success(),
        "the active project needs a committed Git HEAD"
    );
    let mut files = Vec::new();
    let mut requests = tempfile::tempfile()?;
    for row in tree.stdout.split(|b| *b == 0).filter(|s| !s.is_empty()) {
        let (meta, name) = std::str::from_utf8(row)?
            .split_once('\t')
            .context("invalid Git path")?;
        let Some((mode, oid)) = meta.split_once(" blob ") else {
            continue;
        };
        if !matches!(mode, "100644" | "100755") || !files::allowed(name) {
            continue;
        }
        writeln!(requests, "{oid}")?;
        files.push((oid, name, mode == "100755"));
    }
    if files.is_empty() {
        return Ok(());
    }
    io::Seek::rewind(&mut requests)?;
    let mut child = git()
        .args(["cat-file", "--batch"])
        .stdin(requests)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let result = (|| -> Result<()> {
        let mut out = BufReader::new(child.stdout.take().context("missing Git output")?);
        for (oid, name, executable) in files {
            let mut header = String::new();
            out.read_line(&mut header)?;
            let size: u64 = header
                .trim_end()
                .strip_prefix(&format!("{oid} blob "))
                .context("missing Git blob")?
                .parse()?;
            files::write_file(
                dest,
                name,
                &mut out.by_ref().take(size),
                size,
                if executable { 0o700 } else { 0o600 },
            )?;
            let mut newline = [0];
            out.read_exact(&mut newline)?;
            ensure!(newline == [b'\n'], "invalid Git blob");
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    ensure!(status.success(), "Git export failed");
    Ok(())
}
