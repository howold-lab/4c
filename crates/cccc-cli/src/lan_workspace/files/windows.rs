//! Hold each directory without delete sharing so it cannot be replaced by a
//! junction between validation and opening the next component.
use anyhow::{Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_LIST_DIRECTORY, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub(super) fn directory(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | FILE_LIST_DIRECTORY)
        // Other handles may create children (including the staged checkout)
        // while this directory stays pinned against deletion or replacement.
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| anyhow::anyhow!("pin workspace directory {}: {e}", path.display()))?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
        "invalid or redirected directory: {}",
        path.display()
    );
    Ok(file)
}

pub(super) fn pin_root(root: &Path) -> Result<Vec<File>> {
    let full = std::path::absolute(root)?;
    let mut pins = Vec::new();
    for path in full.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if path.has_root() {
            pins.push(directory(path)?);
        }
    }
    Ok(pins)
}

pub(super) fn pin_parents(root: &Path, name: &str, create: bool) -> Result<Vec<File>> {
    let mut path = root.to_owned();
    let mut pins = Vec::new();
    let mut parts = name.split('/');
    parts.next_back();
    for part in parts {
        path.push(part);
        if create
            && let Err(err) = fs::create_dir(&path)
            && err.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(err.into());
        }
        pins.push(directory(&path)?);
    }
    Ok(pins)
}

pub(super) fn open_file(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|e| anyhow::anyhow!("read workspace file {}: {e}", path.display()))?;
    let info = winapi_util::file::information(&file)?;
    ensure!(
        file.metadata()?.is_file()
            && winapi_util::file::typ(&file)?.is_disk()
            && info.number_of_links() == 1
            && info.file_attributes() & u64::from(FILE_ATTRIBUTE_REPARSE_POINT) == 0,
        "links and special files refused: {}",
        path.display()
    );
    Ok(file)
}

// NTFS has no POSIX executable bit. Only this fixed stream can record it;
// archive names containing a colon are rejected on all platforms.
fn marker(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(":cccc.executable");
    name.into()
}

pub fn mark_executable(path: &Path) -> Result<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(marker(path))?;
    file.write_all(b"1")?;
    file.sync_data()?;
    Ok(())
}

pub fn executable(path: &Path) -> Result<bool> {
    match File::open(marker(path)) {
        Ok(mut file) => {
            let mut bytes = [0; 1];
            file.read_exact(&mut bytes)?;
            Ok(bytes == *b"1")
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err.into()),
    }
}
