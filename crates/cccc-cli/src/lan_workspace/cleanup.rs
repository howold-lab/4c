//! Retire only checkouts proved by this member's workspace state.
use super::files;
use anyhow::{Result, ensure};
use cccc_core::{
    HomeLayout, actors,
    fs::read_json,
    shared_group::{agents::draft_key, join_key},
};
use serde::Deserialize;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

#[derive(Deserialize)]
struct Checkout {
    destination: PathBuf,
    synced: files::Hashes,
    pending: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct Binding {
    path: PathBuf,
}

fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    let meta = match path.symlink_metadata() {
        Ok(meta) => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        ensure!(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "redirected workspace: {}",
            path.display()
        );
    }
    ensure!(
        meta.is_dir() || meta.is_file(),
        "unexpected workspace entry: {}",
        path.display()
    );
    Ok(Some(meta))
}

fn directory(path: &Path, create: bool) -> Result<bool> {
    match metadata(path)? {
        Some(meta) => ensure!(meta.is_dir(), "expected directory: {}", path.display()),
        None if create => fs::create_dir(path)?,
        None => return Ok(false),
    }
    Ok(true)
}

// Check the exact storage key, including the uppercase mask. A manual fetch
// such as agent-dev-<uuid> is never a watcher checkout.
fn draft(key: &str) -> bool {
    let valid = |id: &str| {
        id.is_ascii()
            && actors::validate_actor_id(id).is_ok_and(|v| v == id)
            && draft_key(id) == key
    };
    if let Some(id) = key.strip_prefix("agent-") {
        return valid(id);
    }
    let Some((id, mask)) = key.strip_prefix("draft-").and_then(|s| s.rsplit_once('.')) else {
        return false;
    };
    let Ok(mut bits) = u32::from_str_radix(mask, 16) else {
        return false;
    };
    let mut bytes = id.as_bytes().to_vec();
    for byte in bytes.iter_mut().rev() {
        if bits & 1 != 0 {
            byte.make_ascii_uppercase();
        }
        bits >>= 1;
    }
    std::str::from_utf8(&bytes).is_ok_and(valid)
}

fn unlink(path: &Path) -> Result<()> {
    #[cfg(windows)]
    if let Some(meta) = metadata(path)?
        && meta.permissions().readonly()
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_WRITE_ATTRIBUTES,
        };
        let file = fs::File::options()
            .access_mode(FILE_READ_ATTRIBUTES | FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        ensure!(
            winapi_util::file::information(&file)?.number_of_links() == 1,
            "hardlinked workspace file"
        );
        let mut permissions = meta.permissions();
        permissions.set_readonly(false);
        file.set_permissions(permissions)?;
    }
    fs::remove_file(path)?;
    Ok(())
}

fn remove_empty(path: &Path) -> Result<()> {
    match fs::remove_dir(path) {
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty) => Ok(()),
        result => Ok(result?),
    }
}

// The sync filter excludes hidden and generated files. Check the entire tree
// before deleting anything, including files the sync walker cannot see.
fn discard(root: &Path, synced: Option<&files::Hashes>) -> Result<()> {
    let mut entries = Vec::new();
    for item in WalkDir::new(root).follow_root_links(false) {
        let path = item?.into_path();
        let Some(meta) = metadata(&path)? else {
            return Ok(());
        };
        if let Some(hashes) = synced
            && path != root
        {
            let name = files::relative_name(path.strip_prefix(root)?)?;
            if meta.is_file() && !hashes.contains_key(&name)
                || meta.is_dir() && path.read_dir()?.next().is_none()
            {
                return Ok(());
            }
        }
        entries.push((path, meta.is_dir()));
    }
    if let Some(expected) = synced
        && !files::hashes(root).is_ok_and(|current| &current == expected)
    {
        return Ok(());
    }
    for (path, dir) in entries.into_iter().rev() {
        if dir {
            fs::remove_dir(path)?;
        } else {
            unlink(&path)?;
        }
    }
    Ok(())
}

/// Move a checkout out of the way, and drop it if it only holds what `synced` names.
fn retire(workspaces: &Path, wire: &str, name: &str, synced: Option<&files::Hashes>) -> Result<()> {
    let recovered = workspaces.join("recovered");
    directory(&recovered, true)?;
    let generation = recovered.join(wire);
    directory(&generation, true)?;
    // Detach first. A crash, failed comparison or pending upload leaves
    // the complete checkout somewhere the user can retrieve it.
    let slot = tempfile::Builder::new()
        .prefix("checkout-")
        .tempdir_in(&generation)?
        .keep();
    let moved = slot.join(name);
    fs::rename(workspaces.join(wire).join(name), &moved)?;
    if let Some(synced) = synced {
        discard(&moved, Some(synced))?;
    }
    remove_empty(&slot)?;
    remove_empty(&generation)?;
    remove_empty(&recovered)
}

/// The earlier version never shared edits in the project folder. Make room for the new one,
/// and keep the old one if it holds anything else than what was received.
pub(super) fn replace_project(home: &HomeLayout, wire: &str) -> Result<()> {
    join_key::validate_group_id(wire)?;
    let root = home.root().canonicalize()?;
    let workspaces = root.join("workspaces");
    let project = workspaces.join(wire).join("project");
    if !directory(&workspaces, false)?
        || !directory(&workspaces.join(wire), false)?
        || !directory(&project, false)?
    {
        return Ok(());
    }
    let joined = root
        .join("state/lan_workspace")
        .join(wire)
        .join("joined.json");
    let synced = match metadata(&joined)? {
        Some(_) => Some(read_json::<Checkout>(&joined)?),
        None => None,
    }
    .filter(|saved| saved.destination == project && saved.pending.is_none())
    .map(|saved| saved.synced);
    retire(&workspaces, wire, "project", synced.as_ref())?;
    // It says nothing about the folder that comes next.
    if metadata(&joined)?.is_some() {
        unlink(&joined)?;
    }
    Ok(())
}

pub(super) fn remove(home: &HomeLayout, wire: &str) -> Result<()> {
    join_key::validate_group_id(wire)?;
    if !directory(home.root(), false)? {
        return Ok(());
    }
    let root = home.root().canonicalize()?;
    let mut state = root.clone();
    for part in ["state", "lan_workspace", wire] {
        state.push(part);
        if !directory(&state, false)? {
            return Ok(());
        }
    }
    if metadata(&state.join("layer"))?.is_some() {
        return Ok(());
    }

    let workspaces = root.join("workspaces");
    let local = workspaces.join(wire);
    // Members exchange these folders directly now. They stay where they are, and only the
    // records of the earlier version go.
    let direct = cccc_daemon::shared_group_net::has_folder(home, wire);
    let present = !direct && directory(&workspaces, false)? && directory(&local, false)?;
    let mut binding = None;
    let mut checkouts = Vec::new();
    let mut cleanup = Vec::new();
    for entry in fs::read_dir(&state)? {
        let path = entry?.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name == "peers" {
            if directory(&path, false)? {
                discard(&path, None)?;
            }
            continue;
        }
        let Some(meta) = metadata(&path)? else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        match name {
            "binding.json" => binding = Some(read_json::<Binding>(&path)?.path),
            "main.json" | "snapshot.json" | "snapshot.part" => {}
            // NamedTempFile used by atomic JSON writes, never a worktree path.
            _ if name.strip_prefix(".tmp").is_some_and(|id| {
                id.len() == 6 && id.bytes().all(|b| b.is_ascii_alphanumeric())
            }) => {}
            "joined.json" => checkouts.push(("project".to_owned(), read_json::<Checkout>(&path)?)),
            _ if name.strip_suffix(".json").is_some_and(draft) => {
                checkouts.push((
                    name.trim_end_matches(".json").to_owned(),
                    read_json::<Checkout>(&path)?,
                ));
            }
            _ if name
                .strip_suffix(".updates.json")
                .or_else(|| name.strip_suffix(".lock"))
                .is_some_and(draft) => {}
            _ => continue,
        }
        cleanup.push(path);
    }
    if present {
        for (name, progress) in &checkouts {
            // Metadata is evidence only. Never follow a path supplied by it.
            let source = local.join(name);
            if progress.destination != source
                || (name == "project" && binding.as_ref().is_some_and(|path| path != &source))
                || !directory(&source, false)?
            {
                continue;
            }
            // The CLI can also watch the joined project in place. Any pending
            // save for the same directory rules out deletion.
            let pending = checkouts
                .iter()
                .any(|(_, other)| other.destination == source && other.pending.is_some());
            retire(
                &workspaces,
                wire,
                name,
                Some(&progress.synced).filter(|_| !pending),
            )?;
        }
        remove_empty(&local)?;
    }
    for path in cleanup {
        unlink(&path)?;
    }
    remove_empty(&state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cccc_core::fs::write_json;
    use serde_json::json;

    const WIRE: &str = "g_cleanup";
    fn fixture() -> Result<(tempfile::TempDir, HomeLayout, PathBuf, PathBuf)> {
        let tmp = tempfile::tempdir()?;
        let home = HomeLayout::from_path(tmp.path().canonicalize()?)?;
        let state = home.root().join("state/lan_workspace").join(WIRE);
        let local = home.root().join("workspaces").join(WIRE);
        fs::create_dir_all(&state)?;
        fs::create_dir_all(&local)?;
        Ok((tmp, home, state, local))
    }

    fn checkout(state: &Path, key: &str, dest: &Path, pending: bool) -> Result<()> {
        fs::create_dir(dest)?;
        fs::write(dest.join("code"), "saved")?;
        let synced = files::hashes(dest)?;
        write_json(
            &state.join(format!("{key}.json")),
            &json!({
                "destination":dest,"head":"revision","synced":synced,
                "pending":pending.then_some(&synced)
            }),
        )?;
        Ok(())
    }

    #[test]
    fn only_managed_copies_are_retired_and_dirty_trees_survive_restarts() -> Result<()> {
        let (_tmp, home, state, local) = fixture()?;
        let project = local.join("project");
        checkout(&state, "joined", &project, false)?;
        write_json(&state.join("binding.json"), &json!({"path":project}))?;
        checkout(&state, "main", &local.join("main-manual"), false)?;
        for (id, pending) in [
            ("clean", false),
            ("Edited", false),
            ("pending", true),
            ("personal", false),
        ] {
            let key = draft_key(id);
            checkout(&state, &key, &local.join(&key), pending)?;
        }
        fs::write(local.join(draft_key("Edited")).join("code"), "changed")?;
        fs::write(local.join("agent-personal/.env"), "private")?;
        fs::create_dir_all(state.join("peers/agent-other/view-1"))?;
        fs::write(state.join("peers/agent-other/view-1/cached"), "preview")?;
        fs::write(state.join("snapshot.part"), "part")?;
        fs::write(state.join(".tmpabcdef"), "metadata")?;
        fs::write(state.join("agent-clean.updates.json"), "{}")?;
        fs::write(state.join("agent-clean.lock"), "")?;
        let mut permissions = project.join("code").metadata()?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(project.join("code"), permissions)?;
        remove(&home, WIRE)?;
        remove(&HomeLayout::from_path(home.root())?, WIRE)?;
        assert!(!state.exists());
        assert_eq!(local.read_dir()?.count(), 1);
        assert_eq!(fs::read(local.join("main-manual/code"))?, b"saved");
        let recovered = home.root().join("workspaces/recovered").join(WIRE);
        let mut data = WalkDir::new(recovered)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_type().is_file())
            .map(|e| fs::read_to_string(e.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        data.sort();
        assert_eq!(data, ["changed", "private", "saved", "saved"]);
        Ok(())
    }

    #[test]
    fn folders_that_members_exchange_directly_stay_in_place() -> Result<()> {
        let (_tmp, home, state, local) = fixture()?;
        checkout(&state, "joined", &local.join("project"), false)?;
        checkout(&state, "agent-dev", &local.join("agent-dev"), false)?;
        let folder = home.root().join("state/shared_groups").join(WIRE);
        fs::create_dir_all(folder.join("folder"))?;
        write_json(&folder.join("folder/checkouts.json"), &json!([]))?;
        fs::write(local.join("agent-dev/new"), "new")?;
        remove(&home, WIRE)?;
        assert!(!state.exists());
        assert_eq!(fs::read(local.join("project/code"))?, b"saved");
        assert_eq!(fs::read(local.join("agent-dev/new"))?, b"new");
        assert!(!home.root().join("workspaces/recovered").exists());
        Ok(())
    }

    #[test]
    fn custom_paths_and_owner_layer_do_not_authorize_checkout_removal() -> Result<()> {
        let (_tmp, home, state, local) = fixture()?;
        let other = home.root().join("original");
        checkout(&state, "joined", &other, false)?;
        checkout(&state, "agent-dev", &local.join("agent-dev-manual"), false)?;
        checkout(&state, "main", &local.join("project"), false)?;
        write_json(&state.join("binding.json"), &json!({"path":other}))?;
        fs::create_dir(state.join("layer"))?;
        remove(&home, WIRE)?;
        assert!(state.join("joined.json").exists());
        fs::remove_dir(state.join("layer"))?;
        remove(&home, WIRE)?;
        for root in [other, local.join("agent-dev-manual"), local.join("project")] {
            assert_eq!(fs::read(root.join("code"))?, b"saved");
        }
        assert!(remove(&home, "../invalid").is_err());
        Ok(())
    }

    #[test]
    fn a_pending_watch_of_the_joined_project_survives_even_if_hashes_match() -> Result<()> {
        let (_tmp, home, state, local) = fixture()?;
        let project = local.join("project");
        checkout(&state, "joined", &project, false)?;
        checkout(&state, "agent-dev", &local.join("agent-dev"), false)?;
        let mut watched = read_json::<serde_json::Value>(&state.join("joined.json"))?;
        watched["pending"] = watched["synced"].clone();
        write_json(&state.join("agent-watch.json"), &watched)?;
        remove(&home, WIRE)?;
        assert!(!local.exists());
        let recovered = home.root().join("workspaces/recovered").join(WIRE);
        let slot = recovered.read_dir()?.next().expect("saved checkout")?;
        assert_eq!(fs::read(slot.path().join("project/code"))?, b"saved");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn redirected_workspaces_are_refused_even_with_matching_content() -> Result<()> {
        let (_tmp, home, state, local) = fixture()?;
        let project = local.join("project");
        checkout(&state, "joined", &project, false)?;
        let original = home.root().join("original");
        fs::rename(&project, &original)?;
        std::os::unix::fs::symlink(&original, &project)?;
        assert!(remove(&home, WIRE).is_err());
        assert_eq!(fs::read(original.join("code"))?, b"saved");
        assert!(state.join("joined.json").is_file());
        Ok(())
    }
}
