use super::workspace_fixture;
use cccc_core::workspace::write_file;
use std::os::unix::fs::symlink;
use workspace_fixture::fixture;

#[test]
fn fifo_is_rejected_without_blocking() {
    use std::process::Command;
    use std::time::{Duration, Instant};
    const CHILD: &str = "CCCC_TEST_FIFO_WRITE_CHILD";
    if std::env::var_os(CHILD).is_some() {
        let f = fixture();
        let fifo = f.repo.join("pipe");
        assert!(
            Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .expect("create FIFO")
                .success()
        );
        assert!(write_file(&f.group, "pipe", "replacement", "").is_err());
        symlink("pipe", f.repo.join("pipe-link")).expect("create FIFO symlink");
        assert!(write_file(&f.group, "pipe-link", "replacement", "").is_err());
        return;
    }
    let mut child = Command::new(std::env::current_exe().expect("locate test binary"))
        .args([
            "--exact",
            "workspace_write_boundary::fifo_is_rejected_without_blocking",
        ])
        .env(CHILD, "1")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn isolated FIFO test");
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = child.try_wait().expect("poll FIFO test") {
            let output = child.wait_with_output().expect("read FIFO test output");
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                status.success() && stdout.contains("1 passed"),
                "FIFO child did not pass: {status}\n{stdout}"
            );
            break;
        }
        if Instant::now() >= deadline {
            child.kill().expect("kill blocked FIFO test");
            child.wait().expect("reap blocked FIFO test");
            panic!("write_file blocked reading a FIFO");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
