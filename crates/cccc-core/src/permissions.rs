use cccc_contracts::ActorRole;
use std::io;

use crate::GroupDoc;
use crate::actors::effective_role;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorAction {
    List,
    Add,
    Remove,
    Update,
    Start,
    Stop,
    Restart,
}

// #region actor_lifecycle_permission
pub fn require_actor(
    group: &GroupDoc,
    by: &str,
    action: ActorAction,
    target: &str,
) -> io::Result<()> {
    require_actor_in(group, None, by, action, target)
}

pub fn require_actor_in(
    group: &GroupDoc,
    caller_group: Option<&GroupDoc>,
    by: &str,
    action: ActorAction,
    target: &str,
) -> io::Result<()> {
    let who = by.trim();
    if who.is_empty() || who == "user" || who == "system" {
        return Ok(());
    }
    let cross_group = caller_group.is_some_and(|source| source.group_id != group.group_id);
    let role_group = if cross_group {
        caller_group.expect("checked above")
    } else {
        group
    };
    if cross_group {
        return match (effective_role(role_group, who), action) {
            (Some(_), ActorAction::List) => Ok(()),
            (
                Some(ActorRole::Foreman),
                ActorAction::Add | ActorAction::Start | ActorAction::Stop | ActorAction::Restart,
            ) => Ok(()),
            (Some(ActorRole::Foreman), ActorAction::Remove)
                if effective_role(group, target) == Some(ActorRole::Peer) =>
            {
                Ok(())
            }
            (Some(ActorRole::Foreman), ActorAction::Remove)
                if effective_role(group, target) == Some(ActorRole::Foreman) =>
            {
                Err(io::Error::other(format!(
                    "permission denied: {who} cannot remove another group's foreman ({target}); \
                     the user can remove it, which makes the next Actor the foreman"
                )))
            }
            (Some(_), ActorAction::Update) => Err(io::Error::other(
                "actor.update is restricted to user-facing ports",
            )),
            (Some(_), _) => Err(io::Error::other(format!("permission denied: {who}"))),
            (None, _) => Err(io::Error::other(format!("unknown actor: {who}"))),
        };
    }
    match (effective_role(group, who), action) {
        (Some(_), ActorAction::List) => Ok(()),
        (
            Some(ActorRole::Foreman),
            ActorAction::Add | ActorAction::Start | ActorAction::Stop | ActorAction::Restart,
        ) => Ok(()),
        (Some(ActorRole::Foreman), ActorAction::Remove)
            if effective_role(group, target) == Some(ActorRole::Peer) =>
        {
            Ok(())
        }
        // The Foreman is the first visible Actor, so removing it hands the role
        // to the next one. That succession is the user's decision.
        (Some(ActorRole::Foreman), ActorAction::Remove) if target == who => {
            Err(io::Error::other(format!(
                "permission denied: the foreman ({who}) cannot remove itself; \
                 the user can remove it, which makes the next Actor the foreman"
            )))
        }
        (Some(ActorRole::Peer), ActorAction::Restart) => Ok(()),
        (Some(ActorRole::Peer), ActorAction::Stop | ActorAction::Remove) if target == who => Ok(()),
        (Some(_), ActorAction::Update) => Err(io::Error::other(
            "actor.update is restricted to user-facing ports",
        )),
        (Some(_), _) => Err(io::Error::other(format!("permission denied: {who}"))),
        (None, _) => Err(io::Error::other(format!("unknown actor: {who}"))),
    }
}
// #endregion actor_lifecycle_permission

pub fn require_group(group: &GroupDoc, by: &str) -> io::Result<()> {
    require_group_in(group, None, by)
}

pub fn require_group_in(
    group: &GroupDoc,
    caller_group: Option<&GroupDoc>,
    by: &str,
) -> io::Result<()> {
    let who = by.trim();
    if who.is_empty() || who == "user" || who == "system" {
        return Ok(());
    }
    let role_group = caller_group
        .filter(|source| source.group_id != group.group_id)
        .unwrap_or(group);
    match effective_role(role_group, who) {
        Some(ActorRole::Foreman) => Ok(()),
        Some(ActorRole::Peer) => Err(io::Error::other(format!("permission denied: {who}"))),
        None => Err(io::Error::other(format!("unknown actor: {who}"))),
    }
}

pub fn require_group_member(group: &GroupDoc, by: &str) -> io::Result<()> {
    let who = by.trim();
    if who.is_empty() || who == "user" || who == "system" {
        return Ok(());
    }
    effective_role(group, who)
        .map(|_| ())
        .ok_or_else(|| io::Error::other(format!("unknown actor: {who}")))
}

/// History shows an agent its own traffic. No role reads another agent's, or the
/// Foreman could read what a member told only the user.
pub fn require_history(group: &GroupDoc, by: &str, target: &str) -> io::Result<()> {
    let who = by.trim();
    if who.is_empty() || who == "user" || who == "system" {
        return Ok(());
    }
    match effective_role(group, who) {
        Some(_) if who == target => Ok(()),
        Some(_) => Err(io::Error::other(format!("permission denied: {who}"))),
        None => Err(io::Error::other(format!("unknown actor: {who}"))),
    }
}

pub fn require_inbox(group: &GroupDoc, by: &str, target: &str) -> io::Result<()> {
    let who = by.trim();
    if who.is_empty() || who == "user" || who == "system" {
        return Ok(());
    }
    match effective_role(group, who) {
        Some(ActorRole::Foreman) => Ok(()),
        Some(ActorRole::Peer) if who == target => Ok(()),
        Some(ActorRole::Peer) => Err(io::Error::other(format!("permission denied: {who}"))),
        None => Err(io::Error::other(format!("unknown actor: {who}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{GroupDoc, GroupStore, HomeLayout};
    use cccc_contracts::Actor;

    fn fixture_group() -> GroupDoc {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
        let mut group = GroupStore::new(home)
            .expect("store")
            .create("perm", "")
            .expect("group");
        // 第一个可见 actor 为 foreman，第二个为 peer
        group.actors.push(Actor::new("lead"));
        group.actors.push(Actor::new("worker"));
        group
    }

    #[test]
    fn require_actor_enforces_user_foreman_and_peer_matrix() {
        let group = fixture_group();

        // user 对所有 actor 生命周期操作放行（含移除 foreman）
        for action in [
            ActorAction::List,
            ActorAction::Add,
            ActorAction::Start,
            ActorAction::Stop,
            ActorAction::Restart,
            ActorAction::Remove,
            ActorAction::Update,
        ] {
            assert!(require_actor(&group, "user", action, "lead").is_ok());
            assert!(require_actor(&group, "user", action, "worker").is_ok());
        }

        // foreman 可管理全部成员的启停与新增，仅可移除 peer，不可移除自身
        for action in [
            ActorAction::List,
            ActorAction::Add,
            ActorAction::Start,
            ActorAction::Stop,
            ActorAction::Restart,
        ] {
            assert!(require_actor(&group, "lead", action, "worker").is_ok());
            assert!(require_actor(&group, "lead", action, "lead").is_ok());
        }
        assert!(require_actor(&group, "lead", ActorAction::Remove, "worker").is_ok());
        let self_remove = require_actor(&group, "lead", ActorAction::Remove, "lead")
            .expect_err("foreman cannot remove itself");
        assert!(self_remove.to_string().contains("cannot remove itself"));
        assert!(require_actor(&group, "lead", ActorAction::Update, "worker").is_err());

        // peer 仅可重启任意成员、停止或移除自身；不可新增/启动或操作他人
        assert!(require_actor(&group, "worker", ActorAction::List, "").is_ok());
        assert!(require_actor(&group, "worker", ActorAction::Restart, "lead").is_ok());
        assert!(require_actor(&group, "worker", ActorAction::Stop, "worker").is_ok());
        assert!(require_actor(&group, "worker", ActorAction::Remove, "worker").is_ok());
        assert!(require_actor(&group, "worker", ActorAction::Add, "").is_err());
        assert!(require_actor(&group, "worker", ActorAction::Start, "worker").is_err());
        assert!(require_actor(&group, "worker", ActorAction::Stop, "lead").is_err());
        assert!(require_actor(&group, "worker", ActorAction::Remove, "lead").is_err());
        assert!(require_actor(&group, "worker", ActorAction::Update, "worker").is_err());

        // 未知 actor 拒绝
        assert!(require_actor(&group, "ghost", ActorAction::List, "").is_err());
    }

    #[test]
    fn require_actor_in_resolves_cross_group_caller_role() {
        let temp = tempfile::tempdir().expect("tempdir");
        let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
        let store = GroupStore::new(home).expect("store");
        let mut caller_group = store.create("caller", "").expect("caller group");
        caller_group.actors.push(Actor::new("lead-a"));
        // Intentionally collides with the target group's foreman ID.
        caller_group.actors.push(Actor::new("lead-b"));

        let mut target_group = store.create("target", "").expect("target group");
        target_group.actors.push(Actor::new("lead-b"));
        target_group.actors.push(Actor::new("worker-b"));

        // Foreman in caller_group may inspect and control lifecycle on target_group,
        // and remove target peers, but cannot remove target_group's foreman or run actor.update.
        for action in [
            ActorAction::List,
            ActorAction::Add,
            ActorAction::Start,
            ActorAction::Stop,
            ActorAction::Restart,
        ] {
            assert!(
                require_actor_in(
                    &target_group,
                    Some(&caller_group),
                    "lead-a",
                    action,
                    "lead-b"
                )
                .is_ok()
            );
            assert!(
                require_actor_in(
                    &target_group,
                    Some(&caller_group),
                    "lead-a",
                    action,
                    "worker-b"
                )
                .is_ok()
            );
        }
        assert!(
            require_actor_in(
                &target_group,
                Some(&caller_group),
                "lead-a",
                ActorAction::Remove,
                "worker-b"
            )
            .is_ok()
        );
        let remove_foreman = require_actor_in(
            &target_group,
            Some(&caller_group),
            "lead-a",
            ActorAction::Remove,
            "lead-b",
        )
        .expect_err("cannot remove another group's foreman");
        assert!(
            remove_foreman
                .to_string()
                .contains("another group's foreman")
        );
        assert!(
            require_actor_in(
                &target_group,
                Some(&caller_group),
                "lead-a",
                ActorAction::Update,
                "worker-b"
            )
            .is_err()
        );

        // Peer in caller_group may only list; even when its ID collides with target_group's
        // foreman, it must not inherit target_group's foreman permissions.
        assert!(
            require_actor_in(
                &target_group,
                Some(&caller_group),
                "lead-b",
                ActorAction::List,
                ""
            )
            .is_ok()
        );
        for action in [
            ActorAction::Add,
            ActorAction::Start,
            ActorAction::Stop,
            ActorAction::Restart,
            ActorAction::Remove,
            ActorAction::Update,
        ] {
            assert!(
                require_actor_in(
                    &target_group,
                    Some(&caller_group),
                    "lead-b",
                    action,
                    "worker-b"
                )
                .is_err()
            );
        }

        // Group lifecycle authorization follows the same cross-group role lookup.
        assert!(require_group_in(&target_group, Some(&caller_group), "lead-a").is_ok());
        assert!(require_group_in(&target_group, Some(&caller_group), "lead-b").is_err());
        assert!(require_group_in(&target_group, Some(&caller_group), "ghost").is_err());
    }
}
