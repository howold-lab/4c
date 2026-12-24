mod actor;
mod group;
mod integrations;
mod messaging;
mod sessions;
pub use sessions::{SessionsAction, SessionsArgs};
mod session_nodes;
pub use session_nodes::SessionNodeAction;

pub use actor::{ActorAction, ActorArgs, ActorTarget};
pub use group::{GroupAction, GroupArgs};
pub use integrations::{ImAction, ImArgs, ImSetArgs, PromptArgs};
pub use messaging::{
    CancelReplyArgs, ConnectArgs, DeliverArgs, InboxArgs, InboxSummaryArgs, LedgerAction,
    LedgerArgs, ReplyArgs, SendArgs, TailArgs, TrackedSendArgs,
};

use clap::{Args, Parser, Subcommand, ValueEnum};

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum WebModeArg {
    Normal,
    Exhibit,
}

#[derive(Debug, Args)]
pub struct WebArgs {
    /// Web access mode: normal or exhibit.
    #[arg(long, value_enum)]
    pub mode: Option<WebModeArg>,
    /// Serve a read-only Web UI.
    #[arg(long, conflicts_with = "mode")]
    pub exhibit: bool,
    /// Accepted for legacy CLI compatibility; the native server does not use a source reloader.
    #[arg(long, hide = true)]
    pub reload: bool,
    /// Accepted for legacy CLI compatibility.
    #[arg(long, default_value = "info", hide = true)]
    pub log_level: String,
}

#[derive(Debug, Args)]
pub struct SetupArgs {
    /// Runtime to set up; omit to list each runtime without writing anything.
    #[arg(long)]
    pub runtime: Option<String>,
    /// Project directory whose MCP configuration to prepare.
    #[arg(long, default_value = ".")]
    pub path: String,
    /// Runtime adapter mode: default or acp.
    #[arg(long,default_value="default",value_parser=["default","acp"])]
    pub runtime_mode: String,
    /// Run Antigravity's own terminal sign-in (agy acp --login), the one interactive agy also uses.
    #[arg(long)]
    pub login: bool,
}

#[derive(Debug, Args)]
pub struct UpdateArgs {
    /// Release channel to check or install.
    #[arg(long, value_enum)]
    pub channel: Option<ReleaseChannelArg>,
    /// Check the latest channel release and installation without changing files.
    #[arg(long)]
    pub check: bool,
    /// Show local installation details without requesting release metadata.
    #[arg(long, requires = "check")]
    pub offline: bool,
    /// Internal: print this program's update constants as JSON and exit.
    #[arg(long, hide = true, conflicts_with_all = ["check", "channel", "resume", "recover"])]
    pub self_check: bool,
    /// Internal: exit 0 when an installer may replace the program while no
    /// daemon runs, otherwise print why and exit 1.
    #[arg(long, hide = true, conflicts_with_all = ["check", "channel", "self_check", "resume", "recover"])]
    pub installer_check: bool,
    /// Internal: finish an attended update after the program was replaced.
    #[arg(long, hide = true, value_name = "TRANSACTION", conflicts_with_all = ["check", "channel", "recover"])]
    pub resume: Option<std::path::PathBuf>,
    /// Undo an interrupted attended update and release this home's startup.
    #[arg(long, hide = true, value_name = "TRANSACTION", conflicts_with_all = ["check", "channel"])]
    pub recover: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ReleaseChannelArg {
    Stable,
    Rc,
}

#[derive(Debug, Args)]
pub struct HostStatusArgs {
    /// Print JSON, as it always is when piped.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Also list the custom runtime among the detected runtimes.
    #[arg(long)]
    pub all: bool,
    /// Print the full report as JSON, as it always is when piped.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Parser)]
#[command(
    name = "cccc",
    version = crate::PRODUCT_VERSION,
    about = "Collaborative Code Coordination Center",
    long_about = "Collaborative Code Coordination Center\n\nIn an interactive terminal, cccc starts the daemon and Web UI and opens a terminal\nstatus panel. Quitting it (/quit or Ctrl+C) stops the services it started.\n\ncccc --headless (or cccc web) starts the same services without the panel, for\nservers, containers, service managers and scripts. Without a terminal, cccc\nruns headless automatically."
)]
pub struct Cli {
    /// Web UI host to bind (default: saved Web Access setting, CCCC_WEB_HOST, 127.0.0.1).
    #[arg(long, alias = "web-host", global = true)]
    pub host: Option<String>,
    /// Web UI port (default: saved Web Access setting, CCCC_WEB_PORT, 8848).
    #[arg(long, alias = "web-port", global = true)]
    pub port: Option<u16>,
    /// Start the daemon and Web UI without the terminal panel (same as cccc web).
    #[arg(long)]
    pub headless: bool,
    #[command(subcommand)]
    pub command: Option<CommandKind>,
}

#[derive(Debug, Subcommand)]
pub enum CommandKind {
    /// Create a Group for a project directory, or attach it to a selected Group.
    Attach {
        /// Project directory.
        #[arg(default_value = ".")]
        path: String,
        /// Existing Group to attach to; omit to create a new Group.
        #[arg(long = "group")]
        group_id: Option<String>,
    },
    /// Create, show, start, stop and manage a Group.
    Group(GroupArgs),
    /// List Groups.
    Groups,
    /// Make a Group the active one for later commands.
    Use {
        /// Group ID to make active for later commands.
        group_id: String,
    },
    /// Show the active Group.
    Active,
    /// Add, start, stop and manage agents in a Group.
    Actor(ActorArgs),
    /// Work with user-owned native Codex, Claude, Pi and OpenCode sessions.
    Sessions(SessionsArgs),
    /// Show the session prompt CCCC gives an agent.
    Prompt(PromptArgs),
    /// Manage a Group's IM bridge.
    Im(ImArgs),
    /// Read and consume the next unread Mail batch for an agent.
    Inbox(InboxArgs),
    /// Summarize current awaiting Mail across a Group without consuming it.
    InboxSummary(InboxSummaryArgs),
    /// Read cached same-account and Group connection directories. Does not connect or start agents.
    Connect(ConnectArgs),
    /// Send a message to a Group.
    Send(SendArgs),
    /// Create a task and send one linked delegation message.
    TrackedSend(TrackedSendArgs),
    /// Reply to a message.
    Reply(ReplyArgs),
    /// Promote an existing Mail to Send, or retry a blocked or failed delivery.
    Deliver(DeliverArgs),
    /// Cancel the open reply obligations of a Send + Reply message.
    CancelReply(CancelReplyArgs),
    /// Show recent ledger events of a Group.
    Tail(TailArgs),
    /// Snapshot or compact a Group's ledger.
    Ledger(LedgerArgs),
    /// Start, stop or check the CCCC daemon.
    Daemon {
        #[command(subcommand)]
        action: DaemonAction,
    },
    /// List agent runtimes and prepare optional ones.
    Runtime {
        #[command(subcommand)]
        action: RuntimeAction,
    },
    /// Bind this machine to a CCCC membership account.
    Login,
    /// Remove local membership identity. The next login is a new hostname.
    Logout,
    /// Publish this machine's Web UI through membership Reach (Linux/macOS preview).
    Reach {
        #[command(subcommand)]
        action: ReachAction,
    },
    /// Manage standalone Group connections without an account or exposed Web UI.
    Direct {
        #[command(subcommand)]
        action: DirectAction,
    },
    /// Share a Group with other people's CCCC, or join one with a key.
    Shared {
        #[command(subcommand)]
        action: SharedAction,
    },
    /// Show the version, daemon state, active Group and available runtimes.
    Status,
    /// Check the environment and diagnose problems.
    Doctor(DoctorArgs),
    /// Show available memory, CPU use and disk space as this process sees them.
    HostStatus(HostStatusArgs),
    /// Prepare or report the MCP integration for an agent runtime.
    Setup(SetupArgs),
    /// Update CCCC through the installer that owns this executable.
    #[command(
        after_help = "Checking for updates leaves agents running. Installing an update while the daemon is running stops its agents. To keep agents running on Linux or native arm64 macOS, run these commands in order:\n  cccc daemon stop --keep-agents\n  cccc update\n  cccc daemon start"
    )]
    Update(UpdateArgs),
    /// Print the CCCC version.
    Version,
    /// Print the CCCC_HOME directory in use.
    Home,
    /// Run the MCP server over stdio, for agent integration.
    Mcp {
        /// Bind this stdio port to an opted-in user-owned native session.
        #[arg(long, value_parser = ["codex", "claude", "pi", "opencode"])]
        local_session_runtime: Option<String>,
        #[arg(long, hide = true, requires = "local_session_runtime")]
        local_session_host_pid: Option<u32>,
    },
    /// Start the daemon and Web UI without the terminal status panel (headless).
    Web(WebArgs),
}

#[derive(Debug, Clone, Copy, Subcommand)]
pub enum ReachAction {
    /// Enable membership Reach for this machine.
    On,
    /// Disable membership Reach.
    Off,
    /// Show membership Reach status.
    Status,
    /// Install the optional Reach transport.
    Install,
}

#[derive(Debug, Subcommand)]
pub enum DirectAction {
    /// Show standalone connections for a Group.
    Status {
        /// Target Group ID.
        group_id: String,
    },
    /// Enable an encrypted collaboration listener (does not change Web Access).
    Listen {
        /// Local listener bind address.
        #[arg(long)]
        bind: String,
        /// Address to advertise to the other machine.
        #[arg(long)]
        address: String,
        /// Display name for this listener.
        #[arg(long, default_value = "")]
        name: String,
    },
    /// Stop the standalone collaboration listener.
    Stop,
    /// Create a single-use invitation valid for 30 minutes.
    Invite {
        /// Target Group ID.
        group_id: String,
        /// Create a reusable invitation with no expiry. Each joining Group requires approval.
        #[arg(long)]
        permanent: bool,
    },
    /// Read the invitation from standard input, keeping it out of shell history.
    Join {
        /// Target Group ID.
        group_id: String,
    },
    /// Approve a pending standalone connection.
    Approve {
        /// Target Group ID.
        group_id: String,
        /// Connection or approval ID.
        id: String,
    },
    /// Revoke a standalone invitation or approval.
    Revoke {
        /// Target Group ID.
        group_id: String,
        /// Connection or approval ID.
        id: String,
    },
    /// Remove a standalone Group connection.
    Remove {
        /// Target Group ID.
        group_id: String,
        /// Connection or approval ID.
        id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum SharedAction {
    /// Serve, fetch, or work on a shared Group's LAN project.
    #[cfg(any(target_os = "macos", target_os = "linux", windows))]
    Workspace(crate::lan_workspace::Args),
    /// Keep a folder in step with every member of the Group.
    Folder {
        /// Target Group ID.
        group_id: String,
        /// Sync this folder from now on.
        #[arg(long)]
        path: Option<std::path::PathBuf>,
        /// The agent that works in the folder. Without it, the folder is yours.
        #[arg(long, default_value = "user")]
        agent: String,
        /// Also delete the missing files for everyone, after a large deletion was held.
        #[arg(long, conflicts_with = "path")]
        confirm_deletions: bool,
        /// Let members exchange the folder directly from now on (owner only).
        #[arg(long, conflicts_with_all = ["path", "confirm_deletions"])]
        upgrade: bool,
    },
    /// Show shared Groups, their members and any join in progress.
    Status {
        /// Only this Group.
        group_id: Option<String>,
    },
    /// Share a Group you own so others can join it with a key.
    Share {
        /// Target Group ID.
        group_id: String,
        /// Your name as other members see it (defaults to this computer's name).
        #[arg(long)]
        name: Option<String>,
    },
    /// Create a join key for a Group you own and print it.
    Invite {
        /// Target Group ID.
        group_id: String,
        /// Seconds until expiry. Use 0 for no expiry.
        #[arg(long, default_value_t = 86400)]
        expires_in: i64,
        /// Number of instances this key admits. Use 0 for unlimited.
        #[arg(long, default_value_t = 1)]
        max_uses: u32,
    },
    /// List a Group's join keys, without their secrets.
    Keys {
        /// Target Group ID.
        group_id: String,
    },
    /// Revoke a join key. Members who already joined stay.
    Revoke {
        /// Target Group ID.
        group_id: String,
        /// Key ID from `cccc shared keys`.
        key_id: String,
    },
    /// Join a shared Group: reads the key from standard input, keeping it out of shell history.
    Join {
        /// Your name as other members see it (defaults to this computer's name).
        #[arg(long)]
        name: Option<String>,
        /// Local working directory. With --workspace, main goes into a new project/ here.
        #[arg(long)]
        path: Option<String>,
        /// Wait for admission and fetch main from the owner's LAN workspace.
        #[cfg(any(target_os = "macos", target_os = "linux", windows))]
        #[arg(long, value_name = "OWNER_IP:PORT")]
        workspace: Option<std::net::SocketAddr>,
    },
    /// Stop trying to join a Group.
    CancelJoin {
        /// The Group ID shown by `cccc shared status`.
        group_id: String,
    },
    /// Leave a shared Group you joined. You stop writing at once and keep its history.
    Leave {
        /// Target Group ID.
        group_id: String,
    },
    /// Remove a member from a Group you own. Their history stays.
    Remove {
        /// Target Group ID.
        group_id: String,
        /// The member's handle, as `cccc shared status` lists it.
        handle: String,
    },
    /// Stop sharing. Keep this Group locally and leave other members read-only history.
    #[command(visible_alias = "dissolve")]
    StopSharing {
        /// Target Group ID.
        group_id: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum DaemonAction {
    /// Start the daemon in the background.
    Start,
    /// Stop the daemon. Running agents stop too unless --keep-agents is given.
    Stop {
        /// Keep running agents for a maintenance restart: only the daemon exits, and the
        /// next start reattaches the agents. A daemon that cannot keep them refuses, and
        /// nothing is stopped.
        #[arg(long)]
        keep_agents: bool,
    },
    /// Show whether the daemon is running.
    Status,
    /// Run only the daemon in the foreground (no Web server or terminal panel).
    Run {
        /// Internal: start as the relay of this home's prepared update.
        #[arg(long, hide = true, value_name = "TRANSACTION")]
        update_resume: Option<std::path::PathBuf>,
    },
    /// Internal: hold managed agent sessions independently of the daemon's lifetime.
    #[command(hide = true)]
    SessionOwner {
        #[arg(long)]
        owner_id: String,
    },
    /// Review or resolve specific unconfirmed process-cleanup records.
    ProcessRecovery {
        /// Which process owner produced the evidence.
        #[arg(long, global = true, value_enum, default_value = "daemon")]
        owner: RecoveryOwner,
        /// With `--owner session`: the session owner to review, as named by the error that
        /// stopped CCCC from starting.
        #[arg(long, global = true)]
        owner_id: Option<String>,
        #[command(subcommand)]
        action: RecoveryAction,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum RecoveryOwner {
    Daemon,
    Web,
    /// A session owner that ended without confirming that its agents stopped.
    Session,
}

#[derive(Debug, Subcommand)]
pub enum RecoveryAction {
    /// List redacted pending evidence and its current version.
    List,
    /// Retry cleanup for exactly one reviewed record.
    Retry {
        #[arg(long)]
        id: String,
        #[arg(long)]
        version: String,
    },
    /// Continue despite one reviewed record; old work may still be running.
    Accept {
        #[arg(long)]
        id: String,
        #[arg(long)]
        version: String,
        /// Acknowledge that accepting does not stop or verify the old work.
        #[arg(long, required = true)]
        accept_risk: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum RuntimeAction {
    /// List supported agent runtimes and their availability.
    List {
        /// Also include the custom runtime.
        #[arg(long)]
        all: bool,
    },
    /// Check Hermes setup for CCCC members.
    Hermes {
        #[command(subcommand)]
        action: HermesAction,
    },
    /// Internal: record Antigravity lifecycle hook state from stdin.
    #[command(name = "antigravity-hook", hide = true)]
    AntigravityHook,
    /// Internal: Claude Code status line for a managed member. Records the
    /// subscription limits it reads from stdin and prints a short line.
    #[command(name = "usage-statusline", hide = true)]
    UsageStatusline(UsageStatuslineArgs),
}

#[derive(Debug, Clone, clap::Args)]
pub struct UsageStatuslineArgs {
    /// CCCC home the member belongs to (default: CCCC_HOME).
    #[arg(long)]
    pub home: Option<String>,
    /// Group id (default: CCCC_GROUP_ID).
    #[arg(long)]
    pub group: Option<String>,
    /// Actor id (default: CCCC_ACTOR_ID).
    #[arg(long)]
    pub actor: Option<String>,
    /// The status line command the user configured; its output is shown
    /// instead of CCCC's own line.
    #[arg(long)]
    pub forward: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum HermesAction {
    /// Show the Hermes installation and the profile's cccc MCP entry.
    Status,
    /// Remove the cccc MCP server earlier CCCC versions saved in the Hermes
    /// profile; members get CCCC's server in their own sessions.
    Prepare {
        /// Directory to run Hermes in.
        #[arg(long = "path", default_value = ".")]
        cwd: String,
    },
    /// Explain how to check a Hermes member's CCCC tools.
    #[command(name = "mcp-test")]
    McpTest,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_check_modes_parse_only_supported_flag_combinations() {
        for (flags, expected) in [
            (&["--check"][..], Some((true, false, false))),
            (&["--installer-check"][..], Some((false, false, true))),
            (&["--check", "--offline"][..], Some((true, true, false))),
            (&["--installer-check", "--check"][..], None),
            (&["--installer-check", "--self-check"][..], None),
            (&["--offline"][..], None),
        ] {
            let parsed =
                Cli::try_parse_from(["cccc", "update"].into_iter().chain(flags.iter().copied()));
            if let Some(settings) = expected {
                let Some(CommandKind::Update(args)) = parsed.expect("valid update flags").command
                else {
                    panic!("expected update: {flags:?}")
                };
                assert_eq!(
                    (args.check, args.offline, args.installer_check),
                    settings,
                    "{flags:?}"
                );
                assert!(
                    !args.self_check
                        && args.channel.is_none()
                        && args.resume.is_none()
                        && args.recover.is_none(),
                    "{flags:?}"
                );
            } else {
                assert!(parsed.is_err(), "{flags:?}");
            }
        }
    }

    #[test]
    fn update_help_says_when_agents_stop_and_how_to_keep_them() {
        let error = Cli::try_parse_from(["cccc", "update", "--help"]).expect_err("help exits");
        assert_eq!(error.kind(), clap::error::ErrorKind::DisplayHelp);
        let help = error.to_string();
        let prose = help.split_whitespace().collect::<Vec<_>>().join(" ");
        for sentence in [
            "Update CCCC through the installer that owns this executable",
            "Checking for updates leaves agents running.",
            "Installing an update while the daemon is running stops its agents.",
            "To keep agents running on Linux or native arm64 macOS, run these commands in order:",
        ] {
            assert!(prose.contains(sentence), "missing {sentence:?} in:\n{help}");
        }
        let steps: Vec<&str> = help
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("cccc "))
            .collect();
        assert_eq!(
            steps,
            [
                "cccc daemon stop --keep-agents",
                "cccc update",
                "cccc daemon start"
            ],
            "each step on its own line in:\n{help}"
        );
    }

    #[test]
    fn bare_and_port_option_launch_without_a_subcommand() {
        let bare = Cli::try_parse_from(["cccc"]).expect("bare launch");
        assert!(bare.command.is_none());
        assert!(!bare.headless);
        assert_eq!(bare.port, None);

        let port = Cli::try_parse_from(["cccc", "--port", "0"]).expect("port launch");
        assert!(port.command.is_none());
        assert!(!port.headless);
        assert_eq!(port.port, Some(0));
    }

    #[test]
    fn parses_membership_verbs() {
        assert!(matches!(
            Cli::try_parse_from(["cccc", "login"])
                .expect("login")
                .command,
            Some(CommandKind::Login)
        ));
        assert!(matches!(
            Cli::try_parse_from(["cccc", "logout"])
                .expect("logout")
                .command,
            Some(CommandKind::Logout)
        ));
        assert!(matches!(
            Cli::try_parse_from(["cccc", "reach", "on"])
                .expect("reach on")
                .command,
            Some(CommandKind::Reach {
                action: ReachAction::On
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["cccc", "reach", "status"])
                .expect("reach status")
                .command,
            Some(CommandKind::Reach {
                action: ReachAction::Status
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["cccc", "reach", "install"])
                .expect("reach install")
                .command,
            Some(CommandKind::Reach {
                action: ReachAction::Install
            })
        ));
        assert!(matches!(
            Cli::try_parse_from(["cccc", "runtime", "antigravity-hook"])
                .expect("antigravity hook")
                .command,
            Some(CommandKind::Runtime {
                action: RuntimeAction::AntigravityHook
            })
        ));
    }

    #[test]
    fn parses_exhibit_web_modes() {
        let cli = Cli::try_parse_from(["cccc", "web", "--exhibit"]).expect("exhibit");
        assert!(matches!(
            cli.command,
            Some(CommandKind::Web(WebArgs { exhibit: true, .. }))
        ));

        let cli = Cli::try_parse_from(["cccc", "web", "--mode", "exhibit"]).expect("mode");
        assert!(matches!(
            cli.command,
            Some(CommandKind::Web(WebArgs {
                mode: Some(WebModeArg::Exhibit),
                ..
            }))
        ));
    }

    #[test]
    fn parses_update_check() {
        let cli = Cli::try_parse_from(["cccc", "update", "--check"]).expect("update check");
        assert!(matches!(
            cli.command,
            Some(CommandKind::Update(UpdateArgs {
                check: true,
                channel: None,
                offline: false,
                self_check: false,
                installer_check: false,
                resume: None,
                recover: None,
            }))
        ));
    }

    #[test]
    fn the_installer_check_stands_alone() {
        let cli =
            Cli::try_parse_from(["cccc", "update", "--installer-check"]).expect("installer check");
        assert!(matches!(
            cli.command,
            Some(CommandKind::Update(UpdateArgs {
                installer_check: true,
                check: false,
                self_check: false,
                ..
            }))
        ));
        for other in ["--check", "--self-check"] {
            assert!(
                Cli::try_parse_from(["cccc", "update", "--installer-check", other]).is_err(),
                "{other}"
            );
        }
    }

    #[test]
    fn parses_legacy_prompt_tail_and_runtime_flags() {
        let cli = Cli::try_parse_from(["cccc", "prompt", "--actor-id", "peer"]).expect("prompt");
        assert!(matches!(
            cli.command,
            Some(CommandKind::Prompt(PromptArgs {
                actor_id: Some(ref actor_id),
                ..
            })) if actor_id == "peer"
        ));

        let cli = Cli::try_parse_from(["cccc", "tail", "--lines", "12"]).expect("tail");
        assert!(matches!(
            cli.command,
            Some(CommandKind::Tail(TailArgs { limit: 12, .. }))
        ));

        let cli = Cli::try_parse_from(["cccc", "runtime", "list", "--all"]).expect("runtime list");
        assert!(matches!(
            cli.command,
            Some(CommandKind::Runtime {
                action: RuntimeAction::List { all: true }
            })
        ));
    }

    #[test]
    fn process_recovery_names_a_session_owner_by_id() {
        let cli = Cli::try_parse_from([
            "cccc",
            "daemon",
            "process-recovery",
            "--owner",
            "session",
            "--owner-id",
            "597d730d8e974b2eb9d7b670f994d0a1",
            "list",
        ])
        .expect("session owner review");
        let Some(CommandKind::Daemon {
            action:
                DaemonAction::ProcessRecovery {
                    owner,
                    owner_id,
                    action,
                },
        }) = cli.command
        else {
            panic!("expected process recovery");
        };
        assert!(matches!(owner, RecoveryOwner::Session));
        assert_eq!(
            owner_id.as_deref(),
            Some("597d730d8e974b2eb9d7b670f994d0a1")
        );
        assert!(matches!(action, RecoveryAction::List));

        // The existing owners keep their default and need no id.
        let cli = Cli::try_parse_from(["cccc", "daemon", "process-recovery", "list"])
            .expect("daemon owner review");
        assert!(matches!(
            cli.command,
            Some(CommandKind::Daemon {
                action: DaemonAction::ProcessRecovery {
                    owner: RecoveryOwner::Daemon,
                    owner_id: None,
                    ..
                },
            })
        ));
    }
}
