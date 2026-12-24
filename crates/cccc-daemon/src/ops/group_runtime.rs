use cccc_contracts::GroupState;
use cccc_core::actors;
use cccc_core::{GroupDoc, registry::GroupMeta};
use serde_json::{Value, json};

use crate::ops::actor_runtime_status;

pub fn status(home: &cccc_core::HomeLayout, group: &GroupDoc) -> Value {
    crate::session_owner::read_scope(|| status_snapshot(home, group))
}

fn status_snapshot(home: &cccc_core::HomeLayout, group: &GroupDoc) -> Value {
    if crate::session_owner::require_available(home, Some(&group.group_id), None).is_err() {
        return json!({"lifecycle_state":group.state,"available":false});
    }
    let running: Vec<_> = group
        .actors
        .iter()
        .filter(|actor| actor.enabled && actor_runtime_status::resolve(home, group, actor).running)
        .collect();
    let lifecycle = if running.is_empty() && group.state == GroupState::Stopped {
        GroupState::Stopped
    } else {
        group.state
    };
    json!({
        "lifecycle_state": lifecycle,
        "available": true,
        "runtime_running": !running.is_empty(),
        "running_actor_count": running.len(),
        "has_running_foreman": running.iter().any(|actor| {
            actors::effective_role(group, &actor.id) == Some(cccc_contracts::ActorRole::Foreman)
        }),
    })
}

/// A local default address, independent of the shared Group's owner role.
/// Never promote the next actor when the first visible one is unavailable.
pub(super) fn local_foreman_id<'a>(
    home: &cccc_core::HomeLayout,
    group: &'a GroupDoc,
) -> Option<&'a str> {
    let shared = group
        .extra
        .get(cccc_core::shared_group::store::SHARED_GROUP_KEY)?
        .as_object()?;
    let actor = actors::visible(group).next()?;
    if !actor.enabled
        || shared.get("read_only") == Some(&Value::Bool(true))
        || shared.get("leaving") == Some(&Value::Bool(true))
        || shared
            .get("over_limit")
            .and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().any(|id| id == &actor.id))
        || !actor_runtime_status::resolve(home, group, actor).available
        || !matches!(
            super::actor_runtime::retirement(home, &group.group_id, actor),
            Ok(None)
        )
    {
        return None;
    }
    Some(&actor.id)
}

pub fn group(home: &cccc_core::HomeLayout, group: GroupDoc) -> Value {
    crate::session_owner::read_scope(|| group_snapshot(home, group))
}

fn group_snapshot(home: &cccc_core::HomeLayout, group: GroupDoc) -> Value {
    let runtime_status = status(home, &group);
    let desired_running = group.running;
    let available = runtime_status["available"].as_bool() != Some(false);
    let mut value = serde_json::to_value(&group).unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        if let Some(shared) = object
            .get_mut(cccc_core::shared_group::store::SHARED_GROUP_KEY)
            .and_then(Value::as_object_mut)
        {
            shared.insert(
                "local_foreman_id".into(),
                json!(local_foreman_id(home, &group)),
            );
        }
        // Provider state belongs to its dedicated configuration or diagnostic view.
        object.remove("im");
        object.remove("im_bridge");
        object.remove(actors::WEB_MODEL_BROWSER_TARGETS_KEY);
        object.insert("desired_running".into(), Value::Bool(desired_running));
        object.insert("runtime_status".into(), runtime_status.clone());
        if available {
            object.insert("running".into(), runtime_status["runtime_running"].clone());
        } else {
            // Configuration writes have already succeeded. Omit observations
            // rather than report a failed write or invent a stopped process.
            object.remove("running");
        }
        if let Some(items) = object.get_mut("actors").and_then(Value::as_array_mut) {
            for (item, actor) in items.iter_mut().zip(&group.actors) {
                item["role"] = serde_json::to_value(actors::effective_role(&group, &actor.id))
                    .unwrap_or(Value::Null);
                let status = actor_runtime_status::resolve(home, &group, actor);
                if status.available {
                    item["running"] = Value::Bool(status.running);
                    item["pid"] = status
                        .pid
                        .map_or(Value::Null, |pid| Value::from(u64::from(pid)));
                } else if let Some(item) = item.as_object_mut() {
                    item.remove("running");
                    item.remove("pid");
                    item.extend(super::working_state::runtime_actor_fields(
                        home, actor, &group, false,
                    ));
                }
            }
        }
    }
    value
}

pub fn summary(home: &cccc_core::HomeLayout, meta: GroupMeta, group: &GroupDoc) -> Value {
    crate::session_owner::read_scope(|| summary_snapshot(home, meta, group))
}

fn summary_snapshot(home: &cccc_core::HomeLayout, meta: GroupMeta, group: &GroupDoc) -> Value {
    let runtime_status = status(home, group);
    let mut value = serde_json::to_value(meta).unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        object.insert("desired_running".into(), Value::Bool(group.running));
        object.insert("state".into(), json!(group.state));
        object.insert("runtime_status".into(), runtime_status.clone());
        if let Some(shared) = shared_marker(group) {
            object.insert("shared".into(), shared);
        }
        if runtime_status["available"].as_bool() != Some(false) {
            object.insert("running".into(), runtime_status["runtime_running"].clone());
        } else {
            object.remove("running");
        }
    }
    value
}

/// What the sidebar shows for a shared Group (CCCC_SHARED_GROUP_V1): whether this
/// replica owns it, and the owner's name. Absent for an ordinary Group.
fn shared_marker(group: &GroupDoc) -> Option<Value> {
    let shared = group
        .extra
        .get(cccc_core::shared_group::store::SHARED_GROUP_KEY)?;
    let owner = shared["owner"].as_bool().unwrap_or(false);
    let owner_name = shared["people"]
        .as_array()
        .and_then(|people| people.iter().find(|person| person["owner"] == true))
        .and_then(|person| person["name"].as_str());
    let mut marker = json!({
        "owner": owner,
        "read_only": shared["read_only"].as_bool().unwrap_or(false),
    });
    if let Some(handle) = shared["handle"].as_str() {
        marker["handle"] = json!(handle);
    }
    if let Some(wire_group) = shared["wire_group"].as_str() {
        marker["wire_group"] = json!(wire_group);
    }
    if shared["revoked"]
        .as_object()
        .is_some_and(|revoked| !revoked.is_empty())
    {
        marker["revoked"] = shared["revoked"].clone();
    }
    if let Some(name) = owner_name {
        marker["owner_name"] = json!(name);
    }
    Some(marker)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_groups_are_marked_in_the_list() {
        let temporary = tempfile::tempdir().expect("isolated home");
        let home = cccc_core::HomeLayout::from_path(temporary.path()).expect("layout");
        let store = cccc_core::GroupStore::new(home.clone()).expect("store");
        let mut doc = store.create("shared", "").expect("group");
        let meta = store.list().expect("list").remove(0);
        assert!(summary(&home, meta.clone(), &doc).get("shared").is_none());
        doc.extra.insert(
            cccc_core::shared_group::store::SHARED_GROUP_KEY.into(),
            json!({"handle":"bob","owner":false,"read_only":false,
                "people":[{"handle":"alice","name":"Alice","owner":true,"removed":false}]}),
        );
        assert_eq!(
            summary(&home, meta, &doc)["shared"],
            json!({"owner": false, "read_only": false, "owner_name": "Alice", "handle": "bob"})
        );
    }

    #[test]
    fn group_projection_omits_private_browser_targets() {
        let temporary = tempfile::tempdir().expect("isolated home");
        let home = cccc_core::HomeLayout::from_path(temporary.path()).expect("layout");
        let store = cccc_core::GroupStore::new(home.clone()).expect("store");
        let mut doc = store.create("group view", "").expect("group");
        let targets = json!({"actor":{"last_error":"private-diagnostic-marker"}});
        doc.extra.insert(
            actors::WEB_MODEL_BROWSER_TARGETS_KEY.into(),
            targets.clone(),
        );
        store.save(&doc).expect("save");
        let id = doc.group_id.clone();
        let projected = group(&home, doc);
        assert!(
            projected
                .get(actors::WEB_MODEL_BROWSER_TARGETS_KEY)
                .is_none()
        );
        assert_eq!(projected["title"], "group view");
        assert_eq!(
            store.load(&id).expect("load").extra[actors::WEB_MODEL_BROWSER_TARGETS_KEY],
            targets
        );
    }
}
