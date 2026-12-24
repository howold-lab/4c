//! Tests that run a whole daemon in this process. The daemon keeps process-wide state
//! (session owner and runtime manager), so these stay out of `integration` and take turns.

#[cfg(unix)]
#[path = "suite/actor_auto_wake.rs"]
mod actor_auto_wake;
#[path = "suite/daemon_cancellation.rs"]
mod daemon_cancellation;
#[path = "suite/message_pins.rs"]
mod message_pins;
#[path = "suite/owned_process_guard_release.rs"]
mod owned_process_guard_release;
#[path = "suite/tracker_import.rs"]
mod tracker_import;
#[path = "suite/voice_transcript_revisions.rs"]
mod voice_transcript_revisions;

cccc_daemon::session_owner_test_entry!();

static DAEMON_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
