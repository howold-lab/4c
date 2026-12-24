//! Two homes in one process joined and synced over real iroh QUIC on loopback.
use super::SharedGroupEndpoint;
use cccc_core::shared_group::join_key::JoinKey;
use cccc_core::shared_group::{Roster, SharedGroupStore};
use cccc_core::{GroupStore, HomeLayout, instance_identity::InstanceIdentity};
use cccc_daemon::shared_group_net as net;

fn home(temp: &tempfile::TempDir, name: &str) -> HomeLayout {
    let home = HomeLayout::from_path(temp.path().join(name)).expect("home");
    home.initialize().expect("initialize");
    InstanceIdentity::load_or_create(&home).expect("identity");
    home
}

fn say(home: &HomeLayout, group_id: &str, text: &str) {
    let mut event = cccc_contracts::Event::new("chat.message", group_id);
    event.by = "user".into();
    event.data.insert("text".into(), serde_json::json!(text));
    let ledger = GroupStore::new(home.clone())
        .expect("groups")
        .ledger_path(group_id)
        .expect("ledger");
    cccc_core::ledger::append(&ledger, &event).expect("append");
}

fn heard(home: &HomeLayout, group_id: &str) -> Vec<String> {
    let ledger = GroupStore::new(home.clone())
        .expect("groups")
        .ledger_path(group_id)
        .expect("ledger");
    cccc_core::ledger::read_all(&ledger)
        .expect("read")
        .into_iter()
        .map(|event| {
            format!(
                "{}: {}",
                event.by,
                event.data["text"].as_str().unwrap_or_default()
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn join_and_sync_over_loopback_quic() {
    net::register(std::sync::Arc::new(SharedGroupEndpoint));
    let temp = tempfile::tempdir().expect("temp");
    let (alice, bob) = (home(&temp, "alice"), home(&temp, "bob"));
    assert!(net::start_endpoint(&alice).await);
    assert!(net::start_endpoint(&bob).await);

    let group = GroupStore::new(alice.clone())
        .expect("groups")
        .create("Over QUIC", "")
        .expect("group");
    let identity = InstanceIdentity::load(&alice).expect("identity");
    let mut roster = Roster::create(&group.group_id, &identity.public_key_b64, "Alice", "");
    roster.sign(&identity).expect("sign");
    SharedGroupStore::new(&alice, &group.group_id)
        .expect("store")
        .save_roster(&roster)
        .expect("share");
    say(&alice, &group.group_id, "hello");

    let key = net::create_key(&alice, &group.group_id, None, None).expect("key");
    assert!(
        key.owner_addr
            .addresses
            .iter()
            .any(|address| address.starts_with("127.0.0.1:"))
    );
    net::begin_join(
        &bob,
        JoinKey::decode(&key.encode()).expect("decode"),
        "Bob",
        None,
    )
    .expect("join");
    net::round(&bob).await;
    assert!(net::joining(&bob).is_empty(), "{:?}", net::joining(&bob));
    net::round(&bob).await;
    assert_eq!(heard(&bob, &group.group_id), vec!["user:alice: hello"]);

    // Bob can dial Alice, but Alice has no dial-back path. Only their
    // existing authenticated connection can bring his new message home.
    let state = alice
        .root()
        .join("state/shared_groups")
        .join(&group.group_id);
    cccc_core::fs::write_secret_json(
        &state.join("peers.json"),
        &serde_json::json!({"addresses":{"bob":[]}}),
    )
    .unwrap();
    say(&bob, &group.group_id, "hi");
    net::round(&alice).await;
    assert_eq!(
        heard(&alice, &group.group_id),
        vec!["user: hello", "user:bob: hi"]
    );
    // Alice has just used the stream Bob initiated. A later direct dial
    // under the same peer key must survive the old connection's late exit.
    let (endpoint, peers, bob_key) = {
        let running = super::running().lock().await;
        let a = &running[alice.root()];
        (
            a.endpoint.clone(),
            a.peers.clone(),
            running[bob.root()].endpoint.id(),
        )
    };
    let old = {
        let mut links = peers.links.lock().await;
        let old = links
            .outbound
            .remove(&bob_key)
            .expect("verified reverse path")
            .connection;
        assert_eq!(links.incoming[&bob_key].stable_id(), old.stable_id());
        old
    };
    let port = super::running().lock().await[bob.root()]
        .endpoint
        .bound_sockets()
        .into_iter()
        .find(std::net::SocketAddr::is_ipv4)
        .unwrap()
        .port();
    let direct = super::connection(
        &endpoint,
        &peers,
        bob_key,
        vec![([127, 0, 0, 1], port).into()],
        Vec::new(),
    )
    .await
    .expect("regular dial still preferred for older peers");
    assert_ne!(old.stable_id(), direct.stable_id());
    let mut links = peers.links.lock().await;
    links.forget(&old);
    assert_eq!(
        links.outbound[&bob_key].connection.stable_id(),
        direct.stable_id()
    );
    drop(links);
    net::shutdown(&alice).await;
    net::shutdown(&bob).await;
}

#[tokio::test]
async fn control_frames_are_bounded_before_dialing() {
    use cccc_daemon::shared_group_net::SharedGroupHost;
    let temp = tempfile::tempdir().unwrap();
    let local = home(&temp, "control");
    let result = SharedGroupEndpoint
        .send(
            local,
            [0; 32],
            vec![],
            vec![],
            vec![0; super::MAX_REQUEST_BYTES + 1],
        )
        .await;
    assert!(result.unwrap_err().contains("frame limit"));
}
