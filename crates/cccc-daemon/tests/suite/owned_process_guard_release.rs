//! An in-process daemon must not leave its process-tree guard behind after a
//! clean shutdown. Each integration test file is its own process, so this file
//! holds the only daemon of its process.

use cccc_client::DaemonClient;
use cccc_contracts::DaemonRequest;
use cccc_core::HomeLayout;
use serde_json::Map;
use std::time::Duration;

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn launches_after_a_clean_daemon_shutdown_do_not_depend_on_its_home() {
    let _guard = crate::DAEMON_TEST_LOCK.lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let home = HomeLayout::from_path(temp.path().join("home")).expect("home");
    let paths = cccc_daemon::DaemonPaths::new(home.clone());
    let daemon = tokio::spawn(cccc_daemon::run(home.clone()));
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !paths.address.exists() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "daemon did not start"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    spawn_owned("while the daemon runs");

    let response = DaemonClient::new(home)
        .call(&DaemonRequest {
            v: 1,
            op: "shutdown".into(),
            args: Map::new(),
        })
        .await
        .expect("request shutdown");
    assert!(response.ok);
    tokio::time::timeout(Duration::from_secs(10), daemon)
        .await
        .expect("daemon shutdown timeout")
        .expect("daemon task")
        .expect("daemon result");

    // Removing the stopped daemon's home must not break later launches in this
    // process: they used to record their intent in its deleted ledger (ENOENT).
    drop(temp);
    spawn_owned("after the stopped daemon's home is removed");
}

#[cfg(unix)]
fn spawn_owned(when: &str) {
    let (mut child, owner) =
        cccc_runtime::OwnedProcessTree::spawn(&mut std::process::Command::new("/usr/bin/true"))
            .unwrap_or_else(|error| panic!("owned launch {when}: {error}"));
    // Reap through the owner, which revokes the registration first; a direct
    // child.wait() would leave the group registered and block the release.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while owner
        .try_wait(|| child.try_wait())
        .expect("poll owned child")
        .is_none()
    {
        assert!(std::time::Instant::now() < deadline, "child did not exit");
        std::thread::sleep(Duration::from_millis(10));
    }
}
