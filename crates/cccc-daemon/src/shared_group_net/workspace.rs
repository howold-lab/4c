//! The shared folder, exchanged directly between members. Every member holds the full signed
//! history and pulls what it lacks, including other members' saves, from whoever is online.
//! The owner's computer has no special part in this.
use super::{Request, Response, active_member, blocking, call, direct_address, key_b64, wake};
use base64::{Engine, engine::general_purpose::STANDARD};
use cccc_core::fs::{read_json, write_secret_json};
use cccc_core::instance_identity::{InstanceIdentity, peer_id_from_public_key, verify_signature};
use cccc_core::shared_group::{Roster, SharedGroupStore, join_key::validate_group_id};
use cccc_core::shared_workspace_v2::checkout::{
    self, Checkout, Deletions, Options, Report, Step, Watch,
};
use cccc_core::shared_workspace_v2::history::{self, To};
use cccc_core::shared_workspace_v2::resolve::{self, Keep, OpenConflict};
use cccc_core::shared_workspace_v2::store::WorkspaceStore;
use cccc_core::shared_workspace_v2::{
    DeleteGuardReason, EquivocationProof, ImportOutcome, RecordHeader, SaveDecision, SaveRecord,
    WorkspaceCutoffs, record_id, verify_record_standalone,
};
use cccc_core::{GroupStore, HomeLayout};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

#[path = "merges.rs"]
mod merges;

/// How long a folder has to stay unchanged before its edits are shared.
const QUIET: Duration = Duration::from_secs(5);
/// Raw bytes per answer. Base64 and JSON keep it well below the frame limit.
const PAGE: usize = 4 * 1024 * 1024;
const MAX_HASHES: usize = 512;
/// Wait before asking a member again that is offline or runs an older version.
const RETRY: Duration = Duration::from_secs(10);

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "want", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Ask {
    State,
    Records {
        author: String,
        from: u64,
        limit: usize,
    },
    Files {
        hashes: Vec<String>,
    },
    Part {
        hash: String,
        offset: u64,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "got", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Reply {
    /// This member can take part, but has no folder yet.
    Nothing,
    State {
        heads: BTreeMap<String, (u64, String)>,
        cutoffs: Option<WorkspaceCutoffs>,
        proofs: Vec<EquivocationProof>,
        voided: Vec<RecordHeader>,
        drafts: Box<Drafts>,
    },
    Records {
        records: Vec<SaveRecord>,
    },
    /// `large` files are read in parts instead.
    Files {
        files: Vec<(String, String)>,
        large: Vec<String>,
    },
    Part {
        data: String,
        size: u64,
    },
}

/// Agent folders of the earlier version, by agent. Every member keeps the list, so nobody
/// needs the owner to continue with their own unfinished work.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Drafts {
    list: BTreeMap<String, Draft>,
    /// The last save that the owner started the folder with. All bases come before it.
    start: String,
    /// By the owner. A wrong version here could undo what others did.
    sig: String,
}

impl Drafts {
    fn material(&self, group_id: &str) -> io::Result<Vec<u8>> {
        let text = serde_json::to_string(&(group_id, &self.start, &self.list))?;
        Ok(format!("cccc-shared-folder-drafts-v1:{text}").into_bytes())
    }

    fn verified(self, roster: &Roster) -> io::Result<Self> {
        let material = self.material(&roster.group_id)?;
        let key = &roster.owner_key;
        let valid = peer_id_from_public_key(key)
            .is_some_and(|id| verify_signature(&id, key, &self.sig, &material));
        if valid {
            Ok(self)
        } else {
            Err(other("unexpected list of drafts"))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Draft {
    /// The last version of the draft that the owner received.
    head: String,
    /// The save that the draft builds on.
    base: String,
}

#[derive(Default)]
struct Slot {
    store: Option<WorkspaceStore>,
    watches: BTreeMap<PathBuf, Watch>,
    /// The latest outcome per agent, for the status.
    last: BTreeMap<String, Result<Report, String>>,
}

type Key = (PathBuf, String);

fn slot(home: &HomeLayout, group_id: &str) -> Arc<Mutex<Slot>> {
    static SLOTS: OnceLock<Mutex<BTreeMap<Key, Arc<Mutex<Slot>>>>> = OnceLock::new();
    lock(SLOTS.get_or_init(Default::default))
        .entry((home.root().to_path_buf(), group_id.to_owned()))
        .or_default()
        .clone()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn root(home: &HomeLayout, group_id: &str) -> PathBuf {
    super::shared_dir(home).join(group_id).join("folder")
}

fn checkouts_path(home: &HomeLayout, group_id: &str) -> PathBuf {
    root(home, group_id).join("checkouts.json")
}

fn drafts(home: &HomeLayout, group_id: &str) -> io::Result<Drafts> {
    let path = root(home, group_id).join("drafts.json");
    if path.try_exists()? {
        read_json(&path)
    } else {
        Ok(Drafts::default())
    }
}

/// Prepare the folder aside, then make it visible in one step.
fn begin(
    home: &HomeLayout,
    group_id: &str,
    fill: impl FnOnce(&Path) -> io::Result<Drafts>,
) -> io::Result<()> {
    validate_group_id(group_id)?;
    let slot = slot(home, group_id);
    let _guard = lock(&slot);
    if has_folder(home, group_id) {
        return Ok(());
    }
    let new = root(home, group_id).with_extension("new");
    if new.try_exists()? {
        // Left by an attempt that was stopped. Nobody has seen it.
        std::fs::remove_dir_all(&new)?;
    }
    std::fs::create_dir_all(&new)?;
    let drafts = fill(&new)?;
    write_secret_json(&new.join("drafts.json"), &drafts)?;
    write_secret_json(&new.join("checkouts.json"), &Vec::<Checkout>::new())?;
    std::fs::rename(&new, root(home, group_id))
}

/// The owner starts the folder with these versions of the project, oldest first. `drafts`
/// gives the version that each draft of the earlier version builds on.
pub fn start_folder(
    home: &HomeLayout,
    group_id: &str,
    versions: &[PathBuf],
    drafts: &BTreeMap<String, (String, usize)>,
) -> io::Result<()> {
    let identity = InstanceIdentity::load(home)?;
    let roster = SharedGroupStore::new(home, group_id)?.roster()?;
    if roster.owner_key != identity.public_key_b64 {
        return Err(other("only the owner can start the shared folder"));
    }
    begin(home, group_id, |new| {
        let mut store = WorkspaceStore::open(new, roster)?;
        let author = own_handle(&store, &identity)?;
        let mut saves: Vec<String> = Vec::new();
        for version in versions {
            let base = saves.last().cloned().into_iter().collect();
            let saved = store
                .engine_mut()
                .create_save_from_tracked(&identity, &author, base, version)
                .map_err(other)?;
            let SaveDecision::Saved(record) = saved else {
                return Err(other("could not read the earlier version"));
            };
            saves.push(record_id(&record));
        }
        store.persist()?;
        let list = drafts
            .iter()
            .map(|(agent, (head, version))| {
                let base = saves
                    .get(*version)
                    .ok_or_else(|| other("unknown version"))?;
                let draft = Draft {
                    head: head.clone(),
                    base: base.clone(),
                };
                Ok((agent.clone(), draft))
            })
            .collect::<io::Result<_>>()?;
        let mut drafts = Drafts {
            list,
            start: saves
                .last()
                .cloned()
                .ok_or_else(|| other("nothing to start with"))?,
            sig: String::new(),
        };
        drafts.sig = identity.sign(&drafts.material(group_id)?)?;
        Ok(drafts)
    })?;
    wake(home);
    Ok(())
}

fn supporting() -> &'static Mutex<BTreeSet<Lane>> {
    static SEEN: OnceLock<Mutex<BTreeSet<Lane>>> = OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// Members that did not show yet that their version knows this folder: offline since this
/// instance started, or not updated.
pub fn members_to_update(home: &HomeLayout, group_id: &str) -> io::Result<Vec<String>> {
    let own = InstanceIdentity::load(home)?.public_key_b64;
    let roster = SharedGroupStore::new(home, group_id)?.roster()?;
    let seen = lock(supporting());
    Ok(roster
        .active()
        .filter(|m| m.key != own)
        .filter(|m| {
            let lane = (
                home.root().to_path_buf(),
                group_id.to_owned(),
                super::key_bytes(&m.key),
            );
            !seen.contains(&lane)
        })
        .map(|m| m.handle.clone())
        .collect())
}

/// Whether this instance takes part in the folder that members exchange directly.
#[must_use]
pub fn has_folder(home: &HomeLayout, group_id: &str) -> bool {
    checkouts_path(home, group_id).is_file()
}

/// Open the history, or reuse it, with the current members.
fn open<'a>(home: &HomeLayout, group_id: &str, slot: &'a mut Slot) -> io::Result<&'a mut Slot> {
    validate_group_id(group_id)?;
    if !has_folder(home, group_id) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "shared folder unavailable",
        ));
    }
    let roster = SharedGroupStore::new(home, group_id)?.roster()?;
    if slot.store.is_none() {
        slot.store = Some(WorkspaceStore::open(&root(home, group_id), roster.clone())?);
    }
    if let Some(store) = &mut slot.store
        && store.engine().roster() != &roster
    {
        store.engine_mut().apply_roster(roster).map_err(other)?;
    }
    if let Some(store) = &mut slot.store
        && let Err(error) = end_removed(home, store)
    {
        slot.store = None;
        return Err(error);
    }
    Ok(slot)
}

/// Read the open history. A request that finds nothing costs nothing.
fn with_history<T>(
    home: &HomeLayout,
    group_id: &str,
    work: impl FnOnce(&WorkspaceStore) -> io::Result<T>,
) -> io::Result<T> {
    let slot = slot(home, group_id);
    let mut slot = lock(&slot);
    let slot = open(home, group_id, &mut slot)?;
    work(slot.store.as_ref().expect("opened"))
}

/// Run `work` on the open history and write its result to disk before releasing it. After
/// any error the history is read from disk again, so nothing unsaved is ever served.
fn with_store<T>(
    home: &HomeLayout,
    group_id: &str,
    work: impl FnOnce(&mut WorkspaceStore, &mut BTreeMap<PathBuf, Watch>) -> io::Result<T>,
) -> io::Result<T> {
    let slot = slot(home, group_id);
    let mut slot = lock(&slot);
    let slot = open(home, group_id, &mut slot)?;
    let mut store = slot.store.take().expect("opened");
    let result = work(&mut store, &mut slot.watches)?;
    store.persist()?;
    slot.store = Some(store);
    Ok(result)
}

fn other(error: impl std::fmt::Display) -> io::Error {
    io::Error::other(error.to_string())
}

/// Keep `folder` in step with the Group's shared folder from now on.
pub fn add_folder(home: &HomeLayout, group_id: &str, agent: &str, folder: &Path) -> io::Result<()> {
    add(home, group_id, agent, folder, Vec::new())
}

/// `base` is the version that the files in the folder build on.
fn add(
    home: &HomeLayout,
    group_id: &str,
    agent: &str,
    folder: &Path,
    base: Vec<String>,
) -> io::Result<()> {
    validate_group_id(group_id)?;
    std::fs::create_dir_all(folder)?;
    let folder = folder.canonicalize()?;
    let slot = slot(home, group_id);
    let _guard = lock(&slot);
    let path = checkouts_path(home, group_id);
    let mut list: Vec<Checkout> = if path.try_exists()? {
        read_json(&path)?
    } else {
        Vec::new()
    };
    if let Some(found) = list
        .iter()
        .find(|c| c.root.starts_with(&folder) || folder.starts_with(&c.root))
    {
        if found.root == folder && found.agent == agent {
            return Ok(());
        }
        return Err(other("this folder is already part of the shared folder"));
    }
    if list.iter().any(|c| c.agent == agent) {
        return Err(other("this agent already has a folder"));
    }
    list.push(Checkout {
        agent: agent.to_owned(),
        root: folder,
        base_heads: base,
    });
    write_secret_json(&path, &list)
}

#[must_use]
pub fn has_agent_folder(home: &HomeLayout, group_id: &str, agent: &str) -> bool {
    read_json::<Vec<Checkout>>(&checkouts_path(home, group_id))
        .is_ok_and(|list| list.iter().any(|c| c.agent == agent))
}

/// Go on with an agent folder of the earlier version. `head` is the last version that was
/// uploaded from it.
pub fn continue_draft(
    home: &HomeLayout,
    group_id: &str,
    agent: &str,
    folder: &Path,
    head: &str,
) -> io::Result<()> {
    ready(home, group_id)?;
    // Without a sure base every difference counts as an edit made here. That may ask more,
    // but never undoes what others did.
    let base = drafts(home, group_id)?
        .list
        .remove(agent)
        .filter(|draft| draft.head == head)
        .map(|draft| draft.base);
    let base: Vec<String> = base.into_iter().collect();
    if !base.is_empty() {
        with_store(home, group_id, |store, _| {
            checkout::fill(store, folder, &base).map_err(other)
        })?;
    }
    add(home, group_id, agent, folder, base)?;
    wake(home);
    Ok(())
}

/// A member's folder waits for everything the owner started with. An older or empty version
/// would look like something to work on.
pub fn ready(home: &HomeLayout, group_id: &str) -> io::Result<()> {
    let own = InstanceIdentity::load(home)?.public_key_b64;
    let start = drafts(home, group_id)?.start;
    let arrived = with_history(home, group_id, |store| {
        let engine = store.engine();
        Ok(engine.roster().owner_key == own || engine.knows(&start))
    })?;
    if arrived {
        Ok(())
    } else {
        Err(other("the shared folder is still arriving"))
    }
}

/// Give an agent its own folder, or bring it up to date, before the agent starts.
pub fn open_agent_folder(
    home: &HomeLayout,
    group_id: &str,
    agent: &str,
    folder: &Path,
) -> io::Result<()> {
    if !active_agents(home, group_id)?.contains(agent) {
        return Err(other("this agent is not active"));
    }
    let new = !has_agent_folder(home, group_id, agent);
    if new {
        ready(home, group_id)?;
        add_folder(home, group_id, agent, folder)?;
    }
    let reports = update_folders(home, group_id, QUIET, None)?;
    match reports.into_iter().find(|(name, _)| name == agent) {
        Some((_, Err(error))) => Err(other(error)),
        Some((
            _,
            Ok(Report {
                step:
                    Step::Held(
                        DeleteGuardReason::AllFilesDeleted { .. }
                        | DeleteGuardReason::WorkspaceMissing { .. },
                    ),
                ..
            }),
        )) => Err(other(
            "the agent folder is empty or missing; restore it or confirm the deletion",
        )),
        // An agent goes on with its own unfinished work, but never starts in a new folder
        // that is not filled.
        Some((_, Ok(report))) if !new || report.step == Step::Current => Ok(()),
        _ => Err(other("the agent folder is not ready")),
    }
}

/// Agents that may write here now. A stopped or removed agent keeps its files and place.
fn active_agents(home: &HomeLayout, group_id: &str) -> io::Result<BTreeSet<String>> {
    let id = SharedGroupStore::new(home, group_id)?.local_id()?;
    let group = GroupStore::new(home.clone())?.load(&id)?;
    Ok(cccc_core::actors::visible(&group)
        .filter(|a| a.enabled)
        .map(|a| a.id.clone())
        .chain(["user".to_owned()])
        .collect())
}

/// The owner fixes the last save of every removed member that counts, like the last message
/// in the chat. Members pass this on, so later saves count nowhere. Whoever opens the history
/// does this first, so nothing that arrives after the removal can still count.
fn end_removed(home: &HomeLayout, store: &mut WorkspaceStore) -> io::Result<()> {
    let engine = store.engine();
    let roster = engine.roster();
    let ended = |handle: &str| {
        engine
            .cutoffs()
            .and_then(|c| c.cutoff_for(handle))
            .is_some()
    };
    let mut removed = roster.members.iter().filter(|m| m.removed.is_some());
    if removed.all(|m| ended(&m.handle)) {
        return Ok(());
    }
    let identity = InstanceIdentity::load(home)?;
    if roster.owner_key != identity.public_key_b64 {
        return Ok(());
    }
    let (epoch, mut last) = engine
        .cutoffs()
        .map(|c| (c.epoch, c.final_seqs.clone()))
        .unwrap_or_default();
    let seqs = engine.author_seqs();
    for member in roster.members.iter().filter(|m| m.removed.is_some()) {
        let seq = seqs.get(&member.handle).copied().unwrap_or(0);
        last.entry(member.handle.clone()).or_insert(seq);
    }
    let mut next = WorkspaceCutoffs::create(roster, epoch + 1, last);
    next.sign(&identity).map_err(other)?;
    let engine = store.engine_mut();
    engine.apply_workspace_cutoffs(next).map_err(other)?;
    store.persist()
}

/// Save finished local edits and write other members' changes into every local folder.
pub(super) fn update_folders(
    home: &HomeLayout,
    group_id: &str,
    quiet: Duration,
    decision: Option<(&str, Deletions<'_>)>,
) -> io::Result<Vec<(String, Result<Report, String>)>> {
    if SharedGroupStore::new(home, group_id)?.is_leaving() {
        // The files stay as they are.
        return Ok(Vec::new());
    }
    let identity = InstanceIdentity::load(home)?;
    let active = active_agents(home, group_id)?;
    let reports = with_store(home, group_id, |store, watches| {
        let author = own_handle(store, &identity)?;
        let path = checkouts_path(home, group_id);
        let mut list: Vec<Checkout> = read_json(&path)?;
        let before = list.clone();
        let mut reports = Vec::new();
        for item in list.iter_mut().filter(|c| active.contains(&c.agent)) {
            let decision = decision.filter(|(agent, _)| *agent == item.agent);
            let options = Options {
                // Another agent may be in the middle of an edit.
                quiet: decision.map_or(quiet, |_| Duration::ZERO),
                deletions: decision.map_or(Deletions::Hold, |(_, deletions)| deletions),
            };
            let watch = watches.entry(item.root.clone()).or_default();
            // One unreadable folder must not stop the others.
            let report = checkout::step(store, &identity, &author, item, watch, &options);
            reports.push((item.agent.clone(), report.map_err(|e| e.to_string())));
        }
        store.persist()?;
        if list != before {
            write_secret_json(&path, &list)?;
        }
        Ok(reports)
    })?;
    lock(&slot(home, group_id)).last = reports.iter().cloned().collect();
    Ok(reports)
}

/// What the person sees: each folder, why one is waiting, and open conflicts.
pub fn folder_status(home: &HomeLayout, group_id: &str) -> io::Result<serde_json::Value> {
    if !has_folder(home, group_id) {
        return Ok(serde_json::json!({
            "started": false, "folders": [], "to_update": members_to_update(home, group_id)?,
        }));
    }
    let list: Vec<Checkout> = read_json(&checkouts_path(home, group_id))?;
    let (main, conflicts) = with_store(home, group_id, |store, _| {
        let main = store.engine_mut().head_state().map_err(other)?;
        Ok((main, resolve::open_conflicts(store).map_err(other)?))
    })?;
    let last = lock(&slot(home, group_id)).last.clone();
    let merging = merges::merging(home, group_id)?;
    let choose = merges::left_to_people(home, group_id, &conflicts)?;
    let folders: Vec<_> = list
        .iter()
        .map(|item| {
            let (state, detail) = match last.get(&item.agent) {
                None => ("starting", serde_json::Value::Null),
                Some(Err(error)) => ("error", serde_json::json!(error)),
                Some(Ok(report)) => match &report.step {
                    Step::Current => ("current", serde_json::Value::Null),
                    Step::Editing => ("editing", serde_json::Value::Null),
                    Step::Held(reason) => {
                        let mut detail = held(reason);
                        detail["id"] = serde_json::json!(report.missing);
                        ("held", detail)
                    }
                    Step::Blocked(path) => ("blocked", serde_json::json!(path)),
                },
            };
            let skipped = match last.get(&item.agent) {
                Some(Ok(report)) => serde_json::json!(report.skipped),
                _ => serde_json::json!([]),
            };
            serde_json::json!({
                "agent": item.agent, "path": item.root, "state": state, "detail": detail,
                "skipped": skipped, "up_to_date": item.base_heads == main.heads,
            })
        })
        .collect();
    Ok(serde_json::json!({
        "started": true,
        "folders": folders,
        "files": main.tree.len(),
        "version": main.tree_hash,
        "conflicts": conflicts.iter().take(SHOWN_CONFLICTS).map(|c| {
            let mut value = conflict_json(c);
            value["merging"] = serde_json::json!(merging.get(&c.record.id));
            // Agents settle the others.
            value["choose"] = serde_json::json!(choose.contains(&c.record.id));
            value
        }).collect::<Vec<_>>(),
        "conflict_count": conflicts.len(),
        "paused": main.paused_authors.keys().collect::<Vec<_>>(),
    }))
}

/// How many choices wait for the person here. `None` while the folder is busy, so nobody
/// waits for a long update.
#[must_use]
pub fn waiting_decisions(home: &HomeLayout, group_id: &str) -> Option<usize> {
    if !has_folder(home, group_id) {
        return Some(0);
    }
    let slot = slot(home, group_id);
    let mut slot = slot.try_lock().ok()?;
    let held = slot
        .last
        .values()
        .filter(|r| matches!(r, Ok(report) if matches!(report.step, Step::Held(_))))
        .count();
    // Not opened yet: the first background pass does that.
    let store = slot.store.as_mut()?;
    let open = resolve::open_conflicts(store).ok()?;
    if open.is_empty() {
        return Some(held);
    }
    Some(held + merges::left_to_people(home, group_id, &open).ok()?.len())
}

fn held(reason: &DeleteGuardReason) -> serde_json::Value {
    match reason {
        DeleteGuardReason::WorkspaceMissing { .. } => serde_json::json!({"missing": true}),
        DeleteGuardReason::AllFilesDeleted { previous_count } => {
            serde_json::json!({"deleted": previous_count, "of": previous_count})
        }
        DeleteGuardReason::MassDelete {
            deleted_count,
            previous_count,
            sample_paths,
        } => serde_json::json!({
            "deleted": deleted_count, "of": previous_count, "examples": sample_paths,
        }),
    }
}

/// The person decided about the files missing from this folder: they go for everyone, or
/// come back.
pub fn decide_deletions(
    home: &HomeLayout,
    group_id: &str,
    agent: &str,
    decision: Deletions<'_>,
) -> io::Result<()> {
    update_folders(home, group_id, QUIET, Some((agent, decision)))?;
    if decision == Deletions::Restore {
        // Look again, so the status is right at once.
        update_folders(home, group_id, QUIET, None)?;
    }
    wake(home);
    Ok(())
}

fn own_handle(store: &WorkspaceStore, identity: &InstanceIdentity) -> io::Result<String> {
    store
        .engine()
        .roster()
        .member_by_key(&identity.public_key_b64)
        .filter(|m| m.removed.is_none())
        .map(|m| m.handle.clone())
        .ok_or_else(|| other("not a member of this Group"))
}

/// Both versions of one conflict, compared.
pub fn compare_conflict(
    home: &HomeLayout,
    group_id: &str,
    id: &str,
) -> io::Result<serde_json::Value> {
    let (conflict, diff) = with_store(home, group_id, |store, _| {
        resolve::compare(store, id).map_err(other)
    })?;
    let mut value = conflict_json(&conflict);
    let (diff, truncated) = shown(diff);
    value["truncated"] = serde_json::json!(truncated);
    value["diff"] = serde_json::json!(diff);
    Ok(value)
}

/// A comparison as far as it is shown, and whether something was left out.
fn shown(diff: Option<String>) -> (Option<String>, bool) {
    let long = diff.as_ref().is_some_and(|d| d.len() > SHOWN_DIFF);
    let diff = diff.map(|mut diff| {
        diff.truncate(diff.floor_char_boundary(SHOWN_DIFF));
        diff
    });
    (diff, long)
}

fn kind(kind: history::Kind) -> &'static str {
    match kind {
        history::Kind::Added => "added",
        history::Kind::Changed => "changed",
        history::Kind::Deleted => "deleted",
        history::Kind::Kept => "kept",
    }
}

/// Changes in the shared folder, newest first.
pub fn folder_history(
    home: &HomeLayout,
    group_id: &str,
    before: Option<&str>,
    merges: bool,
    limit: usize,
) -> io::Result<serde_json::Value> {
    let page = with_store(home, group_id, |store, _| {
        history::history(store, before, merges, limit.clamp(1, SHOWN_CHANGES)).map_err(other)
    })?;
    let changes: Vec<_> = page
        .changes
        .into_iter()
        .map(|change| {
            let files: Vec<_> = change
                .files
                .iter()
                .take(SHOWN_FILES)
                .map(|f| serde_json::json!({"path": f.path, "change": kind(f.kind), "latest": f.latest}))
                .collect();
            serde_json::json!({
                "id": change.id,
                "author": change.author,
                "agent": change.agent,
                "received_at": change.received_at,
                "kind": if change.merged { "merge" } else { "edit" },
                "files": files,
                "file_count": change.files.len(),
                "changed_since": change.files.iter().filter(|f| !f.latest).count(),
            })
        })
        .collect();
    Ok(serde_json::json!({
        "changes": changes, "next": page.next, "version": page.version,
    }))
}

/// One file of one change.
pub fn folder_change(
    home: &HomeLayout,
    group_id: &str,
    id: &str,
    path: &str,
) -> io::Result<serde_json::Value> {
    let detail = with_store(home, group_id, |store, _| {
        history::change(store, id, path).map_err(other)
    })?;
    let (diff, truncated) = shown(detail.diff);
    let other = detail.other.map(|other| {
        let (diff, truncated) = shown(other.diff);
        serde_json::json!({
            "author": other.author,
            "agent": other.agent,
            "deleted": other.deleted,
            "diff": diff,
            "truncated": truncated,
        })
    });
    Ok(serde_json::json!({
        "path": detail.file.path,
        "change": kind(detail.file.kind),
        "latest": detail.file.latest,
        "diff": diff,
        "truncated": truncated,
        "now": detail.now,
        "other": other,
    }))
}

/// Bring back an earlier version for everyone. Returns how many files that changed.
pub fn folder_restore(
    home: &HomeLayout,
    group_id: &str,
    id: &str,
    path: Option<&str>,
    to: To,
    now: Option<&str>,
) -> io::Result<usize> {
    let identity = InstanceIdentity::load(home)?;
    // Edits that are not saved yet merge with it instead of getting lost.
    update_folders(home, group_id, QUIET, None)?;
    let files = with_store(home, group_id, |store, _| {
        let author = own_handle(store, &identity)?;
        history::restore(store, &identity, &author, id, path, to, now).map_err(other)
    })?;
    update_folders(home, group_id, QUIET, None)?;
    wake(home);
    Ok(files)
}

const SHOWN_DIFF: usize = 128 * 1024;
const SHOWN_CHANGES: usize = 50;
const SHOWN_FILES: usize = 20;
const SHOWN_CONFLICTS: usize = 100;

fn conflict_json(conflict: &OpenConflict) -> serde_json::Value {
    let record = &conflict.record;
    serde_json::json!({
        "id": record.id,
        "kind": record.kind,
        "path": record.chosen.path,
        "other_path": record.other.path,
        // What the person sees now, sent back with their choice.
        "now": conflict.seen(),
        "author": record.chosen.origin.author,
        "agent": record.chosen.origin.agent,
        "other_author": record.other.origin.author,
        "other_agent": record.other.origin.agent,
        "other_deleted": record.other.entry.is_none(),
        "same": conflict.is_same(),
        "can_swap": conflict.can_swap(),
        "can_keep_both": conflict.can_keep_both(),
    })
}

/// Settle one conflict for everyone.
pub fn resolve_conflict(
    home: &HomeLayout,
    group_id: &str,
    id: &str,
    seen: Option<&str>,
    keep: Keep,
) -> io::Result<()> {
    let identity = InstanceIdentity::load(home)?;
    with_store(home, group_id, |store, _| {
        let author = own_handle(store, &identity)?;
        resolve::resolve(store, &identity, &author, id, seen, keep).map_err(other)
    })?;
    update_folders(home, group_id, QUIET, None)?;
    wake(home);
    Ok(())
}

/// Background pass for one Group. Never more than one at a time.
pub(super) fn spawn_update(home: &HomeLayout, group_id: &str) {
    if !has_folder(home, group_id) {
        return;
    }
    let Some(running) = Running::start(home, group_id, None) else {
        return;
    };
    let (home, group_id) = (home.clone(), group_id.to_owned());
    tokio::task::spawn_blocking(move || {
        let _running = running;
        match update_folders(&home, &group_id, QUIET, None) {
            Ok(reports) => {
                if reports
                    .iter()
                    .any(|(_, r)| r.as_ref().is_ok_and(|r| r.saved.is_some()))
                {
                    wake(&home);
                }
                for (agent, report) in reports {
                    if let Err(error) = report {
                        tracing::warn!(group_id, agent, error, "could not update a shared folder");
                    }
                }
            }
            Err(error) => {
                tracing::warn!(%error, group_id, "could not update the shared folder");
                return;
            }
        }
        match merges::run(&home, &group_id, merges::TURN, QUIET, merges::look) {
            Ok(false) => {}
            Ok(true) => wake(&home),
            Err(error) => tracing::warn!(%error, group_id, "could not have a conflict merged"),
        }
    });
}

type Lane = (PathBuf, String, Option<[u8; 32]>);

struct Running(Lane);

impl Running {
    fn lanes() -> &'static Mutex<BTreeSet<Lane>> {
        static LANES: OnceLock<Mutex<BTreeSet<Lane>>> = OnceLock::new();
        LANES.get_or_init(Default::default)
    }

    fn start(home: &HomeLayout, group_id: &str, peer: Option<[u8; 32]>) -> Option<Self> {
        let lane = (home.root().to_path_buf(), group_id.to_owned(), peer);
        // Build the guard only for a free lane. Dropping one frees its lane.
        let free = lock(Self::lanes()).insert(lane.clone());
        if free { Some(Self(lane)) } else { None }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        lock(Self::lanes()).remove(&self.0);
    }
}

/// Answer an active member. Runs on the inbound blocking worker.
pub(super) fn serve(home: &HomeLayout, peer: &str, group_id: &str, ask: Ask) -> io::Result<Reply> {
    let members = SharedGroupStore::new(home, group_id)?;
    active_member(&members, peer).ok_or_else(|| other("not a member of this Group"))?;
    if !has_folder(home, group_id) {
        return Ok(Reply::Nothing);
    }
    let known = match ask {
        Ask::State => drafts(home, group_id)?,
        _ => Drafts::default(),
    };
    with_history(home, group_id, |store| {
        let engine = store.engine();
        Ok(match ask {
            Ask::State => Reply::State {
                heads: engine.author_heads().clone(),
                cutoffs: engine.cutoffs().cloned(),
                proofs: engine.equivocation_proofs(),
                voided: engine.voided_headers(),
                drafts: Box::new(known),
            },
            Ask::Records {
                author,
                from,
                limit,
            } => {
                let mut records = Vec::new();
                let mut size = 0;
                for record in engine.author_records(&author, from).take(limit) {
                    size += serde_json::to_vec(record)?.len();
                    if size > PAGE && !records.is_empty() {
                        break;
                    }
                    records.push(record.clone());
                }
                Reply::Records { records }
            }
            Ask::Files { hashes } => {
                let (mut files, mut large) = (Vec::new(), Vec::new());
                let mut size = 0;
                for hash in hashes.into_iter().take(MAX_HASHES) {
                    let Some((data, total)) = engine.blobs().read_part(&hash, 0, PAGE) else {
                        continue;
                    };
                    if data.len() as u64 != total {
                        large.push(hash);
                        continue;
                    }
                    // Checked while reading. A damaged file is fetched anew instead of sent.
                    let Some(data) = engine.blobs().load(&hash) else {
                        continue;
                    };
                    if size + data.len() > PAGE && !files.is_empty() {
                        break;
                    }
                    size += data.len();
                    files.push((hash, STANDARD.encode(data.as_slice())));
                }
                Reply::Files { files, large }
            }
            Ask::Part { hash, offset } => {
                let (data, size) = engine
                    .blobs()
                    .read_part(&hash, offset, PAGE)
                    .ok_or_else(|| other("unknown file"))?;
                Reply::Part {
                    data: STANDARD.encode(data),
                    size,
                }
            }
        })
    })
}

/// When the latest complete pull from each member began.
fn pulled() -> &'static Mutex<BTreeMap<Lane, Instant>> {
    static PULLED: OnceLock<Mutex<BTreeMap<Lane, Instant>>> = OnceLock::new();
    PULLED.get_or_init(Default::default)
}

/// Whether the owner has everything a leaving member shared. Its later saves will not count.
/// A member whose files cannot be reached must still be able to leave.
pub(super) fn may_leave(home: &HomeLayout, group_id: &str, peer: &str) -> bool {
    const LONGEST: Duration = Duration::from_secs(2 * 60);
    static ASKED: OnceLock<Mutex<BTreeMap<Lane, Instant>>> = OnceLock::new();
    if !has_folder(home, group_id) {
        return true;
    }
    let lane = (
        home.root().to_path_buf(),
        group_id.to_owned(),
        super::key_bytes(peer),
    );
    let mut asked = lock(ASKED.get_or_init(Default::default));
    let since = *asked.entry(lane.clone()).or_insert_with(Instant::now);
    let complete = lock(pulled()).get(&lane).is_some_and(|at| *at > since);
    let done = complete || since.elapsed() > LONGEST;
    if done {
        asked.remove(&lane);
    }
    done
}

/// Pull from a member in the background, so a large file never delays the chat.
pub(super) fn spawn_pull(
    home: &HomeLayout,
    group_id: &str,
    peer: [u8; 32],
    addresses: Vec<String>,
) {
    static WAIT: OnceLock<Mutex<BTreeMap<Lane, Instant>>> = OnceLock::new();
    let wait = WAIT.get_or_init(Default::default);
    let lane = (home.root().to_path_buf(), group_id.to_owned(), Some(peer));
    if lock(wait).get(&lane).is_some_and(|t| *t > Instant::now()) {
        return;
    }
    let Some(running) = Running::start(home, group_id, Some(peer)) else {
        return;
    };
    let (home, group_id) = (home.clone(), group_id.to_owned());
    tokio::spawn(async move {
        let _running = running;
        let started = Instant::now();
        let result = pull(&home, &group_id, peer, &addresses).await;
        if result.is_ok() {
            lock(pulled()).insert(lane.clone(), started);
        }
        match result {
            Ok(true) => wake(&home),
            Ok(false) if has_folder(&home, &group_id) => {}
            Ok(false) => {
                lock(wait).insert(lane, Instant::now() + RETRY);
            }
            Err(error) => {
                tracing::debug!(%error, group_id, "could not pull the shared folder");
                lock(wait).insert(lane, Instant::now() + RETRY);
            }
        }
    });
}

/// Fetch everything a member has and this instance lacks. True if the history grew.
pub(super) async fn pull(
    home: &HomeLayout,
    group_id: &str,
    peer: [u8; 32],
    addresses: &[String],
) -> io::Result<bool> {
    // One at a time per Group, so two members do not send the same files.
    static PULLS: OnceLock<Mutex<BTreeMap<Key, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    let turn = lock(PULLS.get_or_init(Default::default))
        .entry((home.root().to_path_buf(), group_id.to_owned()))
        .or_default()
        .clone();
    let _turn = turn.lock().await;
    let source = Source {
        home,
        group_id,
        peer,
        // Files travel over direct connections only, as before.
        addresses: addresses
            .iter()
            .filter(|a| direct_address(a).is_some())
            .cloned()
            .collect(),
    };
    let reply = source.ask(Ask::State).await?;
    if matches!(reply, Reply::Nothing | Reply::State { .. }) {
        let lane = (home.root().to_path_buf(), group_id.to_owned(), Some(peer));
        lock(supporting()).insert(lane);
    }
    let Reply::State {
        heads,
        cutoffs,
        proofs,
        voided,
        drafts,
    } = reply
    else {
        return match reply {
            Reply::Nothing => Ok(false),
            _ => Err(other("unexpected reply")),
        };
    };
    if !has_folder(home, group_id) {
        // Only the owner starts a folder. Any member that has it can pass it on.
        let roster = SharedGroupStore::new(home, group_id)?.roster()?;
        if !heads.contains_key(&roster.owner().handle) {
            return Ok(false);
        }
        let drafts = drafts.verified(&roster)?;
        let (home, group_id) = (home.clone(), group_id.to_owned());
        blocking(move || begin(&home, &group_id, |_| Ok(drafts))).await?;
    }
    let mut changed = source
        .store(move |store| {
            let engine = store.engine_mut();
            let mut changed = false;
            if let Some(next) = cutoffs
                && engine.cutoffs().is_none_or(|own| next.epoch > own.epoch)
            {
                engine.apply_workspace_cutoffs(next).map_err(other)?;
                changed = true;
            }
            for proof in proofs {
                changed |= engine.import_equivocation_proof(proof).map_err(other)?;
            }
            for header in voided {
                changed |= engine.import_voided_header(header).map_err(other)?;
            }
            Ok(changed)
        })
        .await?;
    let lost = source
        .store(|store| Ok(store.engine().blobs().lost()))
        .await?;
    if !lost.is_empty()
        && let Err(error) = source.files(lost).await
    {
        tracing::debug!(%error, group_id, "could not repair the shared folder history");
    }
    // A save can build on another author's save, so repeat until nothing moves. Trouble
    // with one author never keeps the others' saves away.
    loop {
        let (mut moved, mut trouble) = (false, None);
        for (author, (last, id)) in &heads {
            match source.author(author, *last, id).await {
                Ok(more) => moved |= more,
                Err(error) => {
                    tracing::debug!(%error, group_id, author, "could not pull a member's saves");
                    let gone = error.kind() == io::ErrorKind::ConnectionAborted;
                    trouble = Some(error);
                    if gone {
                        break;
                    }
                }
            }
        }
        changed |= moved;
        match trouble {
            Some(error) if !changed => return Err(error),
            None if moved => {}
            _ => return Ok(changed),
        }
    }
}

enum Next {
    Fetch(u64, String),
    Compare(u64, String),
    Fork(u64),
}

struct Source<'a> {
    home: &'a HomeLayout,
    group_id: &'a str,
    peer: [u8; 32],
    addresses: Vec<String>,
}

impl Source<'_> {
    async fn ask(&self, ask: Ask) -> io::Result<Reply> {
        let request = Request::Workspace {
            group_id: self.group_id.to_owned(),
            ask,
        };
        match call(self.home, self.peer, &self.addresses, &request)
            .await
            .map_err(|e| io::Error::new(io::ErrorKind::ConnectionAborted, e))?
        {
            Response::Workspace { reply } => Ok(reply),
            Response::Refused { reason } => Err(other(reason)),
            _ => Err(other("unexpected reply")),
        }
    }

    async fn store<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut WorkspaceStore) -> io::Result<T> + Send + 'static,
    ) -> io::Result<T> {
        let (home, group_id) = (self.home.clone(), self.group_id.to_owned());
        blocking(move || with_store(&home, &group_id, |store, _| work(store))).await
    }

    async fn records(&self, author: &str, from: u64, limit: usize) -> io::Result<Vec<SaveRecord>> {
        let ask = Ask::Records {
            author: author.to_owned(),
            from,
            limit,
        };
        match self.ask(ask).await? {
            Reply::Records { records } => Ok(records),
            _ => Err(other("unexpected reply")),
        }
    }

    async fn record(&self, author: &str, seq: u64) -> io::Result<Option<SaveRecord>> {
        let first = self.records(author, seq, 1).await?.into_iter().next();
        Ok(first.filter(|r| r.author == author && r.seq == seq))
    }

    /// Both histories of this author differ at `seq`. Each save names the one before, so
    /// they are equal up to some save and differ from there on. That save is the proof
    /// that leads every member to the same result.
    async fn fork(&self, author: &str, seq: u64) -> io::Result<bool> {
        let (mut same, mut differs, mut proof) = (0, seq, None);
        while differs - same > 1 || proof.is_none() {
            let at = if differs - same > 1 {
                same + (differs - same) / 2
            } else {
                differs
            };
            let theirs = self
                .record(author, at)
                .await?
                .ok_or_else(|| other("unexpected saves"))?;
            let (name, id) = (author.to_owned(), record_id(&theirs));
            let equal = self
                .store(move |s| Ok(s.engine().author_save(&name, at) == Some(id.as_str())))
                .await?;
            if equal {
                if at == differs {
                    return Err(other("unexpected saves"));
                }
                same = at;
            } else {
                (differs, proof) = (at, Some(theirs));
            }
        }
        let proof = proof.expect("the loop ends with one");
        self.store(move |store| {
            let found = store.engine_mut().import_record(proof).map_err(other)?;
            Ok(matches!(found, ImportOutcome::Equivocated(_)))
        })
        .await
    }

    /// Fetch one author's saves up to `last`, whose id at the member is `id`.
    async fn author(&self, author: &str, last: u64, id: &str) -> io::Result<bool> {
        let mut moved = false;
        loop {
            let (name, id) = (author.to_owned(), id.to_owned());
            let next = self
                .store(move |store| {
                    let engine = store.engine();
                    if engine.roster().member(&name).is_none() {
                        return Ok(None);
                    }
                    // Another save under a number that is already here proves that the
                    // author signed twice.
                    if let Some(own) = engine.author_save(&name, last) {
                        return Ok((own != id).then_some(Next::Fork(last)));
                    }
                    let (seq, own) = engine
                        .author_heads()
                        .get(&name)
                        .cloned()
                        .unwrap_or_default();
                    let end = engine.cutoffs().and_then(|c| c.cutoff_for(&name));
                    if engine.paused_authors().contains_key(&name) {
                        // Already stopped, but the histories may part even earlier.
                        return Ok((seq > 0).then_some(Next::Compare(seq, own)));
                    }
                    let more = seq < end.map_or(last, |end| last.min(end));
                    Ok(more.then_some(Next::Fetch(seq + 1, own)))
                })
                .await?;
            let (from, prev) = match next {
                None => return Ok(moved),
                Some(Next::Fork(seq)) => return self.fork(author, seq).await,
                Some(Next::Compare(seq, own)) => {
                    return match self.record(author, seq).await? {
                        Some(theirs) if record_id(&theirs) != own => self.fork(author, seq).await,
                        _ => Ok(moved),
                    };
                }
                Some(Next::Fetch(from, prev)) => (from, prev),
            };
            let mut records = self.records(author, from, usize::MAX).await?;
            if from > 1 && records.first().is_some_and(|r| r.prev != prev) {
                return self.fork(author, from - 1).await;
            }
            let valid = records
                .iter()
                .zip(from..)
                .all(|(r, seq)| r.author == author && r.seq == seq);
            if records.is_empty() || !valid {
                return Err(other("unexpected saves"));
            }
            // The member may not know yet that this author was removed.
            let name = author.to_owned();
            let end = self
                .store(move |s| Ok(s.engine().cutoffs().and_then(|c| c.cutoff_for(&name))))
                .await?;
            records.retain(|r| end.is_none_or(|end| r.seq <= end));
            if records.is_empty() {
                return Ok(moved);
            }
            // Check the signatures before fetching anything they name.
            let (records, missing) = self
                .store(move |store| {
                    let mut missing = BTreeSet::new();
                    for record in &records {
                        verify_record_standalone(
                            store.engine().roster(),
                            store.engine().cutoffs(),
                            record,
                        )
                        .map_err(other)?;
                        for entry in record.tree.values() {
                            if !store.engine().blobs().contains(&entry.blob) {
                                missing.insert(entry.blob.clone());
                            }
                        }
                    }
                    Ok((records, missing))
                })
                .await?;
            self.files(missing).await?;
            let accepted = self
                .store(move |store| {
                    let mut accepted = false;
                    for record in records {
                        match store.engine_mut().import_record(record).map_err(other)? {
                            ImportOutcome::Accepted { .. } => accepted = true,
                            ImportOutcome::Duplicate { .. } => {}
                            ImportOutcome::Equivocated(_) => return Ok((true, false)),
                            ImportOutcome::Waiting { .. } => return Ok((accepted, true)),
                        }
                    }
                    Ok((accepted, false))
                })
                .await?;
            moved |= accepted.0;
            if accepted.1 || !accepted.0 {
                return Ok(moved);
            }
        }
    }

    async fn files(&self, mut missing: BTreeSet<String>) -> io::Result<()> {
        while !missing.is_empty() {
            let hashes: Vec<String> = missing.iter().take(MAX_HASHES).cloned().collect();
            let Reply::Files { files, large } = self.ask(Ask::Files { hashes }).await? else {
                return Err(other("unexpected reply"));
            };
            let before = missing.len();
            missing.retain(|hash| !files.iter().any(|(h, _)| h == hash));
            for hash in large {
                if missing.remove(&hash) {
                    self.large(hash).await?;
                }
            }
            if missing.len() == before {
                return Err(other("the member lacks a file of its own save"));
            }
            self.store(move |store| {
                for (hash, data) in files {
                    let data = STANDARD.decode(data).map_err(other)?;
                    let blobs = store.engine_mut().blobs_mut();
                    blobs.put_verified(&hash, data).map_err(other)?;
                }
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    /// An interrupted download continues where it stopped, also from another member.
    async fn large(&self, hash: String) -> io::Result<()> {
        let dir = root(self.home, self.group_id).join("parts");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(&hash);
        loop {
            let offset = std::fs::metadata(&path).map_or(0, |meta| meta.len());
            let ask = Ask::Part {
                hash: hash.clone(),
                offset,
            };
            let Reply::Part { data, size } = self.ask(ask).await? else {
                return Err(other("unexpected reply"));
            };
            let data = STANDARD.decode(data).map_err(other)?;
            let end = offset + data.len() as u64;
            if end > size || data.is_empty() && end < size {
                std::fs::remove_file(&path)?;
                return Err(other("damaged download"));
            }
            let part = path.clone();
            blocking(move || {
                std::fs::File::options()
                    .create(true)
                    .append(true)
                    .open(part)?
                    .write_all(&data)
            })
            .await?;
            if end == size {
                break;
            }
        }
        self.store(move |store| {
            let data = std::fs::read(&path)?;
            let stored = store.engine_mut().blobs_mut().put_verified(&hash, data);
            std::fs::remove_file(&path)?;
            stored.map_err(other)
        })
        .await
    }
}

/// Forget open histories, so another process or a restarted endpoint can take over.
pub(super) fn close(home: &HomeLayout) {
    for group_id in SharedGroupStore::list(home).unwrap_or_default() {
        lock(&slot(home, &group_id)).store = None;
    }
}

pub(super) fn answer(home: &HomeLayout, peer: [u8; 32], group_id: &str, ask: Ask) -> Response {
    match serve(home, &key_b64(peer), group_id, ask) {
        Ok(reply) => Response::Workspace { reply },
        Err(error) => {
            tracing::debug!(%error, group_id, "refused a shared folder request");
            super::refused("shared folder unavailable")
        }
    }
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod tests;
