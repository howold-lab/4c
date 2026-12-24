#[path = "suite/automation_access.rs"]
mod automation_access;
#[path = "suite/build_identity.rs"]
mod build_identity;
#[path = "suite/catalog.rs"]
mod catalog;
#[cfg(unix)]
#[path = "suite/code_mode_lifecycle.rs"]
mod code_mode_lifecycle;
#[path = "suite/context_workflow.rs"]
mod context_workflow;
#[path = "suite/default_actions.rs"]
mod default_actions;
#[path = "suite/image_read.rs"]
mod image_read;
#[path = "suite/inbox_read.rs"]
mod inbox_read;
#[path = "suite/remote_native_authorization.rs"]
mod remote_native_authorization;
#[path = "suite/reply_question.rs"]
mod reply_question;

cccc_daemon::session_owner_test_entry!();

/// Tests that run `cccc_daemon::run` in-process share process-global daemon state
/// (session owner and runtime manager). Serialize them within this binary so default
/// `cargo test` parallelism stays race-free.
pub(crate) static DAEMON_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
