#[path = "suite/auth_support.rs"]
mod auth_support;
#[cfg(unix)]
#[path = "support/terminal_ws.rs"]
mod terminal_ws_support;
mod workspace_support;

#[cfg(unix)]
#[path = "suite/assistant_documents.rs"]
mod assistant_documents;
#[cfg(unix)]
#[path = "suite/assistant_recording_lease.rs"]
mod assistant_recording_lease;
#[cfg(unix)]
#[path = "suite/assistant_transcript_segment.rs"]
mod assistant_transcript_segment;
#[path = "suite/assistant_transcription.rs"]
mod assistant_transcription;
#[path = "suite/assistant_voice_session.rs"]
mod assistant_voice_session;
#[path = "suite/assistant_voice_ws_revision.rs"]
mod assistant_voice_ws_revision;
#[path = "suite/assistant_voice_ws_success.rs"]
mod assistant_voice_ws_success;
#[path = "suite/auth.rs"]
mod auth;
#[cfg(unix)]
#[path = "suite/blob_range.rs"]
mod blob_range;
#[cfg(unix)]
#[path = "suite/branding.rs"]
mod branding;
#[path = "suite/build_identity.rs"]
mod build_identity;
#[cfg(unix)]
#[path = "suite/connect_catalog.rs"]
mod connect_catalog;
#[path = "suite/connect_frames.rs"]
mod connect_frames;
#[path = "suite/context_status.rs"]
mod context_status;
#[path = "suite/cors.rs"]
mod cors;
#[path = "suite/filesystem.rs"]
mod filesystem;
#[path = "suite/filesystem_create.rs"]
mod filesystem_create;
#[path = "suite/group_copy.rs"]
mod group_copy;
#[cfg(unix)]
#[path = "suite/group_creation_flow.rs"]
mod group_creation_flow;
#[cfg(unix)]
#[path = "suite/group_foreman.rs"]
mod group_foreman;
#[path = "suite/group_prompts.rs"]
mod group_prompts;
#[cfg(unix)]
#[path = "suite/group_scope_attachment.rs"]
mod group_scope_attachment;
#[cfg(unix)]
#[path = "suite/group_workspace.rs"]
mod group_workspace;
#[path = "suite/group_workspace_content.rs"]
mod group_workspace_content;
#[path = "suite/health.rs"]
mod health;
#[cfg(unix)]
#[path = "suite/help_notify.rs"]
mod help_notify;
#[path = "suite/im_revoke.rs"]
mod im_revoke;
#[path = "suite/message_pins.rs"]
mod message_pins;
#[cfg(unix)]
#[path = "suite/messaging_cross_group_json_limit.rs"]
mod messaging_cross_group_json_limit;
#[cfg(unix)]
#[path = "suite/messaging_cross_group_upload.rs"]
mod messaging_cross_group_upload;
#[cfg(unix)]
#[path = "suite/messaging_identity.rs"]
mod messaging_identity;
#[cfg(unix)]
#[path = "suite/messaging_json_limit.rs"]
mod messaging_json_limit;
#[cfg(unix)]
#[path = "suite/messaging_upload.rs"]
mod messaging_upload;
#[path = "suite/nomcp.rs"]
mod nomcp;
#[path = "suite/parity_effects.rs"]
mod parity_effects;
#[cfg(unix)]
#[path = "suite/parity_inputs.rs"]
mod parity_inputs;
#[cfg(unix)]
#[path = "suite/parity_query_semantics.rs"]
mod parity_query_semantics;
#[cfg(unix)]
#[path = "suite/parity_transactions.rs"]
mod parity_transactions;
#[cfg(unix)]
#[path = "suite/presentation.rs"]
mod presentation;
#[path = "suite/quick_reply_templates.rs"]
mod quick_reply_templates;
#[path = "suite/readonly.rs"]
mod readonly;
#[path = "suite/realtime_ws.rs"]
mod realtime_ws;
#[cfg(unix)]
#[path = "suite/remote_access_apply.rs"]
mod remote_access_apply;
#[path = "suite/runtimes.rs"]
mod runtimes;
#[path = "suite/source_controls.rs"]
mod source_controls;
#[path = "suite/supervised_proxy.rs"]
mod supervised_proxy;
#[cfg(unix)]
#[path = "suite/terminal_ws.rs"]
mod terminal_ws;
#[cfg(unix)]
#[path = "suite/terminal_ws_snapshot.rs"]
mod terminal_ws_snapshot;
#[path = "suite/upload_limits.rs"]
mod upload_limits;
#[path = "suite/voice_document_delete_route.rs"]
mod voice_document_delete_route;
#[path = "suite/voice_external_settings.rs"]
mod voice_external_settings;
#[path = "suite/voice_external_ws.rs"]
mod voice_external_ws;
#[path = "suite/web_model_connector_session.rs"]
mod web_model_connector_session;
#[path = "suite/web_runtime_proof.rs"]
mod web_runtime_proof;
#[path = "suite/web_session_visibility.rs"]
mod web_session_visibility;
#[path = "suite/workspace_entries.rs"]
mod workspace_entries;
#[cfg(unix)]
#[path = "suite/workspace_link_downloads.rs"]
mod workspace_link_downloads;

cccc_daemon::session_owner_test_entry!();

/// Tests that run `cccc_daemon::run` in-process share process-global daemon state
/// (session owner and runtime manager). Serialize them within this binary so default
/// `cargo test` parallelism stays race-free.
pub(crate) static DAEMON_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
