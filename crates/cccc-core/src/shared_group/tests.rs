use super::chain::{ChainHead, EventChainError, seal_event, verify_event};
use super::join_key::{JoinKey, OwnerAddr};
use super::roster::{Roster, RosterError};
use super::store::{JoinRefusal, KeyRecord, SharedGroupStore};
use super::*;
use crate::HomeLayout;
use crate::instance_identity::InstanceIdentity;
use cccc_contracts::Event;
use serde_json::json;

struct Instance {
    _temp: tempfile::TempDir,
    home: HomeLayout,
    identity: InstanceIdentity,
}

fn instance() -> Instance {
    let temp = tempfile::tempdir().expect("temp");
    let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
    home.initialize().expect("home");
    let identity = InstanceIdentity::load_or_create(&home).expect("identity");
    Instance {
        _temp: temp,
        home,
        identity,
    }
}

fn shared(owner: &Instance, members: &[&Instance]) -> Roster {
    let mut roster = Roster::create("g_shared", &owner.identity.public_key_b64, "Alice", "d0");
    for (member, name) in members.iter().zip(["Bob", "Carol", "Dan"]) {
        roster
            .admit(&member.identity.public_key_b64, name)
            .expect("admit");
    }
    roster.sign(&owner.identity).expect("sign");
    roster
}

fn message(by: &str, text: &str) -> Event {
    let mut event = Event::new("chat.message", "g_shared");
    event.by = by.into();
    event.data.insert("text".into(), json!(text));
    event.data.insert("to".into(), json!(["@all"]));
    event
}

#[test]
fn a_signed_roster_verifies_and_rejects_tampering_and_admins() {
    let (alice, bob) = (instance(), instance());
    let roster = shared(&alice, &[&bob]);
    assert_eq!(roster.verify(), Ok(()));
    assert_eq!(roster.owner().handle, "alice");
    assert_eq!(roster.members[1].handle, "bob");

    let mut forged = roster.clone();
    forged.members[1].name = "Mallory".into();
    assert_eq!(forged.verify(), Err(RosterError::BadSignature));

    let mut by_member = roster.clone();
    assert!(by_member.sign(&bob.identity).is_err());

    let mut delegated = roster.clone();
    delegated.admins = Some(vec![bob.identity.public_key_b64.clone()]);
    delegated.sign(&alice.identity).expect("sign");
    assert_eq!(delegated.verify(), Err(RosterError::UpgradeRequired));
}

#[test]
fn successors_must_be_newer_and_keep_every_member() {
    let (alice, bob, carol) = (instance(), instance(), instance());
    let first = shared(&alice, &[&bob]);

    let mut next = first.clone();
    next.admit(&carol.identity.public_key_b64, "Carol")
        .expect("admit");
    next.sign(&alice.identity).expect("sign");
    assert_eq!(first.check_successor(&next), Ok(()));
    assert!(matches!(
        next.check_successor(&first),
        Err(RosterError::Stale { .. })
    ));

    let mut dropped = next.clone();
    dropped.members.retain(|member| member.handle != "bob");
    dropped.epoch += 1;
    dropped.sign(&alice.identity).expect("sign");
    assert_eq!(next.check_successor(&dropped), Err(RosterError::Rewritten));

    let mut removed = next.clone();
    removed.remove("bob", 7).expect("remove");
    removed.sign(&alice.identity).expect("sign");
    assert_eq!(next.check_successor(&removed), Ok(()));
    let mut restored = removed.clone();
    restored.members[1].removed = None;
    restored.epoch += 1;
    restored.sign(&alice.identity).expect("sign");
    assert_eq!(
        removed.check_successor(&restored),
        Err(RosterError::Rewritten)
    );
    assert_eq!(
        removed.clone().remove("alice", 0),
        Err(RosterError::OwnerRemoval)
    );
}

#[test]
fn admitting_is_idempotent_handles_are_never_reused_and_size_is_capped() {
    let alice = instance();
    let mut roster = Roster::create("g_shared", &alice.identity.public_key_b64, "Alice", "d0");
    let (handle, new) = roster.admit("k1", "Bob").expect("admit");
    assert_eq!((handle.as_str(), new), ("bob", true));
    let epoch = roster.epoch;
    assert_eq!(roster.admit("k1", "Bob again"), Ok(("bob".into(), false)));
    assert_eq!(roster.epoch, epoch);
    roster.remove("bob", 0).expect("remove");
    assert_eq!(roster.admit("k2", "Bob").expect("admit").0, "bob2");
    assert_eq!(roster.admit("k1", "Bob"), Err(RosterError::Rewritten));
    for index in 0..MAX_MEMBER_INSTANCES - 2 {
        roster.admit(&format!("x{index}"), "Peer").expect("admit");
    }
    assert_eq!(roster.active().count(), MAX_MEMBER_INSTANCES);
    assert_eq!(roster.admit("full", "Late"), Err(RosterError::Full));
}

#[test]
fn handles_and_agent_ownership() {
    assert!(validate_handle("bob2").is_ok());
    for bad in ["b", "Bob", "2bob", "bob-x", "abcdefghijklm"] {
        assert!(validate_handle(bad).is_err(), "{bad}");
    }
    assert_eq!(derive_handle("王 Wei 9", &[]), "wei9");
    assert_eq!(derive_handle("测试", &["member"]), "member2");

    let (alice, bob) = (instance(), instance());
    let roster = shared(&alice, &[&bob]);
    assert_eq!(agent_owner("bob-claude", &roster), "bob");
    assert_eq!(agent_owner("claude-1", &roster), "alice");
    assert_eq!(agent_owner("bobby", &roster), "alice");
}

#[test]
fn sealed_events_chain_and_verify_on_another_replica() {
    let (alice, bob) = (instance(), instance());
    let roster = shared(&alice, &[&bob]);
    let mut head = ChainHead::default();
    let mut events = Vec::new();
    let mut clock = Hlc::default();
    for (index, by) in ["user:bob", "bob-claude", "bob-dev"].iter().enumerate() {
        let mut event = message(by, &format!("hello {index}"));
        clock = clock.tick(1_000);
        head = seal_event(&bob.identity, &mut event, "bob", &head, clock).expect("seal");
        events.push(event);
    }

    let mut replica = ChainHead::default();
    for event in &events {
        let (meta, next) = verify_event(&roster, event, &replica).expect("verify");
        assert_eq!(meta.author, "bob");
        replica = next;
    }
    assert_eq!(replica, head);

    // Duplicates, gaps and reordering are all refused.
    assert!(matches!(
        verify_event(&roster, &events[0], &replica),
        Err(EventChainError::AlreadyHeld { seq: 1, .. })
    ));
    assert!(matches!(
        verify_event(&roster, &events[2], &ChainHead::default()),
        Err(EventChainError::Gap {
            seq: 3,
            expected: 1,
            ..
        })
    ));
}

#[test]
fn tampering_forgery_and_unauthorized_writes_are_rejected() {
    let (alice, bob, mallory) = (instance(), instance(), instance());
    let roster = shared(&alice, &[&bob]);
    let start = ChainHead::default();

    let mut event = message("user:bob", "pay 10");
    seal_event(
        &bob.identity,
        &mut event,
        "bob",
        &start,
        Hlc::default().tick(5),
    )
    .expect("seal");
    let mut altered = event.clone();
    altered.data.insert("text".into(), json!("pay 1000"));
    assert!(matches!(
        verify_event(&roster, &altered, &start),
        Err(EventChainError::BadSignature { .. })
    ));

    let mut forged = message("user:bob", "hi");
    seal_event(
        &mallory.identity,
        &mut forged,
        "bob",
        &start,
        Hlc::default(),
    )
    .expect("seal");
    assert!(matches!(
        verify_event(&roster, &forged, &start),
        Err(EventChainError::BadSignature { .. })
    ));

    let mut stranger = message("user:mallory", "hi");
    seal_event(
        &mallory.identity,
        &mut stranger,
        "mallory",
        &start,
        Hlc::default(),
    )
    .expect("seal");
    assert!(matches!(
        verify_event(&roster, &stranger, &start),
        Err(EventChainError::UnknownAuthor(_))
    ));

    for (kind, by, data) in [
        ("chat.message", "user:alice", json!({})),
        ("chat.message", "claude-1", json!({})),
        ("chat.message", "user", json!({})),
        ("group.update", "user:bob", json!({})),
        (
            "actor.add",
            "user:bob",
            json!({"actor": {"id": "claude-1"}}),
        ),
        (
            "runtime.delivery",
            "system",
            json!({"actor_id": "claude-1"}),
        ),
    ] {
        let mut event = Event::new(kind, "g_shared");
        event.by = by.into();
        event.data = data.as_object().cloned().unwrap_or_default();
        seal_event(&bob.identity, &mut event, "bob", &start, Hlc::default()).expect("seal");
        assert!(
            matches!(
                verify_event(&roster, &event, &start),
                Err(EventChainError::Unauthorized { .. })
            ),
            "{kind} by {by}"
        );
    }
    let mut own_agent = Event::new("actor.add", "g_shared");
    own_agent.by = "user:bob".into();
    own_agent
        .data
        .insert("actor".into(), json!({"id": "bob-claude"}));
    seal_event(&bob.identity, &mut own_agent, "bob", &start, Hlc::default()).expect("seal");
    assert!(verify_event(&roster, &own_agent, &start).is_ok());
}

#[test]
fn a_removed_member_is_cut_off_after_its_final_seq() {
    let (alice, bob) = (instance(), instance());
    let mut roster = shared(&alice, &[&bob]);
    let mut head = ChainHead::default();
    let mut events = Vec::new();
    for index in 0..3 {
        let mut event = message("user:bob", &index.to_string());
        head = seal_event(&bob.identity, &mut event, "bob", &head, Hlc::default()).expect("seal");
        events.push(event);
    }
    roster.remove("bob", 2).expect("remove");
    roster.sign(&alice.identity).expect("sign");
    let mut replica = ChainHead::default();
    for event in &events[..2] {
        replica = verify_event(&roster, event, &replica)
            .expect("before removal")
            .1;
    }
    assert!(matches!(
        verify_event(&roster, &events[2], &replica),
        Err(EventChainError::Removed { seq: 3, .. })
    ));
}

#[test]
fn clocks_and_version_vectors() {
    let clock = Hlc::default().tick(100);
    assert_eq!(clock.to_string(), "100-0");
    assert_eq!(clock.tick(50).to_string(), "100-1");
    assert_eq!(
        clock.tick(200),
        Hlc {
            ms: 200,
            counter: 0
        }
    );
    assert_eq!(Hlc::parse("100-1"), Some(clock.tick(50)));
    assert_eq!(Hlc::parse("x"), None);
    assert!(
        Hlc {
            ms: 400_001,
            counter: 0
        }
        .too_far_ahead(100_000)
    );
    assert!(
        !Hlc {
            ms: 400_000,
            counter: 0
        }
        .too_far_ahead(100_000)
    );

    let have = VersionVector::from([("alice".into(), 5), ("bob".into(), 2)]);
    let theirs = VersionVector::from([("alice".into(), 5), ("bob".into(), 4), ("carol".into(), 1)]);
    assert_eq!(
        missing(&have, &theirs),
        vec![("bob".into(), 3, 4), ("carol".into(), 1, 1)]
    );
}

#[test]
fn join_keys_round_trip_and_enforce_uses_expiry_and_revocation() {
    let now = chrono::Utc::now();
    let key = JoinKey::create(
        "g_shared",
        "owner",
        OwnerAddr {
            addresses: vec!["192.168.1.2:4433".into()],
            relays: vec![],
        },
        None,
        Some(1),
    );
    let text = key.encode();
    assert!(text.starts_with("cccc-group:"));
    assert_eq!(
        JoinKey::decode(&format!("  {text}\n")).expect("decode"),
        key
    );
    assert!(JoinKey::decode("cccc-direct:abc").is_err());
    assert!(!key.expired(now));

    let mut record = KeyRecord::of(&key);
    assert_eq!(
        record.admit("wrong", "k1", now),
        Err(JoinRefusal::UnknownKey)
    );
    assert_eq!(record.admit(&key.secret, "k1", now), Ok(()));
    assert_eq!(
        record.admit(&key.secret, "k1", now),
        Ok(()),
        "a retry consumes nothing"
    );
    assert_eq!(
        record.admit(&key.secret, "k2", now),
        Err(JoinRefusal::UsedUp)
    );
    record.revoked = true;
    assert_eq!(
        record.admit(&key.secret, "k1", now),
        Err(JoinRefusal::Revoked)
    );

    let expiring = JoinKey::create(
        "g_shared",
        "owner",
        OwnerAddr::default(),
        Some(now - chrono::Duration::seconds(1)),
        None,
    );
    assert!(expiring.expired(now));
    assert_eq!(
        KeyRecord::of(&expiring).admit(&expiring.secret, "k1", now),
        Err(JoinRefusal::Expired)
    );
}

#[test]
fn the_store_only_accepts_valid_successor_rosters() {
    let (alice, bob) = (instance(), instance());
    let store = SharedGroupStore::new(&alice.home, "g_shared").expect("store");
    assert!(!store.is_shared());
    assert!(SharedGroupStore::new(&alice.home, "../x").is_err());

    let first = shared(&alice, &[]);
    store.save_roster(&first).expect("first");
    assert!(store.is_shared());
    assert_eq!(
        SharedGroupStore::list(&alice.home).expect("list"),
        vec!["g_shared"]
    );
    assert!(store.save_roster(&first).is_err(), "same epoch");

    let mut next = first.clone();
    next.admit(&bob.identity.public_key_b64, "Bob")
        .expect("admit");
    next.sign(&alice.identity).expect("sign");
    store.save_roster(&next).expect("successor");
    assert_eq!(store.roster().expect("roster"), next);

    let mut state = store.state().expect("empty state");
    state.heads.insert(
        "bob".into(),
        ChainHead {
            seq: 3,
            hash: "h".into(),
        },
    );
    state.observe(Hlc { ms: 9, counter: 1 });
    state.observe(Hlc { ms: 2, counter: 0 });
    store.save_state(&state).expect("save");
    let state = store.state().expect("state");
    assert_eq!(
        state.version_vector(),
        VersionVector::from([("bob".into(), 3)])
    );
    assert_eq!(state.clock(), Hlc { ms: 9, counter: 1 });
}

mod replication {
    use super::*;
    use crate::shared_group::import::{ImportOutcome, export, import, version_vector};

    fn group_ledger(instance: &Instance) -> std::path::PathBuf {
        let dir = instance.home.groups_dir().join("g_shared");
        std::fs::create_dir_all(&dir).expect("group dir");
        dir.join("ledger.jsonl")
    }

    fn share(owner: &Instance, members: &[&Instance]) {
        let roster = shared(owner, members);
        for instance in std::iter::once(owner).chain(members.iter().copied()) {
            SharedGroupStore::new(&instance.home, "g_shared")
                .expect("store")
                .save_roster(&roster)
                .expect("roster");
            group_ledger(instance);
        }
    }

    fn send(instance: &Instance, by: &str, to: &[&str], text: &str) -> Event {
        let mut event = message(by, text);
        event.data.insert("to".into(), json!(to));
        crate::ledger::append(&group_ledger(instance), &event).expect("append");
        crate::ledger::read_all(&group_ledger(instance))
            .expect("read")
            .pop()
            .expect("appended")
    }

    #[test]
    fn legacy_external_chat_is_history_only_on_either_authors_chain() -> std::io::Result<()> {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        for (from, to, author) in [(&alice, &bob, "alice"), (&bob, &alice, "bob")] {
            let mut head = ChainHead::default();
            let ledger = group_ledger(from);
            let user = user_principal(author);
            for by in [
                user.as_str(),
                "connect:peer-1",
                "g_other::编程",
                "g_other::user",
                user.as_str(),
            ] {
                let mut event = message(by, "history");
                let clock = Hlc::default().tick(head.seq + 1);
                head = seal_event(&from.identity, &mut event, author, &head, clock)?;
                // Simulate an old writer, bypassing today's local permission check.
                super::super::append::to_local(&mut event, author);
                crate::ledger::append_imported(&ledger, &event)?;
            }
            let page = export(&from.home, "g_shared", author, 1, 512)?;
            assert_eq!(page.len(), 5);
            for (index, event) in page.iter().enumerate() {
                assert_eq!(
                    super::super::import::eligible_for_delivery(event, 0),
                    index == 0 || index == 4
                );
                assert!(matches!(
                    import(&to.home, "g_shared", event)?,
                    ImportOutcome::Appended { .. }
                ));
            }
            assert_eq!(
                SharedGroupStore::new(&to.home, "g_shared")?
                    .state()?
                    .head(author),
                head
            );
            assert_eq!(export(&to.home, "g_shared", author, 1, 512)?, page);
            let mut altered = page[1].clone();
            altered.data.insert("text".into(), json!("edited"));
            assert!(matches!(
                import(&to.home, "g_shared", &altered)?,
                ImportOutcome::Rejected(EventChainError::BadSignature { .. })
            ));
            for by in ["connect:peer-1", "g_other::编程"] {
                assert!(crate::ledger::append(&ledger, &message(by, "new")).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn legacy_relays_cannot_impersonate_members_or_bypass_recipient_checks() -> std::io::Result<()>
    {
        let (alice, bob) = (instance(), instance());
        let roster = shared(&alice, &[&bob]);
        for (by, kind, to) in [
            ("user:alice", "chat.message", "@all"),
            ("alice-dev", "chat.message", "@all"),
            ("connect:peer", "chat.message", "user:unknown"),
            ("g_other::agent", "chat.reaction", "@all"),
            ("g_other::", "chat.message", "@all"),
            ("connect:", "chat.message", "@all"),
        ] {
            let mut event = message(by, "invalid");
            event.kind = kind.into();
            event.data.insert("to".into(), json!([to]));
            let head = ChainHead::default();
            seal_event(
                &bob.identity,
                &mut event,
                "bob",
                &head,
                Hlc::default().tick(1),
            )?;
            assert!(matches!(
                verify_event(&roster, &event, &head),
                Err(EventChainError::Unauthorized { .. })
            ));
        }
        Ok(())
    }

    #[test]
    fn export_stops_before_invalid_records_instead_of_skipping_a_sequence() -> std::io::Result<()> {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        let mut head = ChainHead::default();
        for by in ["user:alice", "user:bob", "user:alice"] {
            let mut event = message(by, "history");
            let clock = Hlc::default().tick(head.seq + 1);
            head = seal_event(&alice.identity, &mut event, "alice", &head, clock)?;
            crate::ledger::append_imported(&group_ledger(&alice), &event)?;
        }
        assert_eq!(export(&alice.home, "g_shared", "alice", 1, 512)?.len(), 1);
        assert!(export(&alice.home, "g_shared", "alice", 2, 512)?.is_empty());
        Ok(())
    }

    #[test]
    fn local_appends_are_sealed_in_order_and_keep_the_local_user() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        let first = send(&alice, "user", &["@all"], "one");
        let second = send(&alice, "claude-1", &["user"], "two");
        assert_eq!(
            first.by, "user",
            "this instance's person stays user locally"
        );
        assert_eq!(second.data["to"], json!(["user"]));
        assert_eq!(SgMeta::of(&first).expect("sealed").seq, 1);
        assert_eq!(SgMeta::of(&second).expect("sealed").seq, 2);

        let mut local_only = Event::new("actor.activity", "g_shared");
        local_only.by = "system".into();
        crate::ledger::append(&group_ledger(&alice), &local_only).expect("append");
        let stored = crate::ledger::read_all(&group_ledger(&alice)).expect("read");
        assert!(
            !stored[2].data.contains_key("sg"),
            "local kinds are not replicated"
        );
        assert_eq!(
            version_vector(&alice.home, "g_shared").expect("vv"),
            VersionVector::from([("alice".into(), 2)])
        );
    }

    #[test]
    fn events_replicate_with_people_mapped_per_replica() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        send(&alice, "user", &["user:bob"], "hi bob");
        send(&alice, "claude-1", &["user"], "for alice");

        let wire = export(&alice.home, "g_shared", "alice", 1, 10).expect("export");
        assert_eq!(wire[0].by, "user:alice");
        assert_eq!(wire[1].data["to"], json!(["user:alice"]));
        for event in &wire {
            assert_eq!(
                import(&bob.home, "g_shared", event).expect("import"),
                ImportOutcome::Appended { released: 0 }
            );
        }
        assert_eq!(
            import(&bob.home, "g_shared", &wire[0]).expect("again"),
            ImportOutcome::AlreadyHeld
        );
        let at_bob = crate::ledger::read_all(&group_ledger(&bob)).expect("read");
        assert_eq!(at_bob[0].by, "user:alice");
        assert_eq!(
            at_bob[0].data["to"],
            json!(["user"]),
            "bob is user on his own replica"
        );
        assert_eq!(at_bob[1].data["to"], json!(["user:alice"]));

        // Bob's reply chains on his own author stream and travels back.
        send(&bob, "user", &["user:alice"], "hi alice");
        let back = export(&bob.home, "g_shared", "bob", 1, 10).expect("export");
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].by, "user:bob");
        assert!(matches!(
            import(&alice.home, "g_shared", &back[0]).expect("import"),
            ImportOutcome::Appended { .. }
        ));
        let at_alice = crate::ledger::read_all(&group_ledger(&alice)).expect("read");
        assert_eq!(at_alice[2].by, "user:bob");
        assert_eq!(at_alice[2].data["to"], json!(["user"]));
    }

    #[test]
    fn out_of_order_events_wait_and_are_released_in_order() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        for text in ["a", "b", "c"] {
            send(&alice, "user", &["@all"], text);
        }
        let wire = export(&alice.home, "g_shared", "alice", 1, 10).expect("export");
        assert_eq!(
            import(&bob.home, "g_shared", &wire[2]).expect("3"),
            ImportOutcome::Waiting
        );
        assert_eq!(
            import(&bob.home, "g_shared", &wire[1]).expect("2"),
            ImportOutcome::Waiting
        );
        assert_eq!(
            import(&bob.home, "g_shared", &wire[0]).expect("1"),
            ImportOutcome::Appended { released: 2 }
        );
        let texts: Vec<_> = crate::ledger::read_all(&group_ledger(&bob))
            .expect("read")
            .iter()
            .map(|event| event.data["text"].clone())
            .collect();
        assert_eq!(texts, vec![json!("a"), json!("b"), json!("c")]);
    }

    #[test]
    fn an_event_held_for_the_clock_frees_its_slot_once_imported() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        send(&alice, "user", &["@all"], "early");
        let wire = export(&alice.home, "g_shared", "alice", 1, 10).expect("export");
        // As held for the local clock by an earlier fetch (§10).
        let held = bob
            .home
            .root()
            .join("state/shared_groups/g_shared/pending")
            .join(format!("alice-{:020}.json", 1));
        std::fs::create_dir_all(held.parent().expect("dir")).expect("pending");
        std::fs::write(&held, serde_json::to_vec(&wire[0]).expect("json")).expect("hold");
        assert!(crate::shared_group::import::is_waiting(
            &bob.home, "g_shared", "alice", 1
        ));
        assert_eq!(
            import(&bob.home, "g_shared", &wire[0]).expect("import"),
            ImportOutcome::Appended { released: 0 }
        );
        assert!(
            !crate::shared_group::import::is_waiting(&bob.home, "g_shared", "alice", 1),
            "the held copy no longer takes a waiting slot"
        );
    }

    #[test]
    fn held_events_come_due_without_any_member_online() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        send(&alice, "user", &["@all"], "one");
        send(&alice, "user", &["@all"], "two");
        let wire = export(&alice.home, "g_shared", "alice", 1, 10).expect("export");
        let pending = bob.home.root().join("state/shared_groups/g_shared/pending");
        std::fs::create_dir_all(&pending).expect("pending");
        // Held earlier for the clock, which has since caught up; alice is gone.
        for (index, event) in wire.iter().enumerate() {
            std::fs::write(
                pending.join(format!("alice-{:020}.json", index + 1)),
                serde_json::to_vec(event).expect("json"),
            )
            .expect("hold");
        }
        let mut appended = Vec::new();
        let count = crate::shared_group::import::release_due(&bob.home, "g_shared", &mut |event| {
            appended.push(event.data["text"].clone());
        })
        .expect("release");
        assert_eq!(count, 2);
        assert_eq!(appended, vec![json!("one"), json!("two")]);
        assert_eq!(std::fs::read_dir(&pending).expect("dir").count(), 0);

        // A held copy of an event already in the ledger only frees its slot.
        std::fs::write(
            pending.join(format!("alice-{:020}.json", 3)),
            serde_json::to_vec(&wire[0]).expect("json"),
        )
        .expect("stale");
        let count = crate::shared_group::import::release_due(&bob.home, "g_shared", &mut |_| {})
            .expect("release");
        assert_eq!(count, 0);
        assert_eq!(std::fs::read_dir(&pending).expect("dir").count(), 0);
    }

    #[test]
    fn a_removed_or_dissolved_replica_cannot_write() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        let store = SharedGroupStore::new(&bob.home, "g_shared").expect("store");
        let mut roster = store.roster().expect("roster");
        roster.remove("bob", 0).expect("remove");
        roster.sign(&alice.identity).expect("sign");
        store.save_roster(&roster).expect("save");
        let error = crate::ledger::append(&group_ledger(&bob), &message("user", "late"))
            .expect_err("read-only");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn only_the_owner_speaks_as_the_system() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        let roster = SharedGroupStore::new(&bob.home, "g_shared")
            .expect("store")
            .roster()
            .expect("roster");
        let notice = message("system", "you were removed");
        assert!(chain::check_authority(&roster, &notice, "bob").is_err());
        assert!(chain::check_authority(&roster, &notice, "alice").is_ok());
        // A member's own system notice stays on its replica, unsealed.
        let mut local = notice.clone();
        local.data.insert("to".into(), json!(["user"]));
        crate::ledger::append(&group_ledger(&bob), &local).expect("append");
        let stored = crate::ledger::read_all(&group_ledger(&bob)).expect("read");
        assert!(SgMeta::of(stored.last().expect("stored")).is_none());
        assert!(
            export(&bob.home, "g_shared", "bob", 1, 10)
                .expect("export")
                .is_empty()
        );
    }

    #[test]
    fn an_event_other_replicas_would_reject_takes_no_seq() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        // An agent without Bob's handle prefix belongs to Alice on every replica.
        let error = crate::ledger::append(&group_ledger(&bob), &message("helper", "hi"))
            .expect_err("unauthorized");
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        let sent = send(&bob, "user", &["user:alice"], "still in step");
        assert_eq!(SgMeta::of(&sent).expect("sealed").seq, 1);
        let wire = export(&bob.home, "g_shared", "bob", 1, 10).expect("export");
        assert_eq!(
            import(&alice.home, "g_shared", &wire[0]).expect("import"),
            ImportOutcome::Appended { released: 0 }
        );
    }

    #[test]
    fn events_past_a_removed_authors_final_seq_are_revoked_everywhere() {
        let (alice, bob, carol) = (instance(), instance(), instance());
        share(&alice, &[&bob, &carol]);
        for text in ["one", "two", "three", "four"] {
            send(&bob, "user", &["@all"], text);
        }
        let wire = export(&bob.home, "g_shared", "bob", 1, 10).expect("export");
        // Carol holds bob's first two events; the fourth waits for the third.
        for event in &wire[..2] {
            import(&carol.home, "g_shared", event).expect("import");
        }
        assert_eq!(
            import(&carol.home, "g_shared", &wire[3]).expect("import"),
            ImportOutcome::Waiting
        );
        // The owner held only "one" when it removed bob.
        let store = SharedGroupStore::new(&carol.home, "g_shared").expect("store");
        let mut roster = store.roster().expect("roster");
        roster.remove("bob", 1).expect("remove");
        roster.sign(&alice.identity).expect("sign");
        store.save_roster(&roster).expect("save");

        assert!(super::super::store::revoked(&roster, "bob", 2));
        assert!(!super::super::store::revoked(&roster, "bob", 1));
        let served = export(&carol.home, "g_shared", "bob", 1, 10).expect("export");
        assert_eq!(
            served.len(),
            1,
            "carol no longer forwards the revoked event"
        );
        let waiting = std::fs::read_dir(
            carol
                .home
                .root()
                .join("state/shared_groups/g_shared/pending"),
        )
        .map_or(0, Iterator::count);
        assert_eq!(waiting, 0, "waiting revoked events are dropped");
        assert!(matches!(
            import(&carol.home, "g_shared", &wire[2]).expect("import"),
            ImportOutcome::Rejected(_)
        ));
    }

    #[test]
    fn local_metadata_is_reserved_and_read_only_cannot_be_bypassed() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        let path = group_ledger(&bob);
        let mut local = message("user", "local");
        local.data.insert("sg".into(), json!({}));
        for kind in ["chat.message", "system.notify"] {
            local.kind = kind.into();
            assert_eq!(
                crate::ledger::append(&path, &local).unwrap_err().kind(),
                std::io::ErrorKind::PermissionDenied
            );
        }
        assert!(version_vector(&bob.home, "g_shared").unwrap().is_empty());
        assert!(
            export(&bob.home, "g_shared", "bob", 1, 10)
                .unwrap()
                .is_empty()
        );
        let store = SharedGroupStore::new(&bob.home, "g_shared").unwrap();
        store.set_leaving().unwrap();
        local.kind = "chat.message".into();
        assert!(crate::ledger::append(&path, &local).is_err());
        local.data.insert("connect_message".into(), json!({}));
        local.data.insert("reply_to".into(), json!("original"));
        assert!(crate::ledger::append_connect_local(&path, &local).is_err());
        local.data.remove("sg");
        assert_eq!(
            crate::ledger::append_connect_local(&path, &local)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn gaps_are_verified_and_duplicate_evidence_only_pauses_its_author() {
        let (alice, bob, carol) = (instance(), instance(), instance());
        share(&alice, &[&bob, &carol]);
        for text in ["first", "next"] {
            send(&bob, "user", &["@all"], text);
        }
        let wire = export(&bob.home, "g_shared", "bob", 1, 10).unwrap();
        let receive = |event: &Event| import(&carol.home, "g_shared", event).unwrap();
        let mut altered = wire[1].clone();
        altered.data.insert("text".into(), json!("altered"));
        assert!(matches!(
            receive(&altered),
            ImportOutcome::Rejected(EventChainError::BadSignature { .. })
        ));
        assert!(!import::is_waiting(&carol.home, "g_shared", "bob", 2));
        assert_eq!(receive(&wire[1]), ImportOutcome::Waiting);
        assert_eq!(receive(&wire[0]), ImportOutcome::Appended { released: 1 });
        assert_eq!(receive(&wire[0]), ImportOutcome::AlreadyHeld);
        assert!(matches!(
            receive(&altered),
            ImportOutcome::Rejected(EventChainError::BadSignature { .. })
        ));
        let mut conflict = message("user:bob", "other");
        conflict.data.insert("to".into(), json!(["@all"]));
        seal_event(
            &bob.identity,
            &mut conflict,
            "bob",
            &ChainHead::default(),
            Hlc::default(),
        )
        .unwrap();
        assert!(matches!(
            receive(&conflict),
            ImportOutcome::Rejected(EventChainError::Conflict { seq: 1, .. })
        ));
        let store = SharedGroupStore::new(&carol.home, "g_shared").unwrap();
        let proof = import::conflict_proof(&store, "bob").unwrap();
        assert_eq!(store.state().unwrap().conflicts["bob"], 1);
        let owner = SharedGroupStore::new(&alice.home, "g_shared").unwrap();
        assert!(import::record_conflict(&owner, &proof).unwrap());
        assert_eq!(owner.state().unwrap().conflicts["bob"], 1);
        send(&alice, "user", &["@all"], "unaffected");
        let other = export(&alice.home, "g_shared", "alice", 1, 1).unwrap();
        assert!(matches!(receive(&other[0]), ImportOutcome::Appended { .. }));
        assert_eq!(
            export(&carol.home, "g_shared", "bob", 1, 1).unwrap()[0],
            wire[0]
        );
    }

    #[test]
    fn pending_capacity_is_local_to_the_author_and_missing_prefix_can_still_arrive() {
        let (alice, bob, carol) = (instance(), instance(), instance());
        share(&alice, &[&bob, &carol]);
        let dir = carol
            .home
            .root()
            .join("state/shared_groups/g_shared/pending");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::File::create(dir.join("bob-00000000000000000010.json"))
            .unwrap()
            .set_len(16 * 1024 * 1024)
            .unwrap();
        for sender in [&alice, &bob] {
            for text in ["one", "two"] {
                send(sender, "user", &["@all"], text);
            }
        }
        let wire = export(&bob.home, "g_shared", "bob", 1, 2).unwrap();
        assert_eq!(
            import(&carol.home, "g_shared", &wire[1])
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::WouldBlock
        );
        assert!(matches!(
            import(&carol.home, "g_shared", &wire[0]).unwrap(),
            ImportOutcome::Appended { .. }
        ));
        let other = export(&alice.home, "g_shared", "alice", 1, 2).unwrap();
        assert_eq!(
            import(&carol.home, "g_shared", &other[1]).unwrap(),
            ImportOutcome::Waiting
        );
    }

    #[test]
    fn reject_local_only_kinds_unknown_recipients_and_foreign_cancellations() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        let mut request = message("user", "question");
        request
            .data
            .insert("message_mode".into(), json!("request_reply"));
        request.data.insert("to".into(), json!(["user:bob"]));
        crate::ledger::append(&group_ledger(&alice), &request).unwrap();
        let source = export(&alice.home, "g_shared", "alice", 1, 1).unwrap();
        assert!(matches!(
            import(&bob.home, "g_shared", &source[0]).unwrap(),
            ImportOutcome::Appended { .. }
        ));
        for (kind, by, data) in [
            ("system.notify", "user:bob", json!({})),
            ("mail.read", "user:bob", json!({})),
            ("chat.message", "user:bob", json!({})),
            ("chat.message", "user:bob", json!({"to":[]})),
            ("chat.message", "user:bob", json!({"to":["user:absent"]})),
            (
                "chat.message",
                "user:bob",
                json!({"to":["user:alice","@all"]}),
            ),
            ("chat.message", "bob-unknown", json!({"to":["@all"]})),
            (
                "chat.reply_request.cancelled",
                "user:bob",
                json!({"source_event_id":request.id}),
            ),
        ] {
            let mut event = Event::new(kind, "g_shared");
            event.by = by.into();
            event.data = data.as_object().unwrap().clone();
            seal_event(
                &bob.identity,
                &mut event,
                "bob",
                &ChainHead::default(),
                Hlc::default(),
            )
            .unwrap();
            assert!(
                matches!(
                    import(&alice.home, "g_shared", &event).unwrap(),
                    ImportOutcome::Rejected(_)
                ),
                "{kind}"
            );
        }
        let mut cancel = Event::new("chat.reply_request.cancelled", "g_shared");
        cancel.by = "user".into();
        cancel
            .data
            .insert("source_event_id".into(), json!(request.id));
        assert!(crate::ledger::append(&group_ledger(&bob), &cancel).is_err());
        crate::ledger::append(&group_ledger(&alice), &cancel).unwrap();
        let cancellation = export(&alice.home, "g_shared", "alice", 2, 1).unwrap();
        assert!(matches!(
            import(&bob.home, "g_shared", &cancellation[0]).unwrap(),
            ImportOutcome::Appended { .. }
        ));
    }

    #[test]
    fn a_clock_regression_and_post_dissolution_import_do_not_advance_the_chain() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        let mut first = message("user:bob", "one");
        let mut second = message("user:bob", "two");
        let head = seal_event(
            &bob.identity,
            &mut first,
            "bob",
            &ChainHead::default(),
            Hlc::default().tick(10),
        )
        .unwrap();
        seal_event(
            &bob.identity,
            &mut second,
            "bob",
            &head,
            Hlc::default().tick(9),
        )
        .unwrap();
        let receive = |event: &Event| import(&alice.home, "g_shared", event).unwrap();
        assert!(matches!(receive(&first), ImportOutcome::Appended { .. }));
        assert_eq!(
            receive(&second),
            ImportOutcome::Rejected(EventChainError::BadClock)
        );
        let store = SharedGroupStore::new(&alice.home, "g_shared").unwrap();
        let mut roster = store.roster().unwrap();
        roster.dissolve();
        roster.sign(&alice.identity).unwrap();
        store.save_roster(&roster).unwrap();
        assert_eq!(
            receive(&second),
            ImportOutcome::Rejected(EventChainError::Dissolved)
        );
        assert_eq!(store.state().unwrap().head("bob").seq, 1);
    }

    #[test]
    fn a_seal_whose_ledger_write_landed_before_a_crash_is_recovered() {
        let (alice, bob) = (instance(), instance());
        share(&alice, &[&bob]);
        let first = send(&alice, "user", &["@all"], "one");
        // Simulate a stop between the ledger write and settling the seal.
        let store = SharedGroupStore::new(&alice.home, "g_shared").expect("store");
        let mut state = store.state().expect("state");
        let landed = state.heads.remove("alice").expect("head");
        state.pending = Some(crate::shared_group::append::PendingSeal {
            event_id: first.id.clone(),
            head: landed,
        });
        store.save_state(&state).expect("save");

        let second = send(&alice, "user", &["@all"], "two");
        assert_eq!(
            SgMeta::of(&second).expect("sealed").seq,
            2,
            "no seq is reused"
        );
        let wire = export(&alice.home, "g_shared", "alice", 1, 10).expect("export");
        for event in &wire {
            assert!(matches!(
                import(&bob.home, "g_shared", event).expect("import"),
                ImportOutcome::Appended { .. }
            ));
        }
    }
}

#[test]
fn people_in_a_shared_group_are_addressable_by_handle() {
    let (alice, bob) = (instance(), instance());
    let roster = shared(&alice, &[&bob]);
    let groups = crate::GroupStore::new(bob.home.clone()).expect("groups");
    let mut group = groups.create("Shared", "").expect("group");
    let mut replica = roster.clone();
    replica.group_id = group.group_id.clone();
    replica.sign(&alice.identity).expect("sign");
    SharedGroupStore::new(&bob.home, &group.group_id)
        .expect("store")
        .save_roster(&replica)
        .expect("save");
    group = groups.load(&group.group_id).expect("reload");
    let resolve = |tokens: &[&str]| {
        crate::actors::resolve_recipients(
            &group,
            &tokens
                .iter()
                .map(|token| (*token).to_owned())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(resolve(&["user:alice"]).expect("owner"), vec!["user:alice"]);
    assert_eq!(resolve(&["user:bob"]).expect("self"), vec!["user"]);
    assert!(resolve(&["user:mallory"]).is_err());
}

#[test]
fn ordinary_names_get_member_owned_ids_without_renaming_existing_ids() {
    let (alice, bob) = (instance(), instance());
    let roster = shared(&alice, &[&bob]);
    let add = |instance: &Instance, id: &str| {
        let groups = crate::GroupStore::new(instance.home.clone()).expect("groups");
        let group = groups
            .list()
            .expect("list")
            .into_iter()
            .next()
            .map(|meta| meta.group_id);
        let group_id = group.unwrap_or_else(|| {
            let group = groups.create("Shared", "").expect("group");
            let mut replica = roster.clone();
            replica.group_id = group.group_id.clone();
            replica.sign(&alice.identity).expect("sign");
            SharedGroupStore::new(&instance.home, &group.group_id)
                .expect("store")
                .save_roster(&replica)
                .expect("save");
            group.group_id
        });
        let actor = cccc_contracts::Actor::new(id);
        groups.mutate(&group_id, |doc| crate::actors::add(doc, actor))
    };
    let agent = add(&bob, "antigravity-1").expect("ordinary suggested name");
    assert_eq!(agent.id, "bob-antigravity-1");
    assert_eq!(agent.title, "antigravity-1");
    assert!(add(&bob, "bob-antigravity-1").is_err());
    assert_eq!(add(&bob, "bob-dev").expect("prefixed").id, "bob-dev");
    assert!(add(&bob, "user").is_err());
    let name = "x".repeat(32);
    let long = add(&bob, &name).expect("full-length name");
    assert_eq!(long.title, name);
    assert!(long.id.starts_with("bob-") && long.id.len() <= 32);
    assert!(add(&bob, &name).is_err());
    let chinese = add(&bob, "开发").expect("non-ASCII name");
    assert_eq!(chinese.title, "开发");
    assert!(chinese.id.starts_with("bob-") && chinese.id.is_ascii());
    assert!(add(&bob, "bob-开发").is_err());
    assert!(
        add(&alice, "bob-x").is_err(),
        "the owner cannot take Bob's prefix"
    );
    assert_eq!(add(&alice, "antigravity-1").unwrap().id, "antigravity-1");
}

#[test]
fn assigned_agent_ids_cannot_claim_the_voice_service() {
    let home = instance();
    let groups = crate::GroupStore::new(home.home.clone()).unwrap();
    let mut group = groups.create("Shared", "").unwrap();
    group.extra.insert(
        store::SHARED_GROUP_KEY.into(),
        json!({"handle":"voice", "owner":false}),
    );
    for id in ["secretary", "voice-secretary"] {
        assert!(crate::actors::add(&mut group, cccc_contracts::Actor::new(id)).is_err());
    }
    assert!(group.actors.is_empty());
}

#[test]
fn the_agent_limit_counts_the_first_cards_on_every_replica() {
    let alice = instance();
    let store = SharedGroupStore::new(&alice.home, "g_shared").expect("store");
    std::fs::create_dir_all(store.path("")).expect("dir");
    // 257 cards; two added concurrently at the same millisecond by different members.
    let mut order = std::collections::BTreeMap::new();
    for index in 0..255 {
        order.insert(
            format!("a{index}"),
            (format!("{}-0", 1000 + index), "alice".to_owned()),
        );
    }
    order.insert(
        "bob-late".to_owned(),
        ("5000-0".to_owned(), "bob".to_owned()),
    );
    order.insert(
        "a-late".to_owned(),
        ("5000-0".to_owned(), "alice".to_owned()),
    );
    crate::fs::write_secret_json(&store.path("agent_order.json"), &order).expect("order");
    let (counted, over) = store.agent_limit();
    assert_eq!(counted.len(), MAX_AGENTS);
    assert_eq!(over, vec!["bob-late".to_owned()], "ties break by author");
}

#[test]
fn a_members_agents_are_all_peers() {
    let groups = crate::GroupStore::new(instance().home.clone()).expect("groups");
    let group = groups.create("Shared", "").expect("group");
    let doc = groups
        .mutate(&group.group_id, |doc| {
            doc.extra.insert(
                store::SHARED_GROUP_KEY.into(),
                json!({"handle": "bob", "owner": false, "people": []}),
            );
            crate::actors::add(doc, cccc_contracts::Actor::new("bob-dev")).map(|_| ())
        })
        .and_then(|()| groups.load(&group.group_id))
        .expect("doc");
    assert_eq!(
        crate::actors::effective_role(&doc, "bob-dev"),
        Some(cccc_contracts::ActorRole::Peer),
        "@foreman names only the owner's foreman"
    );
}

#[test]
fn shared_broadcasts_skip_excess_cards_without_dropping_history() {
    let local = instance();
    let groups = crate::GroupStore::new(local.home).unwrap();
    let mut doc = groups.create("Shared", "").unwrap();
    doc.extra.insert(
        store::SHARED_GROUP_KEY.into(),
        json!({"over_limit": ["bob-extra"]}),
    );
    let mut event = message("user:alice", "broadcast");
    event.data.insert("sg".into(), json!({"author":"alice"}));
    assert!(crate::inbox::is_for_actor(&doc, &event, "bob-available"));
    assert!(!crate::inbox::is_for_actor(&doc, &event, "bob-extra"));
}

#[test]
fn revocation_is_read_from_the_group_document() {
    let groups = crate::GroupStore::new(instance().home.clone()).expect("groups");
    let mut doc = groups.create("Shared", "").expect("group");
    doc.extra.insert(
        store::SHARED_GROUP_KEY.into(),
        json!({"revoked": {"bob": 1}}),
    );
    let at = |author: &str, seq: u64| {
        let mut event = message("user:bob", "x");
        event.data.insert(
            "sg".into(),
            json!({"author": author, "seq": seq, "hlc": "1-0", "prev": "", "sig": ""}),
        );
        store::revoked_in(&doc, &event)
    };
    assert!(!at("bob", 1));
    assert!(at("bob", 2));
    assert!(!at("alice", 9));
    assert!(!store::revoked_in(&doc, &message("user", "unsealed")));
}

#[test]
fn a_removed_members_agents_free_their_places() {
    let (alice, bob) = (instance(), instance());
    let mut roster = shared(&alice, &[&bob]);
    let store = SharedGroupStore::new(&alice.home, "g_shared").expect("store");
    store.save_roster(&roster).expect("share");
    let mut order = std::collections::BTreeMap::new();
    order.insert("bob-x".to_owned(), ("1000-0".to_owned(), "bob".to_owned()));
    for index in 0..MAX_AGENTS {
        order.insert(
            format!("a{index}"),
            (format!("{}-0", 2000 + index), "alice".to_owned()),
        );
    }
    crate::fs::write_secret_json(&store.path("agent_order.json"), &order).expect("order");
    assert_eq!(store.agent_limit().1.len(), 1, "one past the limit");
    roster.remove("bob", 0).expect("remove");
    roster.sign(&alice.identity).expect("sign");
    store.save_roster(&roster).expect("save");
    let (counted, over) = store.agent_limit();
    assert!(over.is_empty(), "{over:?}");
    assert_eq!(counted.len(), MAX_AGENTS);
}

#[test]
fn handles_avoid_existing_agent_prefixes() {
    let ids = vec!["bob-dev".to_owned(), "bob2x-y".to_owned()];
    assert_eq!(derive_handle_avoiding("Bob", &[], &ids), "bob2");
    assert_eq!(derive_handle_avoiding("Bob", &["bob2"], &ids), "bob3");
    assert_eq!(derive_handle_avoiding("Carol", &[], &ids), "carol");
}

fn key_of(instance: &Instance) -> [u8; 32] {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .decode(&instance.identity.public_key_b64)
        .expect("key")
        .try_into()
        .expect("32 bytes")
}

#[test]
fn the_relay_admits_active_members_only() {
    let (alice, bob, stranger) = (instance(), instance(), instance());
    let mut roster = shared(&alice, &[&bob]);
    let store = SharedGroupStore::new(&alice.home, "g_shared").expect("store");
    store.save_roster(&roster).expect("share");
    let members = super::relay_members(&alice.home);
    assert!(members.contains(&key_of(&alice)) && members.contains(&key_of(&bob)));
    assert!(!members.contains(&key_of(&stranger)));

    roster.remove("bob", 0).expect("remove");
    roster.sign(&alice.identity).expect("sign");
    store.save_roster(&roster).expect("save");
    assert!(!super::relay_members(&alice.home).contains(&key_of(&bob)));

    roster.dissolve();
    roster.sign(&alice.identity).expect("sign");
    store.save_roster(&roster).expect("save");
    assert!(super::relay_members(&alice.home).is_empty());
}

#[test]
fn the_owners_relay_admits_a_joiner_by_a_valid_key_without_using_it() {
    let (alice, bob, carol) = (instance(), instance(), instance());
    let roster = shared(&alice, &[]);
    let store = SharedGroupStore::new(&alice.home, "g_shared").expect("store");
    store.save_roster(&roster).expect("share");
    let key = JoinKey::create(
        "g_shared",
        &alice.identity.public_key_b64,
        OwnerAddr::default(),
        None,
        Some(1),
    );
    store.save_keys(&[KeyRecord::of(&key)]).expect("keys");
    let token = super::relay_join_token("g_shared", &key.key_id, &key.secret);
    assert!(super::relay_join_admits(&alice.home, &token, &key_of(&bob)));
    // Checking does not use the key: another instance may still be admitted.
    assert!(super::relay_join_admits(
        &alice.home,
        &token,
        &key_of(&carol)
    ));
    let wrong = super::relay_join_token("g_shared", &key.key_id, "not-the-secret");
    assert!(!super::relay_join_admits(
        &alice.home,
        &wrong,
        &key_of(&bob)
    ));
    // Only the owner's relay honors a join key.
    let at_bob = SharedGroupStore::new(&bob.home, "g_shared").expect("store");
    at_bob.save_roster(&roster).expect("replica");
    at_bob.save_keys(&[KeyRecord::of(&key)]).expect("keys");
    assert!(!super::relay_join_admits(
        &bob.home,
        &token,
        &key_of(&carol)
    ));
}

#[test]
fn a_join_key_admits_to_the_relay_only_until_the_join_is_done() {
    let (alice, bob) = (instance(), instance());
    let owner_key = alice.identity.public_key_b64.clone();
    let invite = |group_id: &str| {
        let mut roster = Roster::create(group_id, &owner_key, "Alice", "");
        roster.sign(&alice.identity).expect("sign");
        let store = SharedGroupStore::new(&alice.home, group_id).expect("store");
        store.save_roster(&roster).expect("share");
        let key = JoinKey::create(group_id, &owner_key, OwnerAddr::default(), None, None);
        store.save_keys(&[KeyRecord::of(&key)]).expect("keys");
        (
            store,
            roster,
            super::relay_join_token(group_id, &key.key_id, &key.secret),
        )
    };
    // Bob was in g_one and left; a fresh invitation to g_two is unaffected.
    let (one, mut one_roster, _) = invite("g_one");
    one_roster
        .admit(&bob.identity.public_key_b64, "Bob")
        .expect("admit");
    one_roster.remove("bob", 0).expect("remove");
    one_roster.sign(&alice.identity).expect("sign");
    one.save_roster(&one_roster).expect("save");
    let (two, mut two_roster, token) = invite("g_two");
    assert!(super::relay_join_admits(&alice.home, &token, &key_of(&bob)));

    // Joined: membership decides from now on, not the key.
    two_roster
        .admit(&bob.identity.public_key_b64, "Bob")
        .expect("admit");
    two_roster.sign(&alice.identity).expect("sign");
    two.save_roster(&two_roster).expect("save");
    assert!(!super::relay_join_admits(
        &alice.home,
        &token,
        &key_of(&bob)
    ));
    // Joined and removed at once: still not a joiner, and not a member.
    two_roster.remove("bob", 0).expect("remove");
    two_roster.sign(&alice.identity).expect("sign");
    two.save_roster(&two_roster).expect("save");
    assert!(!super::relay_join_admits(
        &alice.home,
        &token,
        &key_of(&bob)
    ));
    assert!(!super::relay_members(&alice.home).contains(&key_of(&bob)));

    // A revoked key, or a dissolved Group, ends a pending join's grace.
    let (three, mut three_roster, token) = invite("g_three");
    assert!(super::relay_join_admits(&alice.home, &token, &key_of(&bob)));
    let mut keys = three.keys().expect("keys");
    keys[0].revoked = true;
    three.save_keys(&keys).expect("revoke");
    assert!(!super::relay_join_admits(
        &alice.home,
        &token,
        &key_of(&bob)
    ));
    keys[0].revoked = false;
    three.save_keys(&keys).expect("restore");
    three_roster.dissolve();
    three_roster.sign(&alice.identity).expect("sign");
    three.save_roster(&three_roster).expect("dissolve");
    assert!(!super::relay_join_admits(
        &alice.home,
        &token,
        &key_of(&bob)
    ));
}
