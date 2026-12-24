#[path = "support/workspace_fixture.rs"]
mod workspace_fixture;

#[path = "suite/access_tokens.rs"]
mod access_tokens;
#[path = "suite/automation.rs"]
mod automation;
#[path = "suite/group_copy.rs"]
mod group_copy;
#[path = "suite/inbox_legacy_cursor.rs"]
mod inbox_legacy_cursor;
#[path = "suite/kernel.rs"]
mod kernel;
#[path = "suite/nomcp.rs"]
mod nomcp;
#[path = "suite/presentation.rs"]
mod presentation;

#[path = "suite/build_info.rs"]
mod build_info;
#[path = "suite/context_storage.rs"]
mod context_storage;
#[path = "suite/group_copy_rollback.rs"]
mod group_copy_rollback;
#[path = "suite/inbox_projection.rs"]
mod inbox_projection;
#[path = "suite/ledger_rotation.rs"]
mod ledger_rotation;
#[path = "suite/task_revision.rs"]
mod task_revision;
#[path = "suite/workspace.rs"]
mod workspace;
#[path = "suite/workspace_changes.rs"]
mod workspace_changes;
#[path = "suite/workspace_git_pipes.rs"]
mod workspace_git_pipes;
#[path = "suite/workspace_listing.rs"]
mod workspace_listing;
#[path = "suite/workspace_mutations.rs"]
mod workspace_mutations;
#[cfg(unix)]
#[path = "suite/workspace_write_boundary.rs"]
mod workspace_write_boundary;
