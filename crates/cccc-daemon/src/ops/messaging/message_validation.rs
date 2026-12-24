use cccc_contracts::Event;
use cccc_core::{GroupDoc, HomeLayout, actors, ledger};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

use crate::dispatch::{OpError, store};

pub(super) fn normalize(
    home: &HomeLayout,
    group: &GroupDoc,
    local_caller: Option<&str>,
    data: &mut Map<String, Value>,
) -> Result<(), OpError> {
    // Captured port authority is checked before dispatch, never message content.
    data.remove("_cccc_web_binding");
    data.remove("_cccc_native_binding");
    normalize_destination(data)?;
    check_reply_participants(home, group, None, data)?;
    normalize_scoped_path(group, local_caller, data)?;
    normalize_attachments(home, group, local_caller, data)?;
    super::install_command::prepare(data);
    Ok(())
}

// Only an absent member ID could be reinterpreted as a title. The user,
// selectors and qualified identities have their own routing rules.
fn missing_ids<'a>(
    group: &'a GroupDoc,
    tokens: Option<&'a Value>,
) -> impl Iterator<Item = &'a str> {
    tokens
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|token| !token.eq_ignore_ascii_case("@chet"))
        .map(|token| token.trim_start_matches('@'))
        .filter(move |id| !actors::visible(group).any(|actor| actor.id == *id))
        .filter(|id| actors::validate_actor_id(id).is_ok())
}

fn missing_recipient(id: &str) -> OpError {
    OpError::new(
        "invalid_recipient",
        format!(
            "Recipient {id} is no longer a member of this Group. Choose a current member by ID or ask the user to relay the message."
        ),
    )
}

// A missing far-side record cannot prove the recipient's registration.
// Only an explicit local user addressing exactly the original local agents
// whose current registrations predate the source can continue this way.
pub(super) fn can_continue_local_record(
    request: &cccc_contracts::DaemonRequest,
    group: &GroupDoc,
    parent: &Event,
) -> bool {
    if !group
        .extra
        .contains_key(cccc_core::shared_group::store::SHARED_GROUP_KEY)
        || request.args.get("by").is_some_and(|by| by != "user")
        || parent.data.contains_key("sg")
        || parent.data.get("dst_to") != request.args.get("to")
    {
        return false;
    }
    same_local_recipients(group, parent)
}

fn same_local_recipients(group: &GroupDoc, parent: &Event) -> bool {
    let Some(to) = parent.data.get("dst_to").and_then(Value::as_array) else {
        return false;
    };
    let Ok(sent) = chrono::DateTime::parse_from_rfc3339(&parent.ts) else {
        return false;
    };
    !to.is_empty()
        && to.iter().all(|id| {
            actors::visible(group).any(|actor| {
                id == &actor.id
                    && chrono::DateTime::parse_from_rfc3339(&actor.created_at)
                        .is_ok_and(|joined| joined < sent)
            })
        })
}

// A qualified sender belongs to the other local Group. Its message never
// travels over the shared replica chain, so a remote card cannot receive it.
pub(super) fn check_local_destination(group: &GroupDoc, to: Option<&Value>) -> Result<(), OpError> {
    let Some(shared) = group
        .extra
        .get(cccc_core::shared_group::store::SHARED_GROUP_KEY)
    else {
        return Ok(());
    };
    if shared["read_only"] == true {
        return Err(OpError::new(
            "permission_denied",
            "this shared Group is read-only on this instance",
        ));
    }
    for id in to
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if id != "user" && !actors::visible(group).any(|actor| actor.id == id) {
            return Err(OpError::new(
                "invalid_recipient",
                "Choose a local member of the shared Group for cross-group delivery",
            ));
        }
    }
    Ok(())
}

// A stored destination audience has already been resolved. If delivery
// was interrupted, retry those IDs only, even for an unthreaded message.
/// Before completing the missing copy of an accepted local relay. The source
/// record decides the mode; a retry's own arguments do not.
pub(super) fn check_pending_relay(
    home: &HomeLayout,
    source_group_id: &str,
    group: &GroupDoc,
    source: &Event,
) -> Result<(), OpError> {
    // A deliberate null destination parent records a follow-up on a missing
    // delivery. It has no far-side generation to check on an interrupted retry.
    if source.data.get("dst_reply_to") == Some(&Value::Null)
        && !same_local_recipients(group, source)
    {
        return Err(OpError::new(
            "invalid_recipient",
            "The original local recipient is no longer available",
        ));
    }
    if let Some(id) = missing_ids(group, source.data.get("dst_to")).next() {
        return Err(missing_recipient(id));
    }
    let mode = source
        .data
        .get("dst_message_mode")
        .or_else(|| source.data.get("message_mode"))
        .and_then(Value::as_str);
    if mode == Some("request_reply") {
        // A request cancelled at its source is not revived as a pending copy.
        use crate::ops::message_idempotency::{
            cancellation_unconfirmed, find_cancellation_validated,
        };
        let path = cccc_core::GroupStore::new(home.clone())
            .and_then(|groups| groups.ledger_path(source_group_id))
            .map_err(cancellation_unconfirmed)?;
        if find_cancellation_validated(&path, &source.id)
            .map_err(cancellation_unconfirmed)?
            .is_some()
        {
            return Err(crate::ops::reply_requests::closed_error("cancelled"));
        }
    }
    Ok(())
}

// Across Groups, a recipient the parent named as its author or audience who
// was removed and added again since is another registration: the reply is not
// theirs. Checked on the final member IDs, after selectors, `@id` forms and
// titles are resolved; selectors and other chosen IDs keep their meaning.
pub(super) fn check_reply_registrations(
    home: &HomeLayout,
    group: &GroupDoc,
    reply_to: Option<&Value>,
    to: Option<&Value>,
) -> Result<(), OpError> {
    let Some(reply_to) = reply_to
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
    else {
        return Ok(());
    };
    let members = to
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|id| actors::visible(group).any(|actor| actor.id == *id))
        .collect::<Vec<_>>();
    if members.is_empty() {
        return Ok(());
    }
    let path = store(home)?
        .ledger_path(&group.group_id)
        .map_err(OpError::io)?;
    let replaced = ledger::inspect_status(&path, |events, positions, generations| {
        let parent = positions
            .get(reply_to)
            .and_then(|position| events.get(*position))?;
        let named = |id: &str| {
            parent.by == id
                || parent
                    .data
                    .get("to")
                    .and_then(Value::as_array)
                    .is_some_and(|audience| {
                        audience.iter().any(|member| member.as_str() == Some(id))
                    })
        };
        members
            .iter()
            .copied()
            .find(|id| {
                named(id)
                    && cccc_core::inbox::actor_generation_contains(
                        generations,
                        positions,
                        id,
                        parent,
                    ) == Some(false)
            })
            .map(str::to_owned)
    })
    .map_err(OpError::io)?;
    match replaced {
        Some(id) => Err(OpError::new(
            "invalid_recipient",
            format!(
                "The original message refers to an earlier registration of {id}. Verify the current recipient. To contact them, send a new message without reply_to."
            ),
        )),
        None => Ok(()),
    }
}

// A shared author belongs to the host in its signed event. An explicitly
// named recipient can belong to another host. Only a current, enabled card
// with that exact ID can establish either route; titles are never evidence.
fn shared_participant(group: &GroupDoc, parent: &Event, later: &[Event], id: &str) -> bool {
    use cccc_core::shared_group::store::{SHARED_GROUP_KEY, revoked_in};
    if !crate::ops::messaging_inbox::current_shared_chat(group, parent)
        || revoked_in(group, parent)
        || parent.data.contains_key("src_group_id")
        // A replacement can publish the same ID. Never deliver a reply
        // addressed to the registration whose card was withdrawn.
        || later.iter().any(|event| {
            event.kind == cccc_core::shared_group::append::AGENT_KIND
                && event.data.get("removed") == Some(&Value::Bool(true))
                && event.data.get("actor").is_some_and(|actor| actor["id"] == id)
                && event.data.get("sg").is_some_and(|sg| sg["wire_group"] == parent.data["sg"]["wire_group"])
        })
    {
        return false;
    }
    let shared = &group.extra[SHARED_GROUP_KEY];
    actors::shared_agents(group).any(|card| {
        card["id"] == id
            && card["enabled"] == true
            && (parent.by != id || card["handle"] == parent.data["sg"]["author"])
            && shared["people"].as_array().is_some_and(|members| {
                members
                    .iter()
                    .any(|m| m["handle"] == card["handle"] && m["removed"] == false)
            })
    })
}

// Apply the same rule to replies and sends with reply_to, before either
// upload or delivery. Ordinary sends and exact IDs need no parent lookup.
fn check_reply_participants(
    home: &HomeLayout,
    group: &GroupDoc,
    source_group_id: Option<&str>,
    data: &Map<String, Value>,
) -> Result<(), OpError> {
    let Some(reply_to) = data
        .get("reply_to")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
    else {
        return Ok(());
    };
    let mut missing = missing_ids(group, data.get("to")).peekable();
    if missing.peek().is_none() {
        return Ok(());
    }
    let groups = store(home)?;
    let path = groups.ledger_path(&group.group_id).map_err(OpError::io)?;
    let local = source_group_id.is_none()
        && !data.contains_key("src_group_id")
        && !data.contains_key("dst_group_id")
        && !data.contains_key("connect_message");
    let addressed = |targets: Option<&Value>, id: &str| {
        targets
            .and_then(Value::as_array)
            .is_some_and(|audience| audience.iter().any(|member| member.as_str() == Some(id)))
    };
    // A reply in this Group may name a remote member of the same share.
    if let Some(result) = ledger::inspect(&path, |events, positions| {
        let index = *positions.get(reply_to)?;
        let parent = events.get(index)?;
        let missing = missing.find(|id| {
            (parent.by == *id || addressed(parent.data.get("to"), id))
                && !(local && shared_participant(group, parent, &events[index + 1..], id))
        });
        Some(missing.map_or(Ok(()), |id| Err(missing_recipient(id))))
    })
    .map_err(OpError::io)?
    {
        return result;
    }
    // A cross-Group reply to our own outbound record repeats its saved dst_to.
    if let Some(source) = source_group_id {
        let path = groups.ledger_path(source).map_err(OpError::io)?;
        if let Some(parent) = ledger::find_event(&path, reply_to).map_err(OpError::io)?
            && parent.data.get("dst_group_id").and_then(Value::as_str)
                == Some(group.group_id.as_str())
            && let Some(id) = missing.find(|id| addressed(parent.data.get("dst_to"), id))
        {
            return Err(missing_recipient(id));
        }
    }
    Ok(())
}

pub(super) fn normalize_destination(data: &mut Map<String, Value>) -> Result<(), OpError> {
    match data.get("dst_group_id") {
        None => {}
        Some(Value::Null) => {
            // An omitted optional destination is a local message, including
            // when a caller supplies null or an empty string. Do not persist
            // a relay marker or suppress Chet's host-authored provenance.
            data.remove("dst_group_id");
        }
        Some(Value::String(value)) if value.trim().is_empty() => {
            data.remove("dst_group_id");
        }
        Some(Value::String(_)) => {}
        Some(_) => {
            return Err(OpError::new(
                "invalid_args",
                "dst_group_id must be a string",
            ));
        }
    }
    Ok(())
}

pub(super) fn normalize_cross_group(
    home: &HomeLayout,
    source_group_id: &str,
    group: &GroupDoc,
    data: &mut Map<String, Value>,
) -> Result<(), OpError> {
    check_reply_participants(home, group, Some(source_group_id), data)?;
    normalize_scoped_path(group, None, data)
}

fn normalize_scoped_path(
    group: &GroupDoc,
    by: Option<&str>,
    data: &mut Map<String, Value>,
) -> Result<(), OpError> {
    // A scope comes only from a path checked here, never from the caller.
    data.remove("scope_key");
    let Some(raw) = data
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok(());
    };
    let requested = absolute(Path::new(raw)).map_err(|_| {
        OpError::new(
            "scope_not_attached",
            "path does not belong to an attached group scope",
        )
    })?;
    // A live caller can still send from its own launch root after detach or an
    // explicit same-key rebind. Attribute that origin before consulting current
    // configuration. Destination-only validation has no caller and stays strict.
    if let Some(by) = by
        && let Some(scope) = crate::ops::actor_runtime::caller_scope(group, by)?
        && scope.source == "runtime_launch"
        && requested.starts_with(&scope.path)
    {
        data.insert("scope_key".into(), Value::String(scope.scope_key));
        return Ok(());
    }
    // A nested project owns its subtree even if its parent was attached first.
    let mut closest = None;
    let mut depth = 0;
    for scope in &group.scopes {
        let Ok(root) = absolute(Path::new(&scope.url)) else {
            continue;
        };
        if requested.starts_with(&root) {
            let components = root.components().count();
            if components > depth {
                closest = Some(scope);
                depth = components;
            }
            if root == requested {
                break;
            }
        }
    }
    let Some(scope) = closest else {
        return Err(OpError::new(
            "scope_not_attached",
            "path does not belong to an attached group scope",
        ));
    };
    data.insert("scope_key".into(), Value::String(scope.scope_key.clone()));
    Ok(())
}

/// 仅有效共享组的本组聊天消息按 §14 校验附件一致性与单件上限；
/// 普通组、旧私有组、只读共享组、本机跨组和 Connect 保持原有行为。
fn is_shared_local_message(group: &GroupDoc, by: &str, data: &Map<String, Value>) -> bool {
    group
        .extra
        .get(cccc_core::shared_group::store::SHARED_GROUP_KEY)
        .is_some_and(|shared| shared["read_only"] != true)
        && !by.contains("::")
        && !by.starts_with("connect:")
        && ![
            "src_group_id",
            "dst_group_id",
            "src_instance_id",
            "dst_instance_id",
            "connect_message",
            "connect_message_sha256",
            "sg",
        ]
        .iter()
        .any(|key| data.get(*key).is_some_and(|value| !value.is_null()))
}

fn shared_attachment_too_large() -> OpError {
    OpError::new(
        "shared_attachment_too_large",
        "shared group attachments must be 14 MiB or smaller each",
    )
}

fn normalize_attachments(
    home: &HomeLayout,
    group: &GroupDoc,
    local_caller: Option<&str>,
    data: &mut Map<String, Value>,
) -> Result<(), OpError> {
    let Some(raw) = data.get("attachments") else {
        return Ok(());
    };
    let items = raw
        .as_array()
        .ok_or_else(|| OpError::new("invalid_attachments", "attachments must be an array"))?;
    if items.is_empty() {
        return Ok(());
    }
    // Relayed files already passed admission in the source Group. Still verify
    // their local paths without treating the remote author as a local sender.
    if !local_caller.is_some_and(|by| is_shared_local_message(group, by, data)) {
        for item in items {
            let object = item.as_object().ok_or_else(|| {
                OpError::new("invalid_attachments", "each attachment must be an object")
            })?;
            let path = object
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    OpError::new("invalid_attachments", "attachment path is required")
                })?;
            cccc_core::blobs::resolve(home, &group.group_id, path)
                .map_err(|error| OpError::new("invalid_attachments", error.to_string()))?;
        }
        return Ok(());
    }

    let limit = crate::shared_group_net::MAX_ATTACHMENT_BYTES as u64;
    let mut records = Vec::with_capacity(items.len());
    for item in items {
        let object = item.as_object().ok_or_else(|| {
            OpError::new("invalid_attachments", "each attachment must be an object")
        })?;
        let inspected = super::cross_group_attachments::inspect_attachment(
            home,
            &group.group_id,
            object,
            limit,
            shared_attachment_too_large,
            true,
        )?;
        // 仅规范化跨端取件所需的 path / sha256 / bytes，不改写其他展示或扩展字段。
        let mut normalized = object.clone();
        normalized.insert(
            "path".into(),
            Value::String(format!("state/blobs/{}", inspected.sha256)),
        );
        normalized.insert("sha256".into(), Value::String(inspected.sha256));
        normalized.insert("bytes".into(), Value::from(inspected.bytes));
        records.push(Value::Object(normalized));
    }
    data.insert("attachments".into(), Value::Array(records));
    Ok(())
}

fn absolute(path: &Path) -> std::io::Result<PathBuf> {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    path.canonicalize()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cccc_core::shared_group::SharedGroupStore;
    use cccc_core::{GroupStore, blobs};
    use serde_json::json;

    #[test]
    fn shared_attachments_enforce_integrity_and_limit_without_affecting_other_paths() {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
        let groups = GroupStore::new(home.clone()).expect("store");
        let plain = groups.create("group", "").expect("group");
        let limit = crate::shared_group_net::MAX_ATTACHMENT_BYTES;

        let small = blobs::store(&home, &plain.group_id, b"hello").expect("small");
        let exact = blobs::store(&home, &plain.group_id, &vec![b'x'; limit]).expect("exact");
        let over = blobs::store(&home, &plain.group_id, &vec![b'y'; limit + 1]).expect("over");
        let blobs_dir = groups
            .state_dir(&plain.group_id)
            .expect("state dir")
            .join("blobs");
        let legacy_name = format!("{}_legacy.txt", small.sha256);
        std::fs::write(blobs_dir.join(&legacy_name), b"hello").expect("legacy");
        let corrupt_name = "a".repeat(64);
        std::fs::write(blobs_dir.join(&corrupt_name), b"wrong").expect("corrupt");

        // 普通组不受共享 14 MiB 限制。
        let mut plain_over = Map::from_iter([("attachments".into(), json!([{"path": over.path}]))]);
        normalize(&home, &plain, Some("user"), &mut plain_over)
            .expect("plain group allows >14 MiB");

        SharedGroupStore::share(&home, &plain.group_id, "owner").expect("share");
        let shared = groups.load(&plain.group_id).expect("reload");

        // 空附件列表跳过共享检查；缺字段补齐 path/sha256/bytes 且不插入或改写无关字段。
        let mut empty = Map::from_iter([("attachments".into(), json!([]))]);
        normalize(&home, &shared, Some("user"), &mut empty).expect("empty ok");

        let mut fill = Map::from_iter([(
            "attachments".into(),
            json!([{"path": small.sha256, "title": "Note.TXT", "custom": 1}]),
        )]);
        normalize(&home, &shared, Some("user"), &mut fill).expect("fill ok");
        assert_eq!(
            fill["attachments"][0],
            json!({
                "path": small.path,
                "sha256": small.sha256,
                "bytes": small.bytes,
                "title": "Note.TXT",
                "custom": 1
            })
        );

        // 参数化校验：合法边界、超限、伪造/损坏/legacy，以及跨组与 Connect 豁免。
        let cases: &[(&str, Value, Option<&str>)] = &[
            (
                "user",
                json!({"attachments": [{"path": exact.path, "sha256": exact.sha256.to_ascii_uppercase(), "bytes": exact.bytes}]}),
                None,
            ),
            (
                "user",
                json!({"attachments": [{"path": over.path, "sha256": over.sha256, "bytes": over.bytes}]}),
                Some("shared_attachment_too_large"),
            ),
            (
                "user",
                json!({"attachments": [{"path": small.path, "sha256": "0".repeat(64)}]}),
                Some("invalid_attachments"),
            ),
            (
                "user",
                json!({"attachments": [{"path": small.path, "bytes": 1}]}),
                Some("invalid_attachments"),
            ),
            (
                "user",
                json!({"attachments": [{"path": format!("state/blobs/{legacy_name}")}]}),
                Some("invalid_attachments"),
            ),
            (
                "user",
                json!({"attachments": [{"path": format!("state/blobs/{corrupt_name}")}]}),
                Some("invalid_attachments"),
            ),
            (
                "g_src::worker",
                json!({"src_group_id": "g_src", "attachments": [{"path": over.path}]}),
                None,
            ),
            (
                "connect:peer",
                json!({"connect_message": true, "attachments": [{"path": over.path}]}),
                None,
            ),
        ];
        for (by, payload, expected_err) in cases {
            let mut data = payload.as_object().expect("obj").clone();
            let actual = normalize(&home, &shared, Some(by), &mut data)
                .err()
                .map(|e| e.code);
            assert_eq!(
                actual.as_deref(),
                *expected_err,
                "by={by} payload={payload}"
            );
        }

        // The caller comes from the dispatch origin even if the relay has no source hint.
        let mut relay = Map::from_iter([("attachments".into(), json!([{"path":over.path}]))]);
        normalize(&home, &shared, None, &mut relay).expect("relay keeps its source limit");
        relay.insert("attachments".into(), json!([{"path":"missing"}]));
        assert_eq!(
            normalize(&home, &shared, None, &mut relay)
                .unwrap_err()
                .code,
            "invalid_attachments"
        );

        // 停止共享恢复旧私有组后，恢复原有规则。
        SharedGroupStore::stop_sharing(&home, &plain.group_id).expect("stop sharing");
        let restored = groups.load(&plain.group_id).expect("reload");
        let mut restored_over =
            Map::from_iter([("attachments".into(), json!([{"path": over.path}]))]);
        normalize(&home, &restored, Some("user"), &mut restored_over)
            .expect("restored private group allows >14 MiB");
    }
}
