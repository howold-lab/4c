#[path = "session_node_support/daemon.rs"]
mod session_node_daemon;

#[path = "suite/daemon_self_launch.rs"]
mod daemon_self_launch;

#[path = "suite/kimi_setup.rs"]
mod kimi_setup;

#[cfg(unix)]
#[path = "suite/grok_setup.rs"]
mod grok_setup;

// Uses a /bin/sh stand-in for agy.
#[cfg(unix)]
#[path = "suite/antigravity_setup.rs"]
mod antigravity_setup;

#[cfg(unix)]
#[path = "suite/actor_new_session.rs"]
mod actor_new_session;
#[path = "suite/build_identity.rs"]
mod build_identity;
#[path = "suite/connect.rs"]
mod connect;
#[path = "suite/daemon_diagnostics.rs"]
mod daemon_diagnostics;
#[path = "suite/host_status.rs"]
mod host_status;
#[cfg(target_os = "linux")]
#[path = "suite/inbox_projection.rs"]
mod inbox_projection;
#[cfg(unix)]
#[path = "suite/lan_session_nodes.rs"]
mod lan_session_nodes;
#[cfg(unix)]
#[path = "suite/ledger_search.rs"]
mod ledger_search;
#[cfg(unix)]
#[path = "suite/local_proxy.rs"]
mod local_proxy;
#[cfg(unix)]
#[path = "suite/native_session_resume.rs"]
mod native_session_resume;
#[cfg(target_os = "linux")]
#[path = "suite/native_session_setup.rs"]
mod native_session_setup;
#[path = "suite/scope_paths.rs"]
mod scope_paths;
#[path = "suite/session_node_join.rs"]
mod session_node_join;
#[cfg(unix)]
#[path = "suite/session_node_setup.rs"]
mod session_node_setup;
#[cfg(unix)]
#[path = "suite/session_node_ticket_echo.rs"]
mod session_node_ticket_echo;
#[cfg(unix)]
#[path = "suite/web_restart.rs"]
mod web_restart;

cccc_daemon::session_owner_test_entry!();

/// Tests that run `cccc_daemon::run` in-process share process-global daemon state
/// (session owner and runtime manager). Serialize them within this binary so default
/// `cargo test` parallelism stays race-free.
pub(crate) static DAEMON_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
