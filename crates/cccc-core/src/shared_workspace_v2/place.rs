//! Puts files into a folder that people and agents are using at the same moment.
//!
//! The current file is moved aside before anyone looks at it, so a save that lands at the
//! last instant is found there and put back, never overwritten.
use super::types::FileEntry;
use crate::shared_group::sha256_hex;
use std::fs::{self, File};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

/// Names with this prefix are never shared.
pub(super) const PRIVATE: &str = ".cccc-";
const TEMP: &str = ".cccc-tmp-";

pub(super) fn absent(error: &io::Error) -> bool {
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
}

/// Where the previous file waits until it has been checked. Fixed, so a restart finds it.
fn aside(file: &Path) -> PathBuf {
    let name = file.file_name().expect("a file name").as_encoded_bytes();
    file.with_file_name(format!("{PRIVATE}old-{}", &sha256_hex(name)[..16]))
}

/// Whether the file has exactly this content and mode.
pub(super) fn holds(file: &Path, entry: &FileEntry) -> io::Result<bool> {
    let meta = match fs::symlink_metadata(file) {
        Ok(meta) => meta,
        Err(e) if absent(&e) => return Ok(false),
        Err(e) => return Err(e),
    };
    if !meta.is_file() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (meta.permissions().mode() & 0o111 != 0) != entry.executable {
            return Ok(false);
        }
    }
    Ok(sha256_hex(&fs::read(file)?) == entry.blob)
}

/// A complete new file next to its place.
pub(super) fn prepare(dir: &Path, data: &[u8], executable: bool) -> io::Result<NamedTempFile> {
    use std::io::Write;
    let mut temp = tempfile::Builder::new().prefix(TEMP).tempfile_in(dir)?;
    temp.write_all(data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable { 0o755 } else { 0o644 };
        temp.as_file()
            .set_permissions(fs::Permissions::from_mode(mode))?;
        rustix::fs::fsync(temp.as_file())?;
    }
    #[cfg(not(unix))]
    {
        let _ = executable;
        temp.as_file().sync_data()?;
    }
    Ok(temp)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    #[cfg(test)]
    if tests_hook::no_exchange() {
        return Err(ErrorKind::Unsupported.into());
    }
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    Ok(renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE)?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn exchange(_: &Path, _: &Path) -> io::Result<()> {
    Err(ErrorKind::Unsupported.into())
}

/// Finished files, one byte each. A file is noted before the last trace of the change goes,
/// so a restart never has to guess whether it was written.
fn note(log: &mut File, file: &Path) -> io::Result<()> {
    use std::io::Write;
    let _ = file;
    #[cfg(test)]
    tests_hook::before_place(file);
    log.write_all(b".")?;
    #[cfg(test)]
    tests_hook::before_place(file);
    Ok(())
}

/// Put the prepared file where none is. An error of the kind `AlreadyExists` means that
/// something is there.
pub(super) fn create(file: &Path, temp: NamedTempFile, log: &mut File) -> io::Result<()> {
    let aside = aside(file);
    let temp = temp.into_temp_path().keep().map_err(|e| e.error)?;
    #[cfg(test)]
    tests_hook::before_place(file);
    if let Err(e) = renamore::rename_exclusive(&temp, &aside) {
        fs::remove_file(&temp)?;
        return Err(io::Error::other(e));
    }
    #[cfg(test)]
    tests_hook::before_place(file);
    match fs::hard_link(&aside, file) {
        Ok(()) => {
            note(log, file)?;
            fs::remove_file(&aside)
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            fs::remove_file(&aside)?;
            Err(e)
        }
        // This file system has no second names.
        Err(_) => match renamore::rename_exclusive(&aside, file) {
            Ok(()) => note(log, file),
            Err(e) => {
                fs::remove_file(&aside)?;
                Err(e)
            }
        },
    }
}

/// Replace `old` with the prepared file. False if someone changed the file meanwhile. Their
/// version then stays in place.
pub(super) fn replace(
    file: &Path,
    old: &FileEntry,
    new: &FileEntry,
    temp: NamedTempFile,
    log: &mut File,
) -> io::Result<bool> {
    let aside = aside(file);
    if fs::symlink_metadata(&aside).is_ok() {
        return Ok(false);
    }
    let temp = temp.into_temp_path().keep().map_err(|e| e.error)?;
    fs::rename(&temp, &aside)?;
    #[cfg(test)]
    tests_hook::before_place(file);
    match exchange(&aside, file) {
        Ok(()) => {}
        Err(e) if absent(&e) => {
            fs::remove_file(&aside)?;
            return Ok(false);
        }
        Err(_) => {
            // This file system cannot swap two files.
            fs::rename(&aside, &temp)?;
            let placed = replace_in_two_steps(file, old, &aside, &temp, log);
            let _ = fs::remove_file(&temp);
            return placed;
        }
    }
    #[cfg(test)]
    tests_hook::before_place(file);
    if holds(&aside, old)? {
        note(log, file)?;
        fs::remove_file(&aside)?;
        return Ok(true);
    }
    exchange(&aside, file)?;
    if !holds(&aside, new)? {
        // Saved once more in between. The latest save wins, as if it had only met the first.
        exchange(&aside, file)?;
    }
    fs::remove_file(&aside)?;
    Ok(false)
}

fn replace_in_two_steps(
    file: &Path,
    old: &FileEntry,
    aside: &Path,
    temp: &Path,
    log: &mut File,
) -> io::Result<bool> {
    if !take(file, old, aside)? {
        return Ok(false);
    }
    let placed = match renamore::rename_exclusive(temp, file) {
        Ok(()) => {
            note(log, file)?;
            true
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => false,
        Err(e) => {
            put_back(aside, file)?;
            return Err(e);
        }
    };
    fs::remove_file(aside)?;
    Ok(placed)
}

/// Move the file aside if it still is `old`.
fn take(file: &Path, old: &FileEntry, aside: &Path) -> io::Result<bool> {
    match fs::rename(file, aside) {
        Ok(()) => {}
        Err(e) if absent(&e) => return Ok(false),
        Err(e) => return Err(e),
    }
    #[cfg(test)]
    tests_hook::before_place(file);
    if holds(aside, old)? {
        return Ok(true);
    }
    put_back(aside, file)?;
    Ok(false)
}

/// Return a file to its place, unless a newer one is already there.
fn put_back(aside: &Path, file: &Path) -> io::Result<()> {
    match renamore::rename_exclusive(aside, file) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => fs::remove_file(aside),
        result => result,
    }
}

/// Remove `old`. False if someone changed the file meanwhile, which then stays.
pub(super) fn remove(file: &Path, old: &FileEntry, log: &mut File) -> io::Result<bool> {
    let aside = aside(file);
    if fs::symlink_metadata(&aside).is_ok() {
        return Ok(false);
    }
    #[cfg(test)]
    tests_hook::before_place(file);
    if !take(file, old, &aside)? {
        return Ok(false);
    }
    note(log, file)?;
    fs::remove_file(&aside)?;
    Ok(true)
}

/// Finish what a stopped process left next to `file`. `versions` are the shared versions of
/// this file. Anything else is somebody's own save. `done` if the change was noted.
pub(super) fn recover(file: &Path, versions: &[&FileEntry], done: bool) -> io::Result<()> {
    let aside = aside(file);
    let old = match fs::symlink_metadata(&aside) {
        Err(e) if absent(&e) => return Ok(()),
        result => result?,
    };
    if done && is_one_of(&aside, versions)? {
        return fs::remove_file(&aside);
    }
    let current = match fs::symlink_metadata(file) {
        Err(e) if absent(&e) => return put_back(&aside, file),
        result => result?,
    };
    if old.is_file() && current.is_file() && same_file::is_same_file(&aside, file)? {
        // A new file still under both names. Whatever it holds now is in its place.
        return fs::remove_file(&aside);
    }
    if is_one_of(&aside, versions)? {
        return fs::remove_file(&aside);
    }
    if is_one_of(file, versions)? {
        // A save that was moved aside unnoticed returns to its place.
        return fs::rename(&aside, file);
    }
    // Two saves in a row. The later one stays in place, the other one next to it.
    if old.modified()? > current.modified()? && exchange(&aside, file).is_err() {
        let spare = aside.with_extension("swap");
        fs::rename(file, &spare)?;
        fs::rename(&aside, file)?;
        fs::rename(&spare, &aside)?;
    }
    let mut name = file.file_name().expect("a file name").to_owned();
    name.push(format!(".recovered-{}", uuid::Uuid::new_v4().simple()));
    renamore::rename_exclusive(&aside, file.with_file_name(name))
}

fn is_one_of(file: &Path, versions: &[&FileEntry]) -> io::Result<bool> {
    for entry in versions {
        if holds(file, entry)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Remove unfinished new files that a stopped process left in this folder.
pub(super) fn sweep(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Err(e) if absent(&e) => return Ok(()),
        result => result?,
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(TEMP) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests_hook {
    use std::cell::{Cell, RefCell};
    use std::path::Path;

    type Hook = Box<dyn FnMut(&Path)>;
    thread_local!(static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) });

    thread_local!(static PLAIN: Cell<bool> = const { Cell::new(false) });

    /// Behave like a file system that cannot swap two files.
    pub(crate) fn without_exchange(plain: bool) {
        PLAIN.with(|p| p.set(plain));
    }
    pub(super) fn no_exchange() -> bool {
        PLAIN.with(Cell::get)
    }

    /// Run `hook` at the last moment before each file is written or removed, and
    /// again at each step until it is noted in the log.
    pub(crate) fn set(hook: impl FnMut(&Path) + 'static) {
        HOOK.with(|h| *h.borrow_mut() = Some(Box::new(hook)));
    }
    pub(crate) fn clear() {
        HOOK.with(|h| *h.borrow_mut() = None);
    }
    pub(crate) fn before_place(file: &Path) {
        HOOK.with(|h| {
            if let Some(hook) = h.borrow_mut().as_mut() {
                hook(file);
            }
        });
    }
}
