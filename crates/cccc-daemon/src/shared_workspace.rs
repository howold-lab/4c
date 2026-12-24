//! Folder workers have the lifetime of the daemon, not that of an open Web
//! panel. The integrated binary supplies the implementation on supported hosts.
use crate::dispatch::OpError;
pub use crate::ops::actor_runtime::has_workspace_session;
use cccc_core::{GroupDoc, HomeLayout};
use futures_util::future::BoxFuture;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

pub type Reply = BoxFuture<'static, Result<Value, String>>;
static HANDLER: OnceLock<fn(HomeLayout, Value) -> Reply> = OnceLock::new();

pub fn register(handler: fn(HomeLayout, Value) -> Reply) {
    let _ = HANDLER.set(handler);
}

pub(crate) fn enabled() -> bool {
    HANDLER.get().is_some()
}

// A daemon restores one Home under its exclusive daemon lock. Its first
// background folder scan must not assign a new directory to a session that
// has not yet been relaunched. Chat replication can proceed meanwhile.
static RESTORING: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

pub(crate) struct Restoring(PathBuf);

pub(crate) fn restoring(home: &HomeLayout) -> Restoring {
    let path = home.root().to_owned();
    RESTORING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(path.clone());
    Restoring(path)
}

impl Drop for Restoring {
    fn drop(&mut self) {
        RESTORING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

// Like the device-session host, called from blocking daemon dispatch.
pub(crate) fn call(home: &HomeLayout, body: Value) -> Result<Value, OpError> {
    let handler = HANDLER
        .get()
        .ok_or_else(|| OpError::new("workspace_unavailable", "Workspace host unavailable"))?;
    let runtime = tokio::runtime::Handle::try_current()
        .map_err(|e| OpError::new("workspace_unavailable", e.to_string()))?;
    tokio::task::block_in_place(|| runtime.block_on(handler(home.clone(), body)))
        .map_err(|error| OpError::new("workspace_error", error))
}

// Never hold up chat replication on a large checkout or an unavailable owner.
pub(crate) fn reconcile(home: &HomeLayout, wire: &str) {
    if let Some(handler) = HANDLER.get() {
        if RESTORING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(home.root())
        {
            return;
        }
        let job = handler(home.clone(), json!({"action":"reconcile","wire":wire}));
        tokio::spawn(async move {
            if let Err(error) = job.await {
                tracing::debug!(%error, "shared folder reconciliation deferred");
            }
        });
    }
}

pub(crate) fn prepare_launch(
    home: &HomeLayout,
    group: &GroupDoc,
    actor: &cccc_contracts::Actor,
    restoring: bool,
) -> Result<Option<GroupDoc>, OpError> {
    if !enabled()
        || !group.extra.contains_key("shared_group")
        || actor.internal_kind.is_some()
        || !actor.external_session_id.is_empty()
        || !actor.enabled
    {
        return Ok(None);
    }
    let result = call(
        home,
        json!({"action":"launch","group_id":group.group_id,"actor":actor.id,"restoring":restoring,
        "generation":cccc_core::actors::generation_identity(actor)}),
    )?;
    if result["managed"] != true {
        return Ok(None);
    }
    let updated = cccc_core::GroupStore::new(home.clone())
        .and_then(|store| store.load(&group.group_id))
        .map_err(OpError::io)?;
    let current = cccc_core::actors::find(&updated, &actor.id)
        .filter(|a| {
            a.enabled
                && cccc_core::actors::generation_identity(a)
                    == cccc_core::actors::generation_identity(actor)
        })
        .ok_or_else(|| OpError::invalid("Agent changed while preparing the shared folder"))?;
    if cccc_core::group_scope::effective_scope(&updated, Some(current))
        .is_none_or(|s| result["path"] != s.url)
    {
        return Err(OpError::invalid(
            "Shared working directory changed during startup",
        ));
    }
    Ok(Some(updated))
}

pub(crate) fn retire(home: &HomeLayout, wire: &str) {
    if enabled()
        && let Err(err) = call(home, json!({"action":"retire","wire":wire}))
    {
        tracing::warn!(%wire,error=%err.message,"will retry folder cleanup");
    }
}
