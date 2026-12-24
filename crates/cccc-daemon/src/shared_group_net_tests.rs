//! The join handshake and sync loop over an in-memory endpoint: isolated homes in one
//! process, addressed by loopback "addresses" that map to each home's inbound.
use super::*;
use std::sync::Mutex as StdMutex;

type Listener = (HomeLayout, [u8; 32], Arc<dyn SharedGroupInbound>);

pub(super) struct MemoryHost {
    inbound: StdMutex<BTreeMap<u16, Listener>>,
    fetches: StdMutex<BTreeMap<PathBuf, usize>>,
    offline: StdMutex<std::collections::BTreeSet<PathBuf>>,
}

impl SharedGroupHost for MemoryHost {
    fn start(
        &self,
        home: HomeLayout,
        seed: [u8; 32],
        _port: u16,
        inbound: Arc<dyn SharedGroupInbound>,
    ) -> BoxFuture<'static, anyhow::Result<u16>> {
        self.offline.lock().unwrap().remove(home.root());
        let mut all = self.inbound.lock().expect("hosts");
        let port = all
            .iter()
            .find(|(_, (existing, _, _))| existing.root() == home.root())
            .map(|(port, _)| *port)
            .unwrap_or(40_000 + all.len() as u16);
        let public = InstanceIdentity::load(&home)
            .expect("identity")
            .public_key_b64;
        let _ = seed;
        all.insert(port, (home, key_bytes(&public).expect("key"), inbound));
        Box::pin(async move { Ok(port) })
    }

    fn stop(&self, home: HomeLayout) -> BoxFuture<'static, ()> {
        self.offline.lock().unwrap().insert(home.root().to_owned());
        Box::pin(async {})
    }

    fn send(
        &self,
        home: HomeLayout,
        peer_key: [u8; 32],
        addresses: Vec<SocketAddr>,
        _relays: Vec<String>,
        request: Vec<u8>,
    ) -> BoxFuture<'static, Result<Vec<u8>, String>> {
        if matches!(
            serde_json::from_slice::<Request>(&request),
            Ok(Request::Fetch { .. })
        ) {
            *self
                .fetches
                .lock()
                .unwrap()
                .entry(home.root().to_owned())
                .or_default() += 1;
        }
        let all = self.inbound.lock().expect("hosts");
        let (caller, port) = all
            .iter()
            .find(|(_, (existing, _, _))| existing.root() == home.root())
            .map(|(port, (_, key, _))| (*key, *port))
            .expect("caller started");
        let target = addresses
            .iter()
            .find_map(|address| all.get(&address.port()))
            .filter(|(other, key, _)| {
                *key == peer_key && !self.offline.lock().unwrap().contains(other.root())
            })
            .map(|(_, _, inbound)| inbound.clone());
        drop(all);
        Box::pin(async move {
            let inbound = target.ok_or("unreachable")?;
            inbound
                .handle(caller, vec![format!("127.0.0.1:{port}")], request)
                .await
        })
    }
}

pub(super) fn memory_host() -> Arc<MemoryHost> {
    static HOST: OnceLock<Arc<MemoryHost>> = OnceLock::new();
    HOST.get_or_init(|| {
        let host = Arc::new(MemoryHost {
            inbound: StdMutex::new(BTreeMap::new()),
            fetches: StdMutex::default(),
            offline: StdMutex::default(),
        });
        register(host.clone());
        host
    })
    .clone()
}

pub(super) fn instance(temp: &tempfile::TempDir, name: &str) -> HomeLayout {
    let home = HomeLayout::from_path(temp.path().join(name)).expect("home");
    home.initialize().expect("initialize");
    InstanceIdentity::load_or_create(&home).expect("identity");
    home
}

pub(super) async fn started(home: &HomeLayout) {
    let host: Arc<dyn SharedGroupHost> = memory_host();
    assert!(start(&host, home).await);
}

fn send(home: &HomeLayout, group_id: &str, text: &str) {
    let mut event = cccc_contracts::Event::new("chat.message", group_id);
    event.by = "user".into();
    event.data.insert("text".into(), serde_json::json!(text));
    event.data.insert("to".into(), serde_json::json!(["@all"]));
    let ledger = GroupStore::new(home.clone())
        .expect("groups")
        .ledger_path(group_id)
        .expect("ledger");
    cccc_core::ledger::append(&ledger, &event).expect("append");
}

fn texts(home: &HomeLayout, group_id: &str) -> Vec<(String, String)> {
    let ledger = GroupStore::new(home.clone())
        .expect("groups")
        .ledger_path(group_id)
        .expect("ledger");
    cccc_core::ledger::read_all(&ledger)
        .expect("read")
        .into_iter()
        .filter(|event| event.kind == "chat.message")
        .map(|event| {
            (
                event.by,
                event.data["text"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_joins_with_a_key_and_both_replicas_converge() {
    let temp = tempfile::tempdir().expect("temp");
    let (alice, bob) = (instance(&temp, "alice"), instance(&temp, "bob"));
    started(&alice).await;
    started(&bob).await;

    let group = GroupStore::new(alice.clone())
        .expect("groups")
        .create("Launch", "")
        .expect("group");
    let identity = InstanceIdentity::load(&alice).expect("identity");
    let mut roster = Roster::create(&group.group_id, &identity.public_key_b64, "Alice", "");
    roster.sign(&identity).expect("sign");
    SharedGroupStore::new(&alice, &group.group_id)
        .expect("store")
        .save_roster(&roster)
        .expect("share");
    send(&alice, &group.group_id, "before bob");

    let key = create_key(&alice, &group.group_id, None, Some(1)).expect("key");
    let decoded = JoinKey::decode(&key.encode()).expect("decode");
    begin_join(&bob, decoded.clone(), "Bob", None).expect("join");
    round(&bob).await;

    assert!(joining(&bob).is_empty(), "{:?}", joining(&bob));
    let at_bob = GroupStore::new(bob.clone())
        .expect("groups")
        .load(&group.group_id)
        .expect("replica");
    assert_eq!(at_bob.title, "Launch");
    round(&bob).await;
    assert_eq!(
        texts(&bob, &group.group_id),
        vec![("user:alice".into(), "before bob".into())]
    );

    send(&bob, &group.group_id, "hi from bob");
    round(&alice).await;
    assert_eq!(
        texts(&alice, &group.group_id),
        vec![
            ("user".into(), "before bob".into()),
            ("user:bob".into(), "hi from bob".into()),
        ]
    );

    // The single-use key is spent; a retry from Bob's own instance is still fine.
    let carol = instance(&temp, "carol");
    started(&carol).await;
    begin_join(&carol, decoded, "Carol", None).expect("join");
    round(&carol).await;
    let refused = joining(&carol);
    assert_eq!(refused.len(), 1);
    assert!(refused[0].refused);
    assert!(
        refused[0].key.secret.is_empty(),
        "refused invitation was discarded"
    );
    assert!(
        GroupStore::new(carol.clone())
            .expect("groups")
            .load(&group.group_id)
            .is_err(),
        "a refused join creates no replica"
    );
}

fn post_attachment(home: &HomeLayout, id: &str, file: serde_json::Value) -> Event {
    let mut message = Event::new("chat.message", id);
    message.by = "user".into();
    message.data = serde_json::json!({"message_mode":"send","to":["@all"],"attachments":[file]})
        .as_object()
        .unwrap()
        .clone();
    let path = GroupStore::new(home.clone())
        .unwrap()
        .ledger_path(id)
        .unwrap();
    cccc_core::ledger::append_with_seal(&path, &message)
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn shared_attachments_are_readable_on_demand_including_empty_and_chunked_files() {
    use cccc_core::blobs;
    let tmp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&tmp, "files").await;
    let dir = GroupStore::new(bob.clone())
        .unwrap()
        .state_dir(&id)
        .unwrap()
        .join("blobs");
    if dir.exists() {
        std::fs::remove_dir(&dir).unwrap();
    }
    let mut files = Vec::new();
    for bytes in [
        vec![],
        vec![42; 44],
        vec![8; 79],
        vec![7; 4 * 1024 * 1024 + 3],
    ] {
        let file = blobs::store(&alice, &id, &bytes).unwrap();
        let mut descriptor = serde_json::to_value(&file).unwrap();
        descriptor["title"] = serde_json::json!("笔记.txt");
        post_attachment(&alice, &id, descriptor);
        files.push((file.sha256, bytes));
    }
    round(&bob).await;
    assert_eq!(chat_ids(&bob, &id).len(), files.len());
    assert!(blobs::resolve(&bob, &id, &files[1].0).is_err());
    shutdown(&alice).await;
    assert!(fetch_attachment(&bob, &id, &files[0].0).await.is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    started(&alice).await;
    // A valid first chunk followed by damaged bytes must not publish a
    // partial file. The real endpoint can retry the exact same attachment.
    struct DamagedTail(Arc<dyn SharedGroupInbound>);
    impl SharedGroupInbound for DamagedTail {
        fn handle(
            &self,
            key: [u8; 32],
            paths: Vec<String>,
            bytes: Vec<u8>,
        ) -> BoxFuture<'static, Result<Vec<u8>, String>> {
            if let Ok(Request::Attachment { offset, .. }) = serde_json::from_slice(&bytes)
                && offset > 0
            {
                return Box::pin(async move {
                    Ok(serde_json::to_vec(&Response::Attachment {
                        offset,
                        data: "AAAA".into(),
                    })
                    .unwrap())
                });
            }
            self.0.handle(key, paths, bytes)
        }
    }
    let host = memory_host();
    let replace = |replacement: Option<Arc<dyn SharedGroupInbound>>| {
        let mut all = host.inbound.lock().unwrap();
        let (_, _, inbound) = all
            .values_mut()
            .find(|(root, _, _)| root.root() == alice.root())
            .unwrap();
        let next = replacement.unwrap_or_else(|| Arc::new(DamagedTail(inbound.clone())));
        std::mem::replace(inbound, next)
    };
    let original = replace(None);
    assert!(fetch_attachment(&bob, &id, &files[3].0).await.is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    replace(Some(original));
    let requests = files
        .iter()
        .chain(files.iter().take(2))
        .map(|(hash, _)| fetch_attachment(&bob, &id, hash));
    for result in futures_util::future::join_all(requests).await {
        result.unwrap();
    }
    shutdown(&alice).await;
    for (hash, expected) in files {
        fetch_attachment(&bob, &id, &hash)
            .await
            .expect("verified local hit while offline");
        assert_eq!(
            std::fs::read(blobs::resolve(&bob, &id, &hash).unwrap()).unwrap(),
            expected
        );
    }
    shutdown(&bob).await;
}

#[tokio::test]
async fn shared_attachment_requests_require_the_original_author_and_current_membership() {
    use cccc_core::{blobs, shared_group::SgMeta};
    let tmp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&tmp, "file-auth").await;
    let peer = key_bytes(&InstanceIdentity::load(&bob).unwrap().public_key_b64).unwrap();
    let private = blobs::store(&alice, &id, b"private").unwrap();
    let public = blobs::store(&alice, &id, b"shared").unwrap();
    let sent = post_attachment(&alice, &id, serde_json::to_value(&public).unwrap());
    let ask = |event: &Event, hash: &str, offset: usize| Request::Attachment {
        group_id: id.clone(),
        event_id: event.id.clone(),
        seq: SgMeta::of(event).unwrap().seq,
        sha256: hash.to_owned(),
        offset,
    };
    let refused = |req| {
        assert!(matches!(
            answer(&alice, peer, req),
            Response::Refused { .. }
        ))
    };
    let request = || ask(&sent, &public.sha256, 0);
    assert!(matches!(
        answer(&alice, [9; 32], request()),
        Response::Refused { .. }
    ));
    assert!(matches!(
        answer(&alice, peer, request()),
        Response::Attachment { .. }
    ));
    refused(ask(&sent, &private.sha256, 0));
    refused(ask(&sent, &public.sha256.to_uppercase(), 0));
    refused(ask(&sent, &public.sha256, 1));
    // A different member can sign a reference to a private digest, never
    // permission for Alice to disclose the bytes in her local blob store.
    let forged = post_attachment(&bob, &id, serde_json::to_value(&private).unwrap());
    round(&alice).await;
    assert_eq!(chat_ids(&alice, &id).len(), 2);
    refused(ask(&forged, &private.sha256, 0));
    for (field, value) in [
        ("bytes", serde_json::json!(1)),
        ("bytes", serde_json::json!(MAX_ATTACHMENT_BYTES + 1)),
        ("path", serde_json::json!(public.sha256)),
    ] {
        let mut desc = serde_json::to_value(&public).unwrap();
        desc[field] = value;
        let bad = post_attachment(&alice, &id, desc);
        refused(ask(&bad, &public.sha256, 0));
    }
    let path = blobs::resolve(&alice, &id, &public.sha256).unwrap();
    std::fs::write(&path, b"broken").unwrap();
    refused(request());
    std::fs::write(&path, b"shared").unwrap();
    owner_change(&alice, &id, |r, _| r.remove("bob", 0)).unwrap();
    refused(request());
    SharedGroupStore::stop_sharing(&alice, &id).unwrap();
    SharedGroupStore::share(&alice, &id, "Alice").unwrap();
    refused(request());
    // Even with the same two devices, a new share may only serve its own
    // files; the owner still uses the old local Group directory.
    let wire = SharedGroupStore::for_local(&alice, &id)
        .unwrap()
        .unwrap()
        .wire_id()
        .to_owned();
    begin_join(
        &bob,
        create_key(&alice, &wire, None, None).unwrap(),
        "Bob",
        None,
    )
    .unwrap();
    round(&bob).await;
    let new = blobs::store(&alice, &id, b"new share").unwrap();
    post_attachment(&alice, &id, serde_json::to_value(&new).unwrap());
    round(&bob).await;
    let mut old = request();
    if let Request::Attachment { group_id, .. } = &mut old {
        group_id.clone_from(&wire);
    }
    refused(old);
    assert!(fetch_attachment(&bob, &wire, &public.sha256).await.is_err());
    fetch_attachment(&bob, &wire, &new.sha256).await.unwrap();
    assert_eq!(
        std::fs::read(blobs::resolve(&bob, &wire, &new.sha256).unwrap()).unwrap(),
        b"new share"
    );
    shutdown(&alice).await;
    shutdown(&bob).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_members_can_sync_or_fetch() {
    let temp = tempfile::tempdir().expect("temp");
    let alice = instance(&temp, "alice2");
    let group = GroupStore::new(alice.clone())
        .expect("groups")
        .create("Private", "")
        .expect("group");
    let identity = InstanceIdentity::load(&alice).expect("identity");
    let mut roster = Roster::create(&group.group_id, &identity.public_key_b64, "Alice", "");
    roster.sign(&identity).expect("sign");
    SharedGroupStore::new(&alice, &group.group_id)
        .expect("store")
        .save_roster(&roster)
        .expect("share");
    let stranger = [7_u8; 32];
    for request in [
        Request::Fetch {
            group_id: group.group_id.clone(),
            author: "alice".into(),
            from_seq: 1,
            limit: 10,
        },
        Request::Sync {
            group_id: group.group_id.clone(),
            roster: roster.clone(),
            vv: VersionVector::new(),
            addresses: vec![],
        },
        Request::Join {
            group_id: group.group_id.clone(),
            key_id: "sgk-unknown".into(),
            secret: "nope".into(),
            name: "Mallory".into(),
            addresses: vec![],
        },
    ] {
        assert!(matches!(
            answer(&alice, stranger, request),
            Response::Refused { .. }
        ));
    }
}

fn try_send(home: &HomeLayout, group_id: &str, text: &str) -> io::Result<()> {
    let mut event = cccc_contracts::Event::new("chat.message", group_id);
    event.by = "user".into();
    event.data.insert("text".into(), serde_json::json!(text));
    event.data.insert("to".into(), serde_json::json!(["@all"]));
    let ledger = GroupStore::new(home.clone())?.ledger_path(group_id)?;
    cccc_core::ledger::append(&ledger, &event).map(|_| ())
}

/// Alice owns a shared Group that Bob has joined; both replicas are in step.
/// The first home owns a new shared Group that the others join by name.
pub(super) async fn share_with(homes: &[HomeLayout]) -> String {
    let name = |home: &HomeLayout| {
        home.root()
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned()
    };
    let owner = &homes[0];
    let groups = GroupStore::new(owner.clone()).unwrap();
    let id = groups.create("Team", "").unwrap().group_id;
    let identity = InstanceIdentity::load(owner).unwrap();
    let mut roster = Roster::create(&id, &identity.public_key_b64, &name(owner), "");
    roster.sign(&identity).unwrap();
    store(owner, &id).save_roster(&roster).unwrap();
    for home in &homes[1..] {
        let key = create_key(owner, &id, None, None).unwrap();
        begin_join(home, key, &name(home), None).unwrap();
        round(home).await;
        assert!(joining(home).is_empty(), "{:?}", joining(home));
    }
    id
}

async fn alice_and_bob(temp: &tempfile::TempDir, tag: &str) -> (HomeLayout, HomeLayout, String) {
    let (alice, bob) = (
        instance(temp, &format!("alice-{tag}")),
        instance(temp, &format!("bob-{tag}")),
    );
    started(&alice).await;
    started(&bob).await;
    let group = GroupStore::new(alice.clone())
        .expect("groups")
        .create("Team", "")
        .expect("group");
    let identity = InstanceIdentity::load(&alice).expect("identity");
    let mut roster = Roster::create(&group.group_id, &identity.public_key_b64, "Alice", "");
    roster.sign(&identity).expect("sign");
    SharedGroupStore::new(&alice, &group.group_id)
        .expect("store")
        .save_roster(&roster)
        .expect("share");
    let key = create_key(&alice, &group.group_id, None, None).expect("key");
    let checkout = temp.path().join(format!("checkout-{tag}"));
    std::fs::create_dir_all(&checkout).expect("checkout");
    let checkout = checkout.canonicalize().expect("canonical");
    begin_join(&bob, key, "Bob", Some(checkout.display().to_string())).expect("join");
    round(&bob).await;
    assert!(joining(&bob).is_empty(), "{:?}", joining(&bob));
    let replica = GroupStore::new(bob.clone())
        .expect("groups")
        .load(&group.group_id)
        .expect("replica");
    assert!(
        !replica.active_scope_key.is_empty(),
        "the directory chosen at join is attached"
    );
    (alice, bob, group.group_id)
}

fn store(home: &HomeLayout, group_id: &str) -> SharedGroupStore {
    SharedGroupStore::new(home, group_id).expect("store")
}

fn bob_entry(home: &HomeLayout, group_id: &str) -> cccc_core::shared_group::RosterMember {
    store(home, group_id)
        .roster()
        .expect("roster")
        .member("bob")
        .cloned()
        .expect("bob is listed")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leaving_member_is_removed_only_after_the_owner_holds_its_last_event() {
    let temp = tempfile::tempdir().expect("temp");
    let (alice, bob, group_id) = alice_and_bob(&temp, "leave").await;
    send(&bob, &group_id, "last words");
    store(&bob, &group_id).set_leaving().expect("leave");
    assert!(
        try_send(&bob, &group_id, "too late").is_err(),
        "a leaving member stops writing at once"
    );

    // Alice has not pulled "last words" yet, so she defers the removal.
    round(&bob).await;
    assert!(bob_entry(&alice, &group_id).removed.is_none());

    round(&alice).await;
    round(&bob).await;
    let removed = bob_entry(&alice, &group_id).removed.expect("bob removed");
    assert_eq!(removed.final_seq, 1);
    assert!(
        bob_entry(&bob, &group_id).removed.is_some(),
        "bob learns it"
    );
    assert_eq!(
        texts(&alice, &group_id),
        vec![("user:bob".into(), "last words".into())]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_member_learns_it_on_its_next_sync_and_turns_read_only() {
    let temp = tempfile::tempdir().expect("temp");
    let (alice, bob, group_id) = alice_and_bob(&temp, "remove").await;
    owner_change(&alice, &group_id, |roster, state| {
        roster.remove("bob", state.head("bob").seq)
    })
    .expect("remove");
    assert!(
        owner_change(&bob, &group_id, |roster, _| {
            roster.dissolve();
            Ok(())
        })
        .is_err(),
        "only the owner changes the roster"
    );

    round(&bob).await;
    assert!(bob_entry(&bob, &group_id).removed.is_some());
    assert!(try_send(&bob, &group_id, "still here?").is_err());
    let doc = GroupStore::new(bob.clone())
        .expect("groups")
        .load(&group_id)
        .expect("replica stays");
    assert_eq!(doc.extra["shared_group"]["read_only"], true);
}

#[tokio::test(flavor = "multi_thread")]
async fn dissolving_turns_every_replica_read_only() {
    let temp = tempfile::tempdir().expect("temp");
    let (alice, bob, group_id) = alice_and_bob(&temp, "dissolve").await;
    owner_change(&alice, &group_id, |roster, _| {
        roster.dissolve();
        Ok(())
    })
    .expect("dissolve");
    assert!(try_send(&alice, &group_id, "anyone?").is_err());

    round(&bob).await;
    assert!(store(&bob, &group_id).roster().expect("roster").dissolved);
    assert!(try_send(&bob, &group_id, "hello?").is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_members_agents_are_addressable_from_the_other_replicas() {
    let temp = tempfile::tempdir().expect("temp");
    let (alice, bob, group_id) = alice_and_bob(&temp, "agents").await;
    let add = |home: &HomeLayout, id: &str| {
        GroupStore::new(home.clone())
            .expect("groups")
            .mutate(&group_id, |doc| {
                cccc_core::actors::add(doc, cccc_contracts::Actor::new(id)).map(|_| ())
            })
    };
    add(&alice, "dev").expect("owner's agent");
    add(&bob, "dev").expect("member's agent with the same display name");

    round(&bob).await; // publishes bob-dev's card
    round(&alice).await; // pulls it
    let at_alice = GroupStore::new(alice.clone())
        .expect("groups")
        .load(&group_id)
        .expect("group");
    let agents: Vec<_> = cccc_core::actors::shared_agents(&at_alice)
        .cloned()
        .collect();
    assert_eq!(agents.len(), 1, "{agents:?}");
    assert_eq!(agents[0]["id"], "bob-dev");
    assert_eq!(agents[0]["title"], "dev");
    assert_eq!(agents[0]["handle"], "bob");
    assert_eq!(
        cccc_core::actors::resolve_recipients(&at_alice, &["bob-dev".into()]).expect("resolves"),
        vec!["bob-dev".to_owned()]
    );
    assert!(
        add(&alice, "bob-x").is_err(),
        "alice cannot take bob's prefix"
    );

    let mut event = cccc_contracts::Event::new("chat.message", &group_id);
    event.by = "user".into();
    event.data.insert("text".into(), serde_json::json!("ping"));
    event
        .data
        .insert("to".into(), serde_json::json!(["bob-dev"]));
    let ledger = GroupStore::new(alice.clone())
        .expect("groups")
        .ledger_path(&group_id)
        .expect("ledger");
    cccc_core::ledger::append(&ledger, &event).expect("append");
    round(&bob).await;
    let at_bob = cccc_core::ledger::read_all(
        &GroupStore::new(bob.clone())
            .expect("groups")
            .ledger_path(&group_id)
            .expect("ledger"),
    )
    .expect("read");
    let ping = at_bob
        .iter()
        .find(|event| event.data.get("text") == Some(&serde_json::json!("ping")))
        .expect("ping replicated");
    assert_eq!(ping.data["to"], serde_json::json!(["bob-dev"]));

    // Removing the agent withdraws its card everywhere.
    GroupStore::new(bob.clone())
        .expect("groups")
        .mutate(&group_id, |doc| {
            cccc_core::actors::remove(doc, "bob-dev").map(|_| ())
        })
        .expect("remove");
    round(&bob).await;
    round(&alice).await;
    let at_alice = GroupStore::new(alice.clone())
        .expect("groups")
        .load(&group_id)
        .expect("group");
    assert_eq!(cccc_core::actors::shared_agents(&at_alice).count(), 0);
}

#[tokio::test]
async fn shared_new_user_sends_target_only_the_first_local_agent() {
    use cccc_contracts::{Actor, ActorRuntime, DaemonRequest};
    use cccc_core::{actors, blobs};
    use serde_json::{Value, json};

    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "local-default").await;
    for (home, first, role) in [(&alice, "lead", "foreman"), (&bob, "bob-lead", "peer")] {
        crate::session_owner::initialize(home).unwrap();
        let store = GroupStore::new(home.clone()).unwrap();
        let call = |op: &str, mut args: Value| {
            args["group_id"] = json!(id);
            let response = crate::handle_request(
                home,
                &DaemonRequest {
                    v: 1,
                    op: op.into(),
                    args: args.as_object().unwrap().clone(),
                },
            );
            assert!(response.ok, "{op}: {:?}", response.error);
            response.result
        };
        let show = || call("group_show", json!({}))["group"].clone();
        let send = |mut args: Value| {
            args["by"] = json!("user");
            args["message_mode"] = json!("send");
            call("send", args)["event"].clone()
        };
        assert_eq!(
            show()["shared_group"].get("local_foreman_id"),
            Some(&Value::Null)
        );
        assert_eq!(send(json!({"text":"quiet"}))["data"]["group_chat"], true);
        store
            .mutate(&id, |doc| {
                for name in ["lead", "second"] {
                    let mut actor = Actor::new(name);
                    actor.runtime = ActorRuntime::Custom;
                    actor.command = vec!["fixture-only".into()];
                    actors::add(doc, actor)?;
                }
                Ok(())
            })
            .unwrap();
        if home.root() == alice.root() {
            // The invited replica needs the owner's active card to resolve @foreman.
            round(&alice).await;
            round(&bob).await;
        }
        let view = show();
        assert_eq!(view["shared_group"]["local_foreman_id"], first);
        assert_eq!(view["actors"][0]["role"], role);
        assert!(
            store.load(&id).unwrap().extra["shared_group"]
                .get("local_foreman_id")
                .is_none()
        );
        let parent = send(json!({"text":"hello"}));
        assert_eq!(parent["data"]["to"], json!([first]));
        assert!(parent["data"].get("group_chat").is_none());
        let preflight = call(
            "message_upload_preflight",
            json!({
                "operation":"send", "by":"user", "message_mode":"send", "to":[], "has_attachments":true
            }),
        );
        assert_eq!(preflight["ready"], true);
        let file = blobs::store(home, &id, b"notes").unwrap();
        assert_eq!(
            send(json!({"attachments":[file],"to":[]}))["data"]["to"],
            json!([first])
        );
        let quoted = send(json!({"reply_to":parent["id"], "to":[], "text":"quiet reply"}));
        assert_eq!(quoted["data"]["group_chat"], true);
        let from_agent = call(
            "send",
            json!({"by":first,"message_mode":"send","text":"report","to":[]}),
        );
        assert_eq!(from_agent["event"]["data"]["group_chat"], true);
        assert_eq!(
            send(json!({"text":"explicit", "to":["@foreman"]}))["data"]["to"],
            json!(["@foreman"])
        );
        store
            .mutate(&id, |doc| {
                doc.actors[0].enabled = false;
                Ok(())
            })
            .unwrap();
        assert_eq!(show()["shared_group"]["local_foreman_id"], Value::Null);
        assert_eq!(
            send(json!({"text":"still quiet","to":[]}))["data"]["group_chat"],
            true
        );
        assert!(!store.load(&id).unwrap().actors[0].enabled);
    }
    shutdown(&alice).await;
    shutdown(&bob).await;
}

#[tokio::test]
async fn replies_use_the_remote_card_for_a_shared_parent_but_not_a_replacement() {
    use cccc_contracts::{Actor, DaemonRequest, GroupState};
    use cccc_core::{actors, ledger};
    use serde_json::json;
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "shared-replies").await;
    let add = |home: &HomeLayout, name: &str| {
        GroupStore::new(home.clone())
            .unwrap()
            .mutate(&id, |doc| {
                doc.state = GroupState::Paused;
                let mut actor = Actor::new(name);
                actor.runtime = cccc_contracts::ActorRuntime::Custom;
                actor.command = vec!["fixture-only".into()];
                if name == "check" {
                    actor.title = "reviewer".into();
                }
                actors::add(doc, actor)
            })
            .unwrap()
    };
    add(&alice, "reviewer");
    assert_eq!(add(&bob, "check").id, "bob-check");
    round(&alice).await;
    round(&bob).await;
    round(&alice).await;
    let post = |home: &HomeLayout, by: &str, to: &str| {
        let path = GroupStore::new(home.clone())
            .unwrap()
            .ledger_path(&id)
            .unwrap();
        let mut event = Event::new("chat.message", &id);
        event.by = by.into();
        event.data = json!({"to":[to],"message_mode":"send","text":"test"})
            .as_object()
            .unwrap()
            .clone();
        ledger::append(&path, &event).unwrap();
        event.id
    };
    let question = post(&alice, "reviewer", "user:bob");
    let answer = post(&bob, "bob-check", "user:alice");
    round(&bob).await;
    round(&alice).await;
    let check = |home: &HomeLayout, parent: &str, target: &str, valid: bool| {
        for op in ["reply", "send"] {
            for upload in [true, false] {
                let mut args = json!({"group_id":id,"by":"user","to":[target],"text":"follow up","reply_to":parent,"message_mode":"send"});
                let method = if upload {
                    args["operation"] = json!(op);
                    args["has_attachments"] = json!(true);
                    "message_upload_preflight"
                } else {
                    op
                };
                let response = crate::handle_request(
                    home,
                    &DaemonRequest {
                        v: 1,
                        op: method.into(),
                        args: args.as_object().unwrap().clone(),
                    },
                );
                assert_eq!(
                    response.ok, valid,
                    "{op}, upload={upload}, target={target}: {:?}",
                    response.error
                );
                if !valid {
                    assert_eq!(response.error.unwrap().code, "invalid_recipient");
                } else if !upload {
                    assert_eq!(response.result["event"]["data"]["to"], json!([target]));
                }
            }
        }
    };
    check(&bob, &question, "reviewer", true);
    check(&alice, &answer, "bob-check", true);
    let addressed = post(&bob, "user", "reviewer");
    check(&bob, &addressed, "reviewer", true);
    let groups = GroupStore::new(alice.clone()).unwrap();
    groups
        .mutate(&id, |doc| {
            doc.actors[0].enabled = false;
            Ok(())
        })
        .unwrap();
    round(&alice).await;
    round(&bob).await;
    check(&bob, &question, "reviewer", false);
    groups
        .mutate(&id, |doc| actors::remove(doc, "reviewer").map(|_| ()))
        .unwrap();
    round(&alice).await;
    round(&bob).await;
    check(&bob, &question, "reviewer", false);
    add(&alice, "reviewer");
    round(&alice).await;
    round(&bob).await;
    check(&bob, &question, "reviewer", false);
    check(&bob, &addressed, "reviewer", false);
    shutdown(&alice).await;
    shutdown(&bob).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sync_from_a_member_ends_its_retry_wait() {
    let temp = tempfile::tempdir().expect("temp");
    let (alice, bob, group_id) = alice_and_bob(&temp, "cooldown").await;
    let alice_key = key_bytes(
        &InstanceIdentity::load(&alice)
            .expect("identity")
            .public_key_b64,
    )
    .expect("key");
    note_reach(&bob, alice_key, false);
    assert!(!due(&bob, alice_key), "alice was unreachable, so bob waits");
    let roster = store(&alice, &group_id).roster().expect("roster");
    let synced = answer(
        &bob,
        alice_key,
        Request::Sync {
            group_id: group_id.clone(),
            roster,
            vv: VersionVector::new(),
            addresses: vec![],
        },
    );
    assert!(matches!(synced, Response::Synced { .. }));
    assert!(due(&bob, alice_key), "alice is back, so bob pulls at once");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_idle_sync_does_not_wake_the_receiver() {
    let temp = tempfile::tempdir().expect("temp");
    let (alice, bob, group_id) = alice_and_bob(&temp, "idle").await;
    round(&bob).await;
    round(&alice).await;
    let alice_key = key_bytes(
        &InstanceIdentity::load(&alice)
            .expect("identity")
            .public_key_b64,
    )
    .expect("key");
    let sync = |vv: VersionVector| Request::Sync {
        group_id: group_id.clone(),
        roster: store(&alice, &group_id).roster().expect("roster"),
        vv,
        addresses: vec![],
    };
    // Drain any wake left over from the setup.
    let _ = tokio::time::timeout(Duration::from_millis(20), waker(&bob).notified()).await;
    let same = store(&alice, &group_id)
        .state()
        .expect("state")
        .version_vector();
    let _ = answer(&bob, alice_key, sync(same.clone()));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), waker(&bob).notified())
            .await
            .is_err(),
        "nothing to pull, so no wake: two idle members must not wake each other"
    );
    let mut ahead = same;
    let next = {
        let seq = ahead.entry("alice".into()).or_default();
        *seq += 1;
        *seq
    };
    // Bob already holds alice's next event, waiting for his clock (§10): only
    // time releases it, so the sync is no reason to wake.
    let held = bob
        .root()
        .join("state/shared_groups")
        .join(&group_id)
        .join("pending")
        .join(format!("alice-{next:020}.json"));
    std::fs::create_dir_all(held.parent().expect("dir")).expect("pending");
    std::fs::write(&held, b"{}").expect("hold");
    let _ = answer(&bob, alice_key, sync(ahead.clone()));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), waker(&bob).notified())
            .await
            .is_err(),
        "an event held for the clock is not news"
    );
    std::fs::remove_file(&held).expect("release");
    let _ = answer(&bob, alice_key, sync(ahead));
    assert!(
        tokio::time::timeout(Duration::from_millis(50), waker(&bob).notified())
            .await
            .is_ok(),
        "alice holds something bob lacks, so bob pulls now"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_member_never_takes_an_existing_agents_prefix() {
    let temp = tempfile::tempdir().expect("temp");
    let alice = instance(&temp, "alice-prefix");
    let bob = instance(&temp, "bob-prefix");
    started(&alice).await;
    started(&bob).await;
    let group = GroupStore::new(alice.clone())
        .expect("groups")
        .create("Team", "")
        .expect("group");
    GroupStore::new(alice.clone())
        .expect("groups")
        .mutate(&group.group_id, |doc| {
            cccc_core::actors::add(doc, cccc_contracts::Actor::new("bob-dev")).map(|_| ())
        })
        .expect("alice's own bob-dev");
    let identity = InstanceIdentity::load(&alice).expect("identity");
    let mut roster = Roster::create(&group.group_id, &identity.public_key_b64, "Alice", "");
    roster.sign(&identity).expect("sign");
    store(&alice, &group.group_id)
        .save_roster(&roster)
        .expect("share");
    round(&alice).await; // publishes bob-dev's card as alice's
    let key = create_key(&alice, &group.group_id, None, None).expect("key");
    begin_join(&bob, key, "Bob", None).expect("join");
    round(&bob).await;
    let roster = store(&bob, &group.group_id).roster().expect("roster");
    let own = InstanceIdentity::load(&bob)
        .expect("identity")
        .public_key_b64;
    assert_eq!(roster.member_by_key(&own).expect("bob").handle, "bob2");
    round(&bob).await; // pulls alice's history, the bob-dev card included
    assert!(
        recent_errors(&bob, &group.group_id).is_empty(),
        "{:?}",
        recent_errors(&bob, &group.group_id)
    );
    let at_bob = GroupStore::new(bob.clone())
        .expect("groups")
        .load(&group.group_id)
        .expect("replica");
    assert!(cccc_core::actors::shared_agents(&at_bob).any(|agent| agent["id"] == "bob-dev"));
}

#[test]
fn relay_urls_travel_with_the_addresses() {
    assert_eq!(
        relay_url("https://relay.example.com").as_deref(),
        Some("https://relay.example.com/")
    );
    assert_eq!(relay_url("10.0.0.2:4433"), None);
    assert_eq!(relay_url("http://relay.example.com/"), None, "HTTPS only");
    assert_eq!(relay_url("https://relay.example.com/other"), None);
    let temp = tempfile::tempdir().expect("temp");
    let home = instance(&temp, "peers");
    let advertised: Vec<String> = [
        "10.0.0.2:4433",
        "https://a.example.com/",
        "https://b.example.com/",
        "https://c.example.com/",
        "not an address",
    ]
    .map(String::from)
    .to_vec();
    note_peer(&home, "g_x", "bob", &advertised);
    assert_eq!(
        load_peers(&home, "g_x").addresses["bob"],
        [
            "10.0.0.2:4433",
            "https://a.example.com/",
            "https://b.example.com/"
        ]
    );
}

#[test]
fn joins_check_ids_and_existing_paths_before_writing() {
    let temp = tempfile::tempdir().unwrap();
    let home = instance(&temp, "protected");
    let owner = InstanceIdentity::load(&home).unwrap();
    let key = |id| JoinKey::create(id, &owner.public_key_b64, OwnerAddr::default(), None, None);
    for id in ["", "g_invalid/name", "g_invalid.name", "g_..", "joining"] {
        assert!(begin_join(&home, key(id), "Member", None).is_err());
        assert!(cancel_join(&home, id).is_err());
    }
    let group = GroupStore::new(home.clone())
        .unwrap()
        .create("keep", "")
        .unwrap();
    let existing = &group.group_id;
    assert_eq!(
        begin_join(&home, key(existing), "Member", None)
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    let orphan = shared_dir(&home).join("g_orphan");
    std::fs::create_dir_all(&orphan).unwrap();
    std::fs::write(orphan.join("keys.json"), b"retained").unwrap();
    assert!(begin_join(&home, key("g_orphan"), "Member", None).is_err());
    assert_eq!(
        std::fs::read(orphan.join("keys.json")).unwrap(),
        b"retained"
    );
    assert!(joining(&home).is_empty());
    let pending = key("g_fresh");
    begin_join(&home, pending.clone(), "Member", None).unwrap();
    begin_join(&home, pending.clone(), "Member", None).unwrap();
    assert!(begin_join(&home, key("g_fresh"), "Member", None).is_err());
    assert_eq!(joining(&home)[0].key, pending);
    cancel_join(&home, "g_fresh").unwrap();
    assert!(joining(&home).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn single_use_reservation_survives_interruption_and_retries() {
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "reserve").await;
    let carol = instance(&temp, "reserve-carol");
    let peer = InstanceIdentity::load(&carol).unwrap().public_key_b64;
    let other = InstanceIdentity::load(&instance(&temp, "reserve-other"))
        .unwrap()
        .public_key_b64;
    let key = create_key(&alice, &id, None, Some(1)).unwrap();
    let store = store(&alice, &id);
    let mut keys = store.keys().unwrap();
    let record = keys.iter_mut().find(|k| k.key_id == key.key_id).unwrap();
    // Simulate a stop after the durable reservation and before roster publication.
    record
        .admit(&key.secret, &peer, chrono::Utc::now())
        .unwrap();
    store.save_keys(&keys).unwrap();
    assert!(
        !store
            .roster()
            .unwrap()
            .members
            .iter()
            .any(|m| m.key == peer)
    );
    assert!(admit(&alice, &id, &key.key_id, &key.secret, &other, "Other").is_err());
    let (first, handle) = admit(&alice, &id, &key.key_id, &key.secret, &peer, "Carol").unwrap();
    let (again, second) = admit(&alice, &id, &key.key_id, &key.secret, &peer, "New Name").unwrap();
    assert_eq!(first.epoch, again.epoch);
    assert_eq!(handle, second);
    assert_eq!(store.keys().unwrap().last().unwrap().used_by, vec![peer]);
    assert!(!shared_dir(&bob).join(&id).join("join_key.json").exists());
    assert!(joining(&bob).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn delayed_join_cannot_replace_an_existing_group() {
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "delayed").await;
    let key = create_key(&alice, &id, None, None).unwrap();
    let before = store(&bob, &id).roster().unwrap();
    let fresh = owner_change(&alice, &id, |roster, _| {
        roster.dissolve();
        Ok(())
    })
    .unwrap();
    assert_eq!(
        create_replica(&bob, &key, &fresh, "replacement", "")
            .unwrap_err()
            .kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(store(&bob, &id).roster().unwrap().epoch, before.epoch);
    assert!(
        !GroupStore::new(bob)
            .unwrap()
            .load(&id)
            .unwrap()
            .title
            .contains("replacement")
    );
}

#[test]
fn fetch_windows_are_contiguous_and_rotate_past_a_stalled_author() {
    let mut work = vec![
        ("alice".to_owned(), 1, u64::MAX),
        ("bob".to_owned(), 1, 4),
        ("carol".to_owned(), 1, 9),
    ];
    rotate_authors(&mut work, "alice");
    assert_eq!(work[0].0, "bob");
    let event = |seq| {
        let mut event = Event::new("chat.message", "g_batch");
        event.data.insert(
            "sg".into(),
            serde_json::json!({"seq":seq,"author":"alice","hlc":"1-0","prev":""}),
        );
        event
    };
    let valid = |batch: &[Event]| validate_batch(batch, "g_batch", "alice", 1, u64::MAX, 2).is_ok();
    assert!(!valid(&[]));
    assert!(!valid(&[event(2)]));
    assert!(!valid(&[event(1), event(1)]));
    assert!(!valid(&[event(1), event(2), event(3)]));
    assert!(valid(&[event(1), event(2)]));
    assert!(
        validate_batch(
            &[event(u64::MAX), event(0)],
            "g_batch",
            "alice",
            u64::MAX,
            u64::MAX,
            2
        )
        .is_err()
    );
}

#[tokio::test]
async fn owner_compares_equal_length_histories_and_verifies_the_second_event() {
    use cccc_core::shared_group::{Hlc, chain::ChainHead, seal_event};
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "heads").await;
    let signer = InstanceIdentity::load(&bob).unwrap();
    send(&bob, &id, "one");
    let mut other = Event::new("chat.message", &id);
    other.by = "user:bob".into();
    other.data.insert("to".into(), serde_json::json!(["@all"]));
    other.data.insert("text".into(), serde_json::json!("two"));
    seal_event(
        &signer,
        &mut other,
        "bob",
        &ChainHead::default(),
        Hlc::default(),
    )
    .unwrap();
    assert!(matches!(
        import_with(&alice, &id, &other, &mut |_| {}).unwrap(),
        ImportOutcome::Appended { .. }
    ));
    // Bob sees a real event on Alice at his own sequence, but it is a
    // different event. A bare version vector would wrongly mark it received.
    round(&bob).await;
    assert!(group_status(&bob, &id)["members"][0]["received"]["bob"].is_null());
    let owner = store(&alice, &id);
    let peer = key_bytes(&signer.public_key_b64).unwrap();
    let request = conflicts::request(
        &alice,
        &owner.roster().unwrap(),
        peer,
        &owner.state().unwrap(),
    )
    .unwrap();
    conflicts::check(&alice, &id, peer, &local_addresses(&bob), request).await;
    assert_eq!(owner.state().unwrap().conflicts.get("bob"), Some(&1));
    assert_eq!(texts(&alice, &id), vec![("user:bob".into(), "two".into())]);
}

#[tokio::test]
async fn owner_checks_conflicting_signed_heads_without_accepting_a_peers_claim() {
    use cccc_core::shared_group::import::{ConflictProof, record_conflict};
    use cccc_core::shared_group::{Hlc, chain::ChainHead, seal_event};
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "compare").await;
    let signing = InstanceIdentity::load(&bob).unwrap();
    let signed = |text: &str| {
        let mut event = Event::new("chat.message", &id);
        event.by = "user:bob".into();
        event.data.insert("to".into(), serde_json::json!(["@all"]));
        event.data.insert("text".into(), serde_json::json!(text));
        seal_event(
            &signing,
            &mut event,
            "bob",
            &ChainHead::default(),
            Hlc::default(),
        )
        .unwrap();
        event
    };
    let first = signed("one");
    let second = signed("two");
    let owner = store(&alice, &id);
    let local = store(&bob, &id);
    let mut damaged = second.clone();
    damaged
        .data
        .insert("text".into(), serde_json::json!("changed"));
    assert!(
        !record_conflict(
            &local,
            &ConflictProof {
                first: first.clone(),
                second: damaged
            }
        )
        .unwrap()
    );
    assert!(record_conflict(&local, &ConflictProof { first, second }).unwrap());
    let peer = key_bytes(&signing.public_key_b64).unwrap();
    let request = conflicts::request(
        &alice,
        &owner.roster().unwrap(),
        peer,
        &owner.state().unwrap(),
    )
    .unwrap();
    let addresses = local_addresses(&bob);
    conflicts::check(&alice, &id, peer, &addresses, request).await;
    assert_eq!(owner.state().unwrap().conflicts.get("bob"), Some(&1));
    assert!(
        conflicts::request(
            &alice,
            &owner.roster().unwrap(),
            peer,
            &owner.state().unwrap()
        )
        .is_none()
    );
}

#[tokio::test]
async fn relayed_history_keeps_the_chain_without_adding_unread_or_deliveries() -> anyhow::Result<()>
{
    use cccc_core::{
        inbox,
        shared_group::{import::import, seal_event},
    };
    let temp = tempfile::tempdir()?;
    let (alice, bob, id) = alice_and_bob(&temp, "legacy-relay").await;
    let local = GroupStore::new(bob.clone())?;
    local.mutate(&id, |group| {
        group.state = cccc_contracts::GroupState::Paused;
        cccc_core::actors::add(group, cccc_contracts::Actor::new("bob-reader"))?;
        Ok(())
    })?;
    let owner = GroupStore::new(alice.clone())?;
    owner.mutate(&id, |group| {
        group.state = cccc_contracts::GroupState::Paused;
        cccc_core::actors::add(group, cccc_contracts::Actor::new("reader"))?;
        Ok(())
    })?;
    let source = store(&alice, &id);
    let path = owner.ledger_path(&id)?;
    let ordinary = |text: &str| {
        let mut event = Event::new("chat.message", &id);
        event.by = "user".into();
        event.data.insert("message_mode".into(), "send".into());
        event.data.insert("text".into(), text.into());
        event.data.insert("to".into(), serde_json::json!(["@all"]));
        cccc_core::ledger::append(&path, &event)
    };
    ordinary("before")?;
    // Add signed events from an old writer *after* join, so the join-time
    // filter alone cannot silence them.
    let relay = |home: &HomeLayout, author: &str| -> anyhow::Result<()> {
        let identity = InstanceIdentity::load(home)?;
        for (by, mode) in [("connect:peer", "mail"), ("g_elsewhere::dev", "send")] {
            let mut wire = Event::new("chat.message", &id);
            wire.by = by.into();
            wire.data.insert("message_mode".into(), mode.into());
            wire.data.insert("to".into(), serde_json::json!(["@all"]));
            let state = store(home, &id).state()?;
            seal_event(
                &identity,
                &mut wire,
                author,
                &state.head(author),
                state.clock().tick(0),
            )?;
            assert!(matches!(
                import(home, &id, &wire)?,
                ImportOutcome::Appended { .. }
            ));
        }
        Ok(())
    };
    relay(&alice, "alice")?;
    ordinary("after")?;
    round(&bob).await;
    assert_eq!(chat_ids(&bob, &id).len(), 4);
    assert_eq!(
        store(&bob, &id).state()?.head("alice"),
        source.state()?.head("alice")
    );
    let doc = local.load(&id)?;
    let actor = "bob-reader";
    assert!(inbox::list_unread(&bob, &doc, actor, 10)?.is_empty());
    assert_eq!(
        inbox::unread_counts(&bob, &doc, &[actor.into()], 10)?[actor],
        0
    );
    let pending = inbox::pending_deliveries(&bob, &doc, actor, 10)?;
    assert_eq!(pending.len(), 2);
    assert!(pending.iter().all(|event| event.by == "user:alice"));
    assert_eq!(
        inbox::unclaimed_or_unsubmitted_deliveries(&bob, &doc, actor, None, 10)?.len(),
        2
    );

    // The original endpoint keeps its real audience and delivery history.
    // Importing a member's relays back to the owner must not add any work.
    relay(&bob, "bob")?;
    round(&alice).await;
    assert_eq!(chat_ids(&alice, &id).len(), 6);
    let mut owner_doc = owner.load(&id)?;
    let mail = inbox::list_unread(&alice, &owner_doc, "reader", 10)?;
    assert_eq!(mail.len(), 1);
    assert_eq!(
        cccc_core::shared_group::SgMeta::of(&mail[0])
            .expect("signed")
            .author,
        "alice"
    );
    let pending = inbox::pending_deliveries(&alice, &owner_doc, "reader", 10)?;
    assert_eq!(pending.len(), 3);
    assert!(pending.iter().all(|event| {
        cccc_core::shared_group::SgMeta::of(event).is_some_and(|meta| meta.author == "alice")
    }));
    assert!(inbox::is_for_actor(&owner_doc, &mail[0], "reader"));
    owner_doc.extra.get_mut("shared_group").expect("shared")["handle"] = serde_json::Value::Null;
    assert!(!inbox::is_for_actor(&owner_doc, &mail[0], "reader"));
    // A warmed projection must also stop matching when the handle is missing.
    assert!(inbox::list_unread(&alice, &owner_doc, "reader", 10)?.is_empty());
    shutdown(&alice).await;
    shutdown(&bob).await;
    Ok(())
}

#[tokio::test]
async fn missing_history_sequence_is_reported_once_and_clears_on_recovery() {
    struct Gap(Arc<dyn SharedGroupInbound>);
    impl SharedGroupInbound for Gap {
        fn handle(
            &self,
            key: [u8; 32],
            paths: Vec<String>,
            bytes: Vec<u8>,
        ) -> BoxFuture<'static, Result<Vec<u8>, String>> {
            let fetch = matches!(serde_json::from_slice(&bytes), Ok(Request::Fetch { .. }));
            let response = self.0.handle(key, paths, bytes);
            Box::pin(async move {
                let bytes = response.await?;
                if fetch
                    && let Response::Events { mut events } =
                        serde_json::from_slice(&bytes).expect("history response")
                {
                    events.remove(1);
                    return Ok(
                        serde_json::to_vec(&Response::Events { events }).expect("gap response")
                    );
                }
                Ok(bytes)
            })
        }
    }
    let temp = tempfile::tempdir().expect("temporary home");
    let (alice, bob, id) = alice_and_bob(&temp, "history-gap").await;
    for text in ["first", "middle", "last"] {
        send(&alice, &id, text);
    }
    let peer = key_bytes(
        &InstanceIdentity::load(&alice)
            .expect("owner identity")
            .public_key_b64,
    )
    .expect("owner key");
    let host = memory_host();
    let replace = |replacement: Option<Arc<dyn SharedGroupInbound>>| {
        let mut all = host.inbound.lock().expect("memory links");
        let (_, _, inbound) = all
            .values_mut()
            .find(|(root, _, _)| root.root() == alice.root())
            .expect("owner endpoint");
        let next = replacement.unwrap_or_else(|| Arc::new(Gap(inbound.clone())));
        std::mem::replace(inbound, next)
    };
    let original = replace(None);
    for _ in 0..2 {
        round(&bob).await;
        assert!(chat_ids(&bob, &id).is_empty());
        assert!(refused_before(&bob, &id, peer, "alice", 1));
        refusals().lock().expect("retry map").remove(&(
            bob.root().to_owned(),
            id.clone(),
            peer,
            "alice".into(),
        ));
    }
    let status = group_status(&bob, &id);
    let errors = status["errors"].as_array().expect("status errors");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["author"], "alice");
    assert_eq!(errors[0]["seq"], 2);
    assert!(
        errors[0]["reason"]
            .as_str()
            .expect("error reason")
            .contains("missing")
    );
    replace(Some(original));
    round(&bob).await;
    assert_eq!(chat_ids(&bob, &id).len(), 3);
    assert_eq!(group_status(&bob, &id)["errors"], serde_json::json!([]));
    shutdown(&alice).await;
    shutdown(&bob).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stalled_history_does_not_starve_another_group() {
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "fair").await;
    let identity = InstanceIdentity::load(&alice).unwrap();
    let peer = key_bytes(&identity.public_key_b64).unwrap();
    let second = GroupStore::new(alice.clone())
        .unwrap()
        .create("healthy", "")
        .unwrap()
        .group_id;
    let mut roster = Roster::create(&second, &identity.public_key_b64, "Alice", "");
    roster.sign(&identity).unwrap();
    store(&alice, &second).save_roster(&roster).unwrap();
    let key = create_key(&alice, &second, None, None).unwrap();
    begin_join(&bob, key, "Bob", None).unwrap();
    round(&bob).await;

    // A fixture with an advertised head but no matching event must yield.
    let source = store(&alice, &id);
    let mut state = source.state().unwrap();
    state.heads.entry("alice".into()).or_default().seq = u64::MAX;
    source.save_state(&state).unwrap();
    send(&alice, &second, "healthy");
    tokio::time::timeout(Duration::from_secs(5), round(&bob))
        .await
        .expect("bounded round");
    assert_eq!(
        texts(&bob, &second),
        vec![("user:alice".into(), "healthy".into())]
    );
    for home in [&alice, &bob] {
        let errors = recent_errors(home, &id);
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0]["author"], "alice");
        assert_eq!(errors[0]["seq"], 1);
    }
    assert!(refused_before(&bob, &id, peer, "alice", 1));
    assert!(!refused_before(&bob, &second, peer, "alice", 1));
    assert_eq!(store(&bob, &id).state().unwrap().head("alice").seq, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn dial_back_uses_authenticated_paths_and_only_roster_members() {
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "hints").await;
    let bob_key = key_bytes(&InstanceIdentity::load(&bob).unwrap().public_key_b64).unwrap();
    let roster = store(&alice, &id).roster().unwrap();
    assert!(
        wanted(
            &roster,
            &VersionVector::new(),
            &VersionVector::from([("unknown".into(), 7)])
        )
        .is_empty()
    );
    let req = Request::Sync {
        group_id: id.clone(),
        roster,
        vv: VersionVector::new(),
        addresses: vec!["192.168.1.17:9321".into(), "https://other.example/".into()],
    };
    let link = Inbound {
        home: alice.clone(),
    };
    link.handle(
        bob_key,
        vec!["10.2.3.4:4444".into()],
        serde_json::to_vec(&req).unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(load_peers(&alice, &id).addresses["bob"], ["10.2.3.4:4444"]);
    owner_change(&alice, &id, |r, _| r.remove("bob", 0)).unwrap();
    assert!(!load_peers(&alice, &id).addresses.contains_key("bob"));
}

#[test]
fn history_pages_stop_before_the_frame_limit() {
    let first = Event::new("chat.message", "g_large");
    let second = Event::new("chat.message", "g_large");
    let limit = serde_json::to_vec(&first).unwrap().len() + 33;
    let page = history_page(vec![first.clone(), second], limit);
    assert!(serde_json::to_vec(&page).unwrap().len() <= limit);
    let Response::Events { events } = page else {
        panic!("missing history page")
    };
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].id, first.id);
    assert!(matches!(
        history_page(vec![first], 1),
        Response::Refused { .. }
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn stopping_keeps_the_owner_local_and_isolates_later_shares() {
    let temp = tempfile::tempdir().unwrap();
    let (owner, member, id) = alice_and_bob(&temp, "turn").await;
    let groups = GroupStore::new(owner.clone()).unwrap();
    let scope = cccc_core::scope::detect(temp.path()).unwrap();
    cccc_core::group_scope::attach(&groups, &id, scope).unwrap();
    groups
        .mutate(&id, |doc| {
            cccc_core::actors::add(doc, cccc_contracts::Actor::new("local-agent"))?;
            doc.extra
                .insert("local_setting".into(), serde_json::json!("keep"));
            Ok(())
        })
        .unwrap();
    let before = groups.load(&id).unwrap();
    let key = create_key(&owner, &id, None, None).unwrap();
    send(&owner, &id, "original share");
    round(&member).await;
    assert!(SharedGroupStore::stop_sharing(&member, &id).is_err());
    assert!(!store(&owner, &id).roster().unwrap().dissolved);
    SharedGroupStore::stop_sharing(&owner, &id).unwrap();
    SharedGroupStore::stop_sharing(&owner, &id).unwrap();
    assert!(SharedGroupStore::for_local(&owner, &id).unwrap().is_none());
    assert!(store(&owner, &id).keys().unwrap().is_empty());
    assert!(store(&owner, &id).roster().unwrap().dissolved);
    store(&owner, &id).refresh_mirror().unwrap();
    let local = groups.load(&id).unwrap();
    assert_eq!(local.generation, before.generation);
    assert_eq!(local.actors, before.actors);
    assert_eq!(local.scopes, before.scopes);
    assert_eq!(local.active_scope_key, before.active_scope_key);
    assert_eq!(local.extra["local_setting"], "keep");
    assert!(!local.extra.contains_key("shared_group"));
    send(&owner, &id, "private interval");
    assert!(export(&owner, &id, "alice", 1, 100).unwrap().is_empty());

    // The original member is still offline while the owner starts a new share.
    SharedGroupStore::share(&owner, &id, "Alice").unwrap();
    let current = SharedGroupStore::for_local(&owner, &id).unwrap().unwrap();
    let next = current.wire_id().to_owned();
    assert_ne!(next, id);
    assert_eq!(group_status(&owner, &id)["wire_group"], next);
    assert_eq!(current.local_id().unwrap(), id);
    assert!(create_key(&owner, &id, None, None).is_err());
    let peer = InstanceIdentity::load(&member).unwrap();
    assert!(
        admit(
            &owner,
            &id,
            &key.key_id,
            &key.secret,
            &peer.public_key_b64,
            "Bob"
        )
        .is_err()
    );
    round(&member).await;
    assert!(store(&member, &id).roster().unwrap().dissolved);
    assert!(try_send(&member, &id, "closed").is_err());
    assert_eq!(
        texts(&member, &id),
        vec![("user:alice".into(), "original share".into())]
    );
    assert_eq!(current.roster().unwrap().members.len(), 1);

    // A fresh invitation is usable on an instance that kept its old history.
    let ledger = groups.ledger_path(&id).unwrap();
    let private = cccc_core::ledger::read_all(&ledger)
        .unwrap()
        .into_iter()
        .find(|e| e.data.get("text").is_some_and(|s| s == "private interval"))
        .unwrap();
    let mut reply = Event::new("chat.message", &id);
    reply.by = "user".into();
    reply.data=serde_json::json!({"to":["@all"], "reply_to":private.id,"quote_text":"private interval","text":"quoted"}).as_object().unwrap().clone();
    assert_eq!(
        cccc_core::ledger::append(&ledger, &reply)
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    send(&owner, &id, "new share");
    let invite = create_key(&owner, &next, None, None).unwrap();
    begin_join(&member, invite, "Bob", None).unwrap();
    round(&member).await;
    round(&owner).await;
    round(&member).await;
    assert_eq!(
        texts(&member, &next),
        vec![("user:alice".into(), "new share".into())]
    );
    let replica = GroupStore::new(member.clone())
        .unwrap()
        .load(&next)
        .unwrap();
    assert_eq!(replica.title, before.title);
    assert!(cccc_core::actors::shared_agents(&replica).any(|actor| actor["id"] == "local-agent"));
    send(&member, &next, "reply");
    round(&owner).await;
    assert_eq!(
        texts(&owner, &id)
            .iter()
            .map(|e| e.1.as_str())
            .collect::<Vec<_>>(),
        ["original share", "private interval", "new share", "reply"]
    );
    assert_eq!(
        export(&owner, &next, "bob", 1, 1).unwrap()[0].group_id,
        next
    );
    store(&owner, &id).refresh_mirror().unwrap();
    assert_eq!(
        groups.load(&id).unwrap().extra["shared_group"]["people"][0]["handle"],
        "bob"
    );
    SharedGroupStore::stop_sharing(&owner, &id).unwrap();
    send(&owner, &id, "local again");
    round(&member).await;
    assert!(try_send(&member, &next, "closed too").is_err());
    SharedGroupStore::purge_local(&owner, &id).unwrap();
    assert!(!current.is_shared() && !store(&owner, &id).is_shared());
}

#[tokio::test(flavor = "multi_thread")]
async fn owner_can_copy_a_valid_invitation_after_reopening_without_consuming_it() {
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "key-copy").await;
    let original = create_key(&alice, &id, None, Some(2)).unwrap();
    let reopened = HomeLayout::from_path(alice.root()).unwrap();
    let owner = store(&reopened, &id);
    let before = owner.keys().unwrap();
    let persisted = serde_json::to_string(&before).unwrap();
    assert!(!persisted.contains(&original.secret));
    assert!(!persisted.contains(&original.encode()));
    let copy = || existing_key(&reopened, &owner, &original.key_id, false);
    assert!(copy().unwrap().encode() == original.encode());
    assert!(copy().unwrap().encode() == original.encode());
    assert_eq!(owner.keys().unwrap(), before);
    assert!(existing_key(&bob, &store(&bob, &id), &original.key_id, false).is_err());
    assert!(existing_key(&alice, &owner, &original.key_id, true).is_err());
    let mut changed = before;
    let entry = changed
        .iter_mut()
        .find(|r| r.key_id == original.key_id)
        .unwrap();
    entry.max_uses = Some(3);
    assert!(
        entry
            .copy_key(&id, &InstanceIdentity::load(&alice).unwrap())
            .is_err()
    );
    entry.max_uses = Some(2);
    entry.used_by.push("one".into());
    owner.save_keys(&changed).unwrap();
    assert!(copy().unwrap().encode() == original.encode());
    let entry = changed
        .iter_mut()
        .find(|r| r.key_id == original.key_id)
        .unwrap();
    entry.used_by.push("two".into());
    assert_eq!(entry.copy_status(chrono::Utc::now()), "exhausted");
    owner.save_keys(&changed).unwrap();
    assert!(copy().is_err());
    let entry = changed
        .iter_mut()
        .find(|r| r.key_id == original.key_id)
        .unwrap();
    entry.used_by.clear();
    entry.revoked = true;
    owner.save_keys(&changed).unwrap();
    assert!(copy().is_err());
    let expired = create_key(
        &alice,
        &id,
        Some(chrono::Utc::now() - chrono::Duration::days(1)),
        None,
    )
    .unwrap();
    assert!(existing_key(&alice, &owner, &expired.key_id, false).is_err());
    let active = create_key(&alice, &id, None, None).unwrap();
    SharedGroupStore::stop_sharing(&alice, &id).unwrap();
    assert!(existing_key(&alice, &owner, &active.key_id, false).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_legacy_invite_can_only_be_replaced_with_confirmation_preserving_its_limits() {
    let temp = tempfile::tempdir().unwrap();
    let (alice, _, id) = alice_and_bob(&temp, "legacy-key").await;
    let owner = store(&alice, &id);
    let legacy = JoinKey::create(
        &id,
        &owner.roster().unwrap().owner_key,
        OwnerAddr::default(),
        Some(chrono::Utc::now() + chrono::Duration::hours(1)),
        Some(2),
    );
    let mut old = KeyRecord::of(&legacy);
    old.used_by.push("already admitted".into());
    owner.save_keys(&[old.clone()]).unwrap();
    let call = |op: &str, by: &str, key_id: &str, confirm: bool| {
        let request: cccc_contracts::DaemonRequest = serde_json::from_value(serde_json::json!({
            "op":op,"args":{"group_id":id,"by":by,"key_id":key_id,"confirm":confirm}
        }))
        .unwrap();
        crate::handle_request(&alice, &request)
    };
    let list = call("shared_group_key_list", "user", &legacy.key_id, false);
    assert_eq!(list.result["keys"][0]["copy_status"], "legacy");
    assert!(list.result["keys"][0].get("secret_digest").is_none());
    assert!(!call("shared_group_key_copy", "user", &legacy.key_id, false).ok);
    assert!(!call("shared_group_key_reset", "user", &legacy.key_id, false).ok);
    assert!(!call("shared_group_key_reset", "agent", &legacy.key_id, true).ok);
    assert_eq!(owner.keys().unwrap(), vec![old.clone()]);
    let reset = call("shared_group_key_reset", "user", &legacy.key_id, true);
    assert!(reset.ok);
    let replacement = JoinKey::decode(reset.result["key"].as_str().unwrap()).unwrap();
    assert_ne!(replacement.key_id, legacy.key_id);
    assert_eq!(replacement.expires_at, legacy.expires_at);
    assert_eq!(replacement.max_uses, legacy.max_uses);
    assert!(!call("shared_group_key_reset", "user", &legacy.key_id, true).ok);
    let records = owner.keys().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].used_by, old.used_by);
    assert!(!call("shared_group_key_copy", "agent", &replacement.key_id, false).ok);
    let copied = call("shared_group_key_copy", "user", &replacement.key_id, false);
    assert!(copied.ok && copied.result["key"] == reset.result["key"]);
    let listing = call("shared_group_key_list", "user", &replacement.key_id, false);
    assert_eq!(listing.result["keys"][0]["copy_status"], "ready");
    assert!(
        !serde_json::to_string(&listing.result)
            .unwrap()
            .contains(&replacement.secret)
    );
    assert!(
        !serde_json::to_string(&listing.result)
            .unwrap()
            .contains(&replacement.encode())
    );
    assert!(
        admit(
            &alice,
            &id,
            &legacy.key_id,
            &legacy.secret,
            "unused",
            "Other"
        )
        .is_err()
    );
}

fn chat_ids(home: &HomeLayout, group_id: &str) -> Vec<String> {
    let path = GroupStore::new(home.clone())
        .unwrap()
        .ledger_path(group_id)
        .unwrap();
    cccc_core::ledger::inspect(&path, |events, _| {
        let mut ids: Vec<_> = events
            .iter()
            .filter(|e| e.kind == "chat.message")
            .map(|e| e.id.clone())
            .collect();
        ids.sort_unstable();
        assert!(
            ids.windows(2).all(|pair| pair[0] != pair[1]),
            "duplicate chat message"
        );
        ids
    })
    .unwrap()
}

fn group_status(home: &HomeLayout, id: &str) -> serde_json::Value {
    let response = crate::handle_request(
        home,
        &cccc_contracts::DaemonRequest {
            v: 1,
            op: "shared_group_status".into(),
            args: serde_json::json!({"by":"user","group_id":id})
                .as_object()
                .unwrap()
                .clone(),
        },
    );
    assert!(response.ok, "{:?}", response.error);
    response.result["groups"][0].clone()
}

#[tokio::test]
async fn a_receipt_requires_the_peers_ledger_copy_and_survives_an_offline_retry() {
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "received").await;
    let local = store(&alice, &id);
    let remote = store(&bob, &id);
    let saved = || group_status(&alice, &id)["members"][1]["received"]["alice"].as_u64();
    assert_eq!(group_status(&alice, &id)["wire_group"], id);
    let mut message = Event::new("chat.message", &id);
    message.by = "user".into();
    message.data = serde_json::json!({"text":"hello","to":["user:bob"],"message_mode":"send"})
        .as_object()
        .unwrap()
        .clone();
    cccc_core::ledger::append(
        &GroupStore::new(alice.clone())
            .unwrap()
            .ledger_path(&id)
            .unwrap(),
        &message,
    )
    .unwrap();
    // Online and even claiming our head is insufficient when Fetch is empty.
    let initial = remote.state().unwrap();
    remote.save_state(&local.state().unwrap()).unwrap();
    round(&alice).await;
    assert_eq!(saved(), None);
    remote.save_state(&initial).unwrap();
    round(&bob).await;
    assert_eq!(
        texts(&bob, &id),
        vec![("user:alice".into(), "hello".into())]
    );
    assert_eq!(saved(), None);
    // The peer is one event behind. Confirm just its earlier head, then
    // avoid another read until that head advances.
    send(&alice, &id, "later");
    let fetches = || memory_host().fetches.lock().unwrap()[alice.root()];
    let before = fetches();
    round(&alice).await;
    assert_eq!(saved(), Some(1));
    round(&alice).await;
    assert_eq!(fetches(), before + 1);
    assert!(
        group_status(&alice, &id)["members"][0]["received"]
            .as_object()
            .unwrap()
            .is_empty()
    );
    shutdown(&bob).await;
    round(&alice).await;
    assert_eq!(saved(), Some(1));
    started(&bob).await;
    round(&bob).await;
    round(&alice).await;
    round(&bob).await;
    assert_eq!(saved(), Some(2));
    assert_eq!(texts(&bob, &id).len(), 2);
    owner_change(&alice, &id, |r, _| r.remove("bob", 0)).unwrap();
    assert_eq!(saved(), None);
    shutdown(&alice).await;
    shutdown(&bob).await;
}

#[tokio::test]
async fn replicas_recover_after_member_and_owner_outages() {
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "offline").await;
    let carol = instance(&temp, "offline-carol");
    started(&carol).await;
    let key = create_key(&alice, &id, None, Some(1)).unwrap();
    begin_join(&carol, key, "Carol", None).unwrap();
    round(&carol).await;
    round(&bob).await;
    round(&carol).await;
    let all = [&alice, &bob, &carol];
    for home in all {
        assert_eq!(store(home, &id).roster().unwrap().active().count(), 3);
    }
    shutdown(&bob).await;
    send(&alice, &id, "member offline");
    round(&alice).await;
    round(&carol).await;
    assert_eq!(chat_ids(&carol, &id).len(), 1);
    round(&alice).await;
    let status = group_status(&alice, &id);
    assert!(status["members"][1]["received"]["alice"].is_null());
    assert_eq!(status["members"][2]["received"]["alice"], 1);
    assert!(chat_ids(&bob, &id).is_empty());
    started(&bob).await;
    round(&bob).await;
    assert_eq!(chat_ids(&bob, &id), chat_ids(&alice, &id));

    shutdown(&alice).await;
    for i in 0..20 {
        send(&bob, &id, &format!("bob {i}"));
        send(&carol, &id, &format!("carol {i}"));
    }
    round(&bob).await;
    round(&carol).await;
    assert_eq!(chat_ids(&alice, &id).len(), 1);
    assert_eq!(chat_ids(&bob, &id).len(), 41);
    assert_eq!(chat_ids(&bob, &id), chat_ids(&carol, &id));
    started(&alice).await;
    send(&alice, &id, "owner online");
    for _ in 0..2 {
        for home in all {
            round(home).await;
        }
    }
    let expected = chat_ids(&alice, &id);
    assert_eq!(expected.len(), 42);
    let vector = VersionVector::from([
        ("alice".into(), 2),
        ("bob".into(), 20),
        ("carol".into(), 20),
    ]);
    for home in all {
        assert_eq!(chat_ids(home, &id), expected);
        assert_eq!(store(home, &id).state().unwrap().version_vector(), vector);
        assert!(recent_errors(home, &id).is_empty());
        shutdown(home).await;
    }
}

async fn check_join_history(count: usize) {
    use cccc_core::inbox;
    let temp = tempfile::tempdir().unwrap();
    let alice = instance(&temp, "history-alice");
    let bob = instance(&temp, "history-bob");
    started(&alice).await;
    started(&bob).await;
    let groups = GroupStore::new(alice.clone()).unwrap();
    let id = groups.create("History", "").unwrap().group_id;
    SharedGroupStore::share(&alice, &id, "Alice").unwrap();
    let ledger = groups.ledger_path(&id).unwrap();
    let write = |index: usize| {
        let mut event = Event::new("chat.message", &id);
        event.by = "user".into();
        let mode = if index.is_multiple_of(2) {
            "mail"
        } else {
            "send"
        };
        event
            .data
            .insert("text".into(), format!("message {index}").into());
        event.data.insert("to".into(), serde_json::json!(["@all"]));
        event.data.insert("message_mode".into(), mode.into());
        cccc_core::ledger::append(&ledger, &event).unwrap();
    };
    for i in 0..count {
        write(i);
    }
    let key = create_key(&alice, &id, None, Some(1)).unwrap();
    begin_join(&bob, key, "Bob", None).unwrap();
    round(&bob).await;
    let local = GroupStore::new(bob.clone()).unwrap();
    // The replica is usable before catch-up completes. Keep delivery paused
    // so that the pending queue can be inspected without launching a runtime.
    local
        .mutate(&id, |group| {
            group.state = cccc_contracts::GroupState::Paused;
            cccc_core::actors::add(group, cccc_contracts::Actor::new("bob-reader"))?;
            Ok(())
        })
        .unwrap();
    let shared = store(&bob, &id);
    let mut head = shared.state().unwrap().head("alice").seq;
    assert!(head < count as u64);
    while head < count as u64 {
        round(&bob).await;
        let next = shared.state().unwrap().head("alice").seq;
        assert!(
            next > head && next - head <= FETCH_BATCH as u64,
            "invalid progress {head} -> {next}"
        );
        head = next;
    }
    round(&bob).await;
    let ids = chat_ids(&bob, &id);
    assert_eq!(ids.len(), count);
    assert_eq!(ids, chat_ids(&alice, &id));
    assert!(recent_errors(&bob, &id).is_empty());
    let doc = local.load(&id).unwrap();
    assert_eq!(
        doc.extra["shared_group"]["joined_ms"],
        shared.state().unwrap().joined_ms
    );
    let actor = "bob-reader";
    let counters = || {
        let counts = inbox::unread_counts(&bob, &doc, &[actor.into()], 10).unwrap();
        let unread = inbox::list_unread(&bob, &doc, actor, 10).unwrap();
        let pending = inbox::pending_deliveries(&bob, &doc, actor, 10).unwrap();
        let refill =
            inbox::unclaimed_or_unsubmitted_deliveries(&bob, &doc, actor, None, 10).unwrap();
        (counts[actor], unread.len(), pending.len(), refill.len())
    };
    assert_eq!(
        counters(),
        (0, 0, 0, 0),
        "history must not become Mail or runtime work"
    );
    write(count);
    write(count + 1);
    round(&bob).await;
    round(&bob).await;
    assert_eq!(
        counters(),
        (1, 1, 1, 1),
        "fresh Mail and Send must be visible exactly once"
    );
    assert_eq!(chat_ids(&bob, &id).len(), count + 2);
    let consumed = inbox::consume_unread(&bob, &doc, actor, actor, 10).unwrap();
    assert_eq!(consumed.messages.len(), 1);
    assert_eq!(
        consumed.messages[0].data["text"],
        format!("message {count}")
    );
    round(&bob).await;
    assert_eq!(
        counters(),
        (0, 0, 1, 1),
        "reading Mail does not consume Send"
    );
    shutdown(&alice).await;
    shutdown(&bob).await;
}

#[tokio::test]
async fn joining_history_does_not_add_unread_or_pending_messages() {
    check_join_history(4).await;
}

#[tokio::test]
#[ignore = "full 10,000-message acceptance run (CCCC_SHARED_GROUP_V1 §20)"]
async fn joining_ten_thousand_messages() {
    check_join_history(10_000).await;
}

#[tokio::test]
async fn old_member_recovers_join_time_before_first_inbox_read() {
    use cccc_core::inbox;
    let temp = tempfile::tempdir().unwrap();
    let (alice, bob, id) = alice_and_bob(&temp, "upgrade").await;
    let local = GroupStore::new(bob.clone()).unwrap();
    let shared = store(&bob, &id);
    let joined = shared.state().unwrap().joined_ms;
    assert_ne!(joined, 0);
    let actor = "bob-reader";
    let mut old = local.load(&id).unwrap();
    cccc_core::actors::add(&mut old, cccc_contracts::Actor::new(actor)).unwrap();
    old.extra
        .get_mut("shared_group")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("joined_ms");
    local.save(&old).unwrap();
    let snapshot = std::fs::read(local.group_dir(&id).unwrap().join("group.yaml")).unwrap();
    let signer = InstanceIdentity::load(&alice).unwrap();
    let mut head = cccc_core::shared_group::chain::ChainHead::default();
    for (ms, mode) in [
        (joined - 1, "mail"),
        (joined - 1, "send"),
        (joined, "mail"),
        (joined, "send"),
    ] {
        let mut event = Event::new("chat.message", &id);
        event.by = "user:alice".into();
        event.data = serde_json::json!({"text":ms.to_string(),"to":["@all"],"message_mode":mode})
            .as_object()
            .unwrap()
            .clone();
        let clock = cccc_core::shared_group::Hlc {
            ms,
            counter: u32::from(mode == "send"),
        };
        head = cccc_core::shared_group::seal_event(&signer, &mut event, "alice", &head, clock)
            .unwrap();
        assert!(matches!(
            cccc_core::shared_group::import::import(&bob, &id, &event).unwrap(),
            ImportOutcome::Appended { .. }
        ));
    }
    // No sync loop, roster change or mirror refresh between load and the first read.
    let reopened = GroupStore::new(bob.clone()).unwrap();
    let doc = reopened.load(&id).unwrap();
    assert_eq!(doc.extra["shared_group"]["joined_ms"], joined);
    let unread = inbox::list_unread(&bob, &doc, actor, 10).unwrap();
    let pending = inbox::pending_deliveries(&bob, &doc, actor, 10).unwrap();
    for page in [unread, pending] {
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].data["text"], joined.to_string());
    }
    assert_eq!(
        std::fs::read(local.group_dir(&id).unwrap().join("group.yaml")).unwrap(),
        snapshot
    );
    shutdown(&alice).await;
    shutdown(&bob).await;
}
