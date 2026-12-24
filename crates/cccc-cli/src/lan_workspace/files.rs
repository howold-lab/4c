//! Stream regular files from a clean project export. Never extract archive metadata or links.
use anyhow::{Context, Result, ensure};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
#[cfg(unix)]
use rustix::fs::{Mode, OFlags, RenameFlags, open, openat, renameat_with};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Seek, Write},
    path::Path,
};
#[cfg(unix)]
use std::{
    fs::{self, Permissions},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
};
use walkdir::WalkDir;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::{executable, mark_executable};

#[cfg(unix)]
pub fn executable(path: &Path) -> Result<bool> {
    Ok(path.metadata()?.mode() & 0o111 != 0)
}

pub fn relative_name(path: &Path) -> Result<String> {
    let name = path.to_str().context("expected UTF-8 path")?;
    #[cfg(windows)]
    let result = name.replace('\\', "/");
    #[cfg(unix)]
    let result = name.to_owned();
    Ok(result)
}

pub type Hashes = BTreeMap<String, String>;
#[cfg(unix)]
const DIRECTORY: OFlags = OFlags::DIRECTORY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

// Serve and publish run in separate processes. Keep the reviewed draft head
// stable until publication has either completed or failed.
pub(super) struct ProjectWriteLock(File);

impl ProjectWriteLock {
    pub(super) fn acquire(root: &Path) -> Result<Self> {
        let lock = cccc_core::fs::try_exclusive_lock(&root.join("write.lock"))?
            .context("project busy; retry the operation")?;
        Ok(Self(lock))
    }
}

impl Drop for ProjectWriteLock {
    fn drop(&mut self) {
        // A concurrent fork can hold a duplicate descriptor until exec.
        let _ = fs2::FileExt::unlock(&self.0);
    }
}

pub fn require_space(path: &Path, bytes: u64) -> Result<()> {
    let available = fs2::available_space(path)?;
    if available < bytes {
        #[cfg(unix)]
        let err = io::Error::from(rustix::io::Errno::NOSPC);
        #[cfg(windows)]
        let err =
            io::Error::from_raw_os_error(windows_sys::Win32::Foundation::ERROR_DISK_FULL as i32);
        return Err(err).with_context(|| {
            format!(
                "insufficient space in {}: need {bytes} bytes, {available} available",
                path.display()
            )
        });
    }
    Ok(())
}

pub use cccc_core::workspace_names::{allowed, allowed_path};

// Check directory spelling too, even on case-sensitive hosts.
fn check_name(seen: &mut BTreeMap<String, String>, name: &str) -> Result<()> {
    ensure!(allowed(name), "unsafe project path: {name}");
    for (i, _) in name.match_indices('/') {
        let dir = &name[..=i];
        ensure!(
            !seen.contains_key(&name[..i].to_lowercase()),
            "file conflicts with directory: {dir}"
        );
        ensure!(
            seen.entry(dir.to_lowercase())
                .or_insert_with(|| dir.to_owned())
                == dir,
            "conflicting directories: {dir}"
        );
    }
    ensure!(
        !seen.contains_key(&format!("{name}/").to_lowercase())
            && seen.insert(name.to_lowercase(), name.to_owned()).is_none(),
        "duplicate project path: {name}"
    );
    Ok(())
}

fn visit(
    root: &Path,
    only: Option<&[String]>,
    baseline: Option<&Hashes>,
    mut consume: impl FnMut(&str, &mut File, u64, u32) -> Result<()>,
) -> Result<()> {
    #[cfg(unix)]
    let base = open(root.components().as_path(), DIRECTORY, Mode::empty())?;
    #[cfg(windows)]
    let _root = windows::pin_root(root)?;
    let mut seen = BTreeMap::new();
    let mut one = |name: &str| -> Result<()> {
        check_name(&mut seen, name)?;
        #[cfg(unix)]
        {
            // Re-open every component relative to the pinned root without following links.
            let mut parts = name.split('/');
            let leaf = parts.next_back().context("missing file name")?;
            let mut dir = None;
            for part in parts {
                dir = Some(openat(
                    dir.as_ref().unwrap_or(&base),
                    part,
                    DIRECTORY,
                    Mode::empty(),
                )?);
            }
            let mut file = File::from(openat(
                dir.as_ref().unwrap_or(&base),
                leaf,
                OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )?);
            let meta = file.metadata()?;
            ensure!(
                meta.is_file() && meta.nlink() == 1,
                "invalid project file: {name}"
            );
            consume(name, &mut file, meta.len(), mode(meta.mode()))?;
            // Editors may atomically replace the pathname while the old fd is being read.
            let after = root.join(name).symlink_metadata()?;
            ensure!(
                after.nlink() == 1
                    && after.dev() == meta.dev()
                    && after.ino() == meta.ino()
                    && after.len() == meta.len()
                    && after.mode() == meta.mode()
                    && after.ctime() == meta.ctime()
                    && after.ctime_nsec() == meta.ctime_nsec()
                    && after.modified()? == meta.modified()?,
                "file changed: {name}"
            );
        }
        #[cfg(windows)]
        {
            let _parents = windows::pin_parents(root, name, false)?;
            let path = root.join(name);
            let mut file = windows::open_file(&path)?;
            let meta = file.metadata()?;
            let exec = executable(&path)?;
            consume(
                name,
                &mut file,
                meta.len(),
                if exec { 0o755 } else { 0o644 },
            )?;
            let after = file.metadata()?;
            ensure!(
                after.len() == meta.len()
                    && after.modified()? == meta.modified()?
                    && executable(&path)? == exec
                    && winapi_util::file::information(&file)?.number_of_links() == 1,
                "file changed: {name}"
            );
        }
        Ok(())
    };
    if let Some(names) = only {
        for name in names.iter().collect::<BTreeSet<_>>() {
            one(name)?;
        }
        return Ok(());
    }
    let mut entries = WalkDir::new(root)
        .follow_root_links(false)
        .sort_by_file_name()
        .min_depth(1)
        .into_iter();
    while let Some(entry) = entries.next() {
        let entry = entry?;
        let name = relative_name(entry.path().strip_prefix(root)?)?;
        if entry.file_type().is_dir() {
            if !allowed_path(&name, true) {
                entries.skip_current_dir();
            } else {
                #[cfg(windows)]
                windows::directory(entry.path())?;
            }
            continue;
        }
        // Git exports carry vendored source. Do not upload a dependency cache
        // that a build creates later in an agent's writable checkout.
        if !allowed(&name)
            || baseline.is_some_and(|known| {
                name.split('/').any(|p| p.eq_ignore_ascii_case("vendor"))
                    && !known.contains_key(&name)
            })
        {
            continue;
        }
        ensure!(
            entry.file_type().is_file(),
            "links and special files refused: {name}"
        );
        one(&name)?;
    }
    Ok(())
}

#[cfg(unix)]
fn mode(bits: u32) -> u32 {
    if bits & 0o111 != 0 { 0o755 } else { 0o644 }
}

pub fn hashes(root: &Path) -> Result<Hashes> {
    hash_files(root, None, None)
}

pub fn draft_hashes(root: &Path, baseline: &Hashes) -> Result<Hashes> {
    hash_files(root, None, Some(baseline))
}

pub fn hashes_for(root: &Path, names: &[String]) -> Result<Hashes> {
    hash_files(root, Some(names), None)
}

fn hash_files(root: &Path, only: Option<&[String]>, baseline: Option<&Hashes>) -> Result<Hashes> {
    let mut hashes = Hashes::new();
    visit(root, only, baseline, |name, file, size, mode| {
        let mut hash = Sha256::new();
        hash.update(mode.to_be_bytes());
        ensure!(io::copy(file, &mut hash)? == size, "file changed: {name}");
        hashes.insert(name.to_owned(), format!("{:x}", hash.finalize()));
        Ok(())
    })?;
    Ok(hashes)
}

pub fn pack(root: &Path, dest: &mut File, only: Option<&[String]>) -> Result<()> {
    pack_files(root, dest, only, None)
}

pub fn pack_checked(
    root: &Path,
    dest: &mut File,
    changes: &[String],
    expected: &Hashes,
) -> Result<()> {
    pack_files(root, dest, Some(changes), Some(expected))
}

// Hash the bytes actually sent, including the same executable flag used by hash_files.
struct CheckedReader<R> {
    inner: R,
    hash: Sha256,
}

impl<R: Read> Read for CheckedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }
}

fn pack_files(
    root: &Path,
    dest: &mut File,
    only: Option<&[String]>,
    expected: Option<&Hashes>,
) -> Result<()> {
    dest.rewind()?;
    dest.set_len(0)?;
    let writer = BufWriter::new(&mut *dest);
    let mut archive = tar::Builder::new(GzEncoder::new(writer, Compression::fast()));
    visit(root, only, None, |name, file, size, mode| {
        let mut header = tar::Header::new_gnu();
        header.set_size(size);
        header.set_mode(mode);
        let mut data = file.take(size);
        if let Some(expected) = expected {
            let mut reader = CheckedReader {
                inner: &mut data,
                hash: Sha256::new_with_prefix(mode.to_be_bytes()),
            };
            archive.append_data(&mut header, name, &mut reader)?;
            let actual = format!("{:x}", reader.hash.finalize());
            ensure!(
                expected.get(name) == Some(&actual),
                "file changed before upload: {name}"
            );
        } else {
            archive.append_data(&mut header, name, &mut data)?;
        }
        ensure!(data.limit() == 0, "incomplete file: {name}");
        Ok(())
    })?;
    archive.into_inner()?.finish()?.flush()?;
    dest.sync_data()?;
    dest.rewind()?;
    Ok(())
}

pub(super) fn write_file(
    root: &Path,
    name: &str,
    src: &mut impl Read,
    size: u64,
    permissions: u32,
) -> Result<()> {
    ensure!(allowed(name), "unsafe project path: {name}");
    let path = root.join(name);
    #[cfg(unix)]
    fs::create_dir_all(path.parent().context("invalid path")?)?;
    #[cfg(windows)]
    let _parents = windows::pin_parents(root, name, true)?;
    require_space(root, size)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(mode(permissions) & 0o700);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
    }
    let mut file = options.open(&path)?;
    ensure!(io::copy(src, &mut file)? == size, "incomplete file: {name}");
    #[cfg(unix)]
    rustix::fs::fsync(&file)?;
    #[cfg(windows)]
    {
        file.sync_data()?;
        if permissions & 0o111 != 0 {
            mark_executable(&path)?;
        }
    }
    Ok(())
}

pub fn copy_seed(root: &Path, dest: &Path) -> Result<()> {
    ensure!(
        !root.join(".git").try_exists()?,
        "use a clean export without .git"
    );
    stage(dest, |tmp| {
        visit(root, None, None, |name, file, size, mode| {
            write_file(tmp, name, file, size, mode)
        })
    })
}

pub fn unpack(src: &mut File, dest: &Path) -> Result<()> {
    src.rewind()?;
    stage(dest, |tmp| {
        let mut seen = BTreeMap::new();
        let mut archive = tar::Archive::new(BufReader::new(GzDecoder::new(src)));
        for entry in archive.entries()? {
            let mut entry = entry?;
            ensure!(
                entry.header().entry_type().is_file(),
                "only regular files allowed"
            );
            let name = String::from_utf8(entry.path_bytes().into_owned())?;
            check_name(&mut seen, &name)?;
            let size = entry.size();
            let mode = entry.header().mode()?;
            write_file(tmp, &name, &mut entry, size, mode)?;
        }
        // Read through the gzip footer so checksum errors abort the checkout.
        io::copy(&mut archive.into_inner(), &mut io::sink())?;
        Ok(())
    })
}

fn stage(dest: &Path, write: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let name = dest.file_name().context("invalid checkout directory")?;
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    ensure!(!dest.try_exists()?, "destination must not already exist");
    #[cfg(unix)]
    let dir = open(parent, DIRECTORY, Mode::empty())?;
    #[cfg(windows)]
    let _parent = windows::pin_root(parent)?;
    #[cfg(unix)]
    let tmp = tempfile::Builder::new()
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in(parent)?;
    #[cfg(windows)]
    let tmp = tempfile::tempdir_in(parent)?;
    {
        #[cfg(windows)]
        let _pin = windows::directory(tmp.path())?;
        write(tmp.path())?;
    }
    #[cfg(windows)]
    cccc_windows_process::rename_noreplace(tmp.path(), &parent.join(name))
        .context("activate project checkout")?;
    #[cfg(unix)]
    renameat_with(
        &dir,
        tmp.path()
            .file_name()
            .context("invalid staging directory")?,
        &dir,
        name,
        RenameFlags::NOREPLACE,
    )
    .context("could not publish checkout without replacing the destination")?;
    let _ = tmp.keep();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn project_lock_releases_even_with_an_inherited_handle() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let first = ProjectWriteLock::acquire(dir.path())?;
        let _inherited = first.0.try_clone()?;
        assert!(ProjectWriteLock::acquire(dir.path()).is_err());
        drop(first);
        let _second = ProjectWriteLock::acquire(dir.path())?;
        Ok(())
    }

    #[test]
    fn portable_names_reject_devices_streams_and_case_collisions() -> Result<()> {
        for path in [
            "NUL.txt",
            "src/aUx .rs",
            "com¹.js",
            "LPT9",
            "a:b",
            "a\\b",
            "../a",
            "a*/b",
            "conout$",
        ] {
            assert!(!allowed(path), "{path}");
        }
        let mut seen = BTreeMap::new();
        check_name(&mut seen, "src/Tool/run")?;
        assert!(check_name(&mut seen, "src/tool/other").is_err());
        assert!(check_name(&mut seen, "src/TOOL").is_err());
        assert!(check_name(&mut seen, "src/Tool/RUN").is_err());
        Ok(())
    }

    #[test]
    fn drafts_keep_vendored_source_but_skip_new_dependency_caches() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::create_dir_all(root.join("vendor/pkg"))?;
        let source = "vendor/pkg/lib.rs";
        fs::write(root.join(source), "first")?;
        fs::write(root.join("vendor/pkg/.env"), "never share")?;
        fs::write(root.join("vendor/pkg/private.key"), "never share")?;
        let baseline = hashes(root)?;
        assert_eq!(baseline.len(), 1);
        fs::write(root.join(source), "edit")?;
        fs::write(root.join("vendor/cache.bin"), "local")?;
        fs::write(root.join("new.rs"), "new")?;
        let draft = draft_hashes(root, &baseline)?;
        assert_ne!(draft[source], baseline[source]);
        assert_eq!(draft.len(), 2);
        assert!(draft.contains_key("new.rs"));
        Ok(())
    }

    #[test]
    fn snapshot_preserves_binary_and_executable_without_overwrite() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("source");
        let dest = temp.path().join("copy");
        let relative = Path::new("工具").join("run");
        assert_eq!(relative_name(&relative)?, "工具/run");
        let script = src.join(&relative);
        fs::create_dir_all(script.parent().context("missing parent")?)?;
        fs::write(&script, b"#!/bin/sh\n")?;
        #[cfg(unix)]
        fs::set_permissions(&script, Permissions::from_mode(0o700))?;
        #[cfg(windows)]
        mark_executable(&script)?;
        fs::write(src.join("data.bin"), [0, 0xff, 42])?;
        let mut archive = tempfile::tempfile()?;
        pack(&src, &mut archive, None)?;
        unpack(&mut archive, &dest)?;
        assert_eq!(hashes(&src)?, hashes(&dest)?);
        assert!(executable(&dest.join(relative))?);
        assert!(!executable(&dest.join("data.bin"))?);
        assert_eq!(fs::read(dest.join("data.bin"))?, [0, 0xff, 42]);
        fs::write(dest.join("local"), "edit")?;
        assert!(unpack(&mut archive, &dest).is_err());
        assert_eq!(fs::read(dest.join("local"))?, b"edit");
        fs::hard_link(&script, src.join("alias"))?;
        assert!(hashes(&src).is_err());
        Ok(())
    }
}
