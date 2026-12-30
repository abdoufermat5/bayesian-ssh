//! The `bssh <command>` subcommand tree.

mod args_core;
mod args_ops;
mod help;

pub use args_core::{AddArgs, ConfigArgs, ConnectArgs, EditArgs};
pub use args_ops::{
    CloseArgs, DiagnoseArgs, DownloadArgs, ExecArgs, ExportArgs, ForwardArgs, HistoryArgs,
    ImportArgs, PingArgs, ProxyArgs, ReplayArgs, UploadArgs,
};

use super::alias::AliasSubcommand;
use super::credentials::CredentialsCommands;
use super::env::EnvCommands;
use super::key::KeyCommands;
use super::org::OrgCommands;
use super::schedule::ScheduleCommands;
use super::snippet::SnippetCommands;
use super::source::SourceCommands;
use super::teams::TeamsCommands;
use super::tunnel::TunnelCommands;
use super::workspace::WorkspaceCommands;
use crate::cli::commands::mux::MuxCommands;
use crate::cli::parser_ai::AiCommands;
use clap::Subcommand;

/// Flags for `bssh update`.
#[derive(Debug, Clone, clap::Args)]
pub struct UpdateArgs {
    /// Check for updates without installing
    #[arg(long)]
    pub check: bool,
    /// Emit JSON output (for --check)
    #[arg(long)]
    pub json: bool,
    /// Include pre-release/RC versions
    #[arg(long)]
    pub prerelease: bool,
    /// Target a specific release tag (e.g. v3.0.0)
    #[arg(long, value_name = "TAG")]
    pub version: Option<String>,
    /// Skip interactive confirmation
    #[arg(short = 'y', long)]
    pub yes: bool,
    /// Reinstall even if already on the target version
    #[arg(long)]
    pub force: bool,
    /// Skip updating bayesian-ssh-gpui when replacing standalone binaries
    #[arg(long)]
    pub no_gui: bool,
    /// Fail closed if cosign is missing or signature verification fails
    #[arg(long)]
    pub require_signature: bool,
    /// Silent background cache refresh (always exits 0 on network errors)
    #[arg(long, hide = true)]
    pub check_background: bool,
}

#[derive(Subcommand)]
pub enum Commands {
    /// Connect to a saved server (supports fuzzy name matching)
    #[command(display_order = 101, long_about = help::CONNECT_LONG_ABOUT)]
    Connect(ConnectArgs),

    /// Save a new SSH connection
    #[command(display_order = 104, long_about = help::ADD_LONG_ABOUT)]
    Add(AddArgs),

    /// List saved connections (filterable by tag or recency)
    #[command(display_order = 102, long_about = help::LIST_LONG_ABOUT)]
    List {
        /// Show only connections with this tag
        #[arg(short = 't', long, value_name = "TAG")]
        tag: Option<String>,
        /// Show only recently used connections
        #[arg(short = 'r', long)]
        recent: bool,
        /// Show full connection details (host, port, bastion, auth)
        #[arg(short = 'd', long)]
        detailed: bool,
    },

    /// Remove a saved connection (single or bulk by tag)
    #[command(display_order = 106)]
    Remove {
        /// Connection name, alias, or ID to delete
        target: Option<String>,
        /// Remove connections matching this tag
        #[arg(short = 't', long, value_name = "TAG")]
        tag: Option<String>,
        /// Skip the confirmation prompt
        #[arg(short = 'f', long)]
        force: bool,
    },

    /// Show full details of a saved connection
    #[command(display_order = 103)]
    Show {
        /// Connection name, alias, or ID
        target: String,
    },

    /// Accept the route changes a team sync made to a connection
    #[command(display_order = 110, long_about = help::CONFIRM_LONG_ABOUT)]
    Confirm {
        /// Connection name, alias, or ID with a pending change
        target: String,
    },

    /// Edit one or more settings of an existing connection
    #[command(display_order = 105, long_about = help::EDIT_LONG_ABOUT)]
    Edit(EditArgs),

    /// View or update global application settings
    #[command(display_order = 605, long_about = help::CONFIG_LONG_ABOUT)]
    Config(ConfigArgs),

    /// Show usage statistics (total connections, sessions, top hosts)
    #[command(display_order = 303)]
    Stats,

    /// Audit security configuration, host keys, key permissions, and connection health
    #[command(display_order = 603)]
    Audit {
        /// Automatically repair overly permissive file and directory permissions
        #[arg(short = 'f', long)]
        fix: bool,
        /// Probe saved SSH hosts for post-quantum key exchange (ML-KEM / sntrup761) readiness
        #[arg(long)]
        pqc: bool,
        /// Per-host probe timeout in seconds for --pqc
        #[arg(long, default_value_t = 5, value_name = "SECS", value_parser = clap::value_parser!(u64).range(1..=600))]
        timeout: u64,
        /// Emit the --pqc report as JSON
        #[arg(long, requires = "pqc")]
        json: bool,
    },

    /// Manage SSH keys (list, generate, copy public keys to remote servers)
    #[command(display_order = 604)]
    Key {
        #[command(subcommand)]
        command: KeyCommands,
    },

    /// Export connections to a file or stdout
    #[command(display_order = 403, long_about = help::EXPORT_LONG_ABOUT)]
    Export(ExportArgs),

    /// Backup the connection database to a file
    #[command(display_order = 404)]
    Backup {
        /// Destination path (default: ENV_DIR/backups/backup-TIMESTAMP.db); must not already exist
        #[arg(short = 'o', long, value_name = "FILE")]
        output: Option<String>,
    },

    /// Diagnose local bssh configuration, database, and SSH prerequisites
    #[command(display_order = 602, long_about = help::DOCTOR_LONG_ABOUT)]
    Doctor,

    /// Restore the connection database from a previous backup
    #[command(display_order = 405)]
    Restore {
        /// Path to the backup file to restore
        file: String,
        /// Skip the confirmation prompt
        #[arg(short = 'f', long)]
        force: bool,
    },

    /// Clone an existing connection under a new name
    #[command(display_order = 107, long_about = help::DUPLICATE_LONG_ABOUT)]
    Duplicate {
        /// Name of the connection to copy
        source: String,
        /// Name for the new connection
        new_name: String,
    },

    /// Test SSH reachability of a saved connection (single or multi-host)
    #[command(display_order = 601, long_about = help::PING_LONG_ABOUT)]
    Ping(PingArgs),

    /// List tag groups, or show connections in a specific group
    #[command(display_order = 109)]
    Groups {
        /// Tag name to filter by (omit to list all groups)
        group_name: Option<String>,
    },

    /// Import SSH hosts from an OpenSSH config file or encrypted JSON backup
    #[command(display_order = 402, long_about = help::IMPORT_LONG_ABOUT)]
    Import(ImportArgs),

    /// Manage inventory sources (add, list, sync, remove)
    #[command(display_order = 401, long_about = help::SOURCE_LONG_ABOUT)]
    Source {
        #[command(subcommand)]
        command: SourceCommands,
    },

    /// Share connections with your team through an end-to-end encrypted vault
    #[command(
        display_order = 501,
        long_about = help::TEAMS_LONG_ABOUT,
        after_help = help::TEAMS_AFTER_HELP,
    )]
    Teams {
        #[command(subcommand)]
        command: TeamsCommands,
    },

    /// Manage organizations: owners, teams, billing
    #[command(
        display_order = 502,
        long_about = help::ORG_LONG_ABOUT,
        after_help = help::ORG_AFTER_HELP,
    )]
    Org {
        #[command(subcommand)]
        command: OrgCommands,
    },

    /// Let AI agents operate servers safely (MCP proxy with policy, approvals and audit)
    #[command(
        display_order = 503,
        long_about = help::AI_LONG_ABOUT,
        after_help = help::AI_AFTER_HELP,
    )]
    Ai {
        #[command(subcommand)]
        command: AiCommands,
    },

    /// Manage multi-environment profiles (separate connection databases)
    #[command(display_order = 606)]
    Env {
        #[command(subcommand)]
        command: EnvCommands,
    },

    /// Manage saved Desktop Console workspace layouts (list, remove)
    #[command(display_order = 609, long_about = help::WORKSPACE_LONG_ABOUT)]
    Workspace {
        #[command(subcommand)]
        command: WorkspaceCommands,
    },

    /// Generate shell completion script for bash, zsh, fish, or powershell
    #[command(display_order = 608, long_about = help::COMPLETIONS_LONG_ABOUT)]
    Completions {
        /// Target shell
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },

    /// Manage stored SSH passwords for saved connections
    #[command(display_order = 412, long_about = help::CREDENTIALS_LONG_ABOUT)]
    Credentials {
        #[command(subcommand)]
        command: CredentialsCommands,
    },

    /// Internal: OpenSSH askpass bridge (reads stored credential for bssh)
    #[command(name = "__askpass", hide = true)]
    Askpass {
        /// Prompt supplied by ssh/scp/sftp
        #[arg(allow_hyphen_values = true)]
        prompt: Option<String>,
    },

    /// Internal: emit dynamic Bayesian-ranked completion candidates
    #[command(name = "_complete", hide = true)]
    Complete {
        /// Candidate kind: hosts, tags, envs
        kind: String,
        /// Optional prefix typed so far
        prefix: Option<String>,
        /// Include tab-separated descriptions (for zsh/fish)
        #[arg(long)]
        describe: bool,
    },

    /// Show past SSH session history (timestamps, durations, exit codes)
    #[command(display_order = 301, long_about = help::HISTORY_LONG_ABOUT)]
    History(HistoryArgs),

    /// Replay a recorded SSH session in the terminal
    #[command(display_order = 302, long_about = help::REPLAY_LONG_ABOUT)]
    Replay(ReplayArgs),

    /// Launch the native GPUI desktop workstation (runs detached in the background)
    #[command(display_order = 607, alias = "gui", long_about = help::DESKTOP_LONG_ABOUT)]
    Desktop,

    /// Run a command on remote host(s) and print output locally
    #[command(display_order = 201, alias = "run", long_about = help::EXEC_LONG_ABOUT)]
    Exec(ExecArgs),

    /// Upload a file or directory to one or many remote hosts in parallel
    #[command(
        display_order = 202,
        override_usage = "bssh upload [OPTIONS] [TARGETS] <LOCAL> <REMOTE>",
        long_about = help::UPLOAD_LONG_ABOUT,
    )]
    Upload(UploadArgs),

    /// Download a file or directory from a remote host (SFTP or SCP fallback)
    #[command(display_order = 203, long_about = help::DOWNLOAD_LONG_ABOUT)]
    Download(DownloadArgs),

    /// Forward a local (-L) or remote (-R) port through an SSH tunnel
    #[command(display_order = 204, long_about = help::FORWARD_LONG_ABOUT)]
    Forward(ForwardArgs),

    /// Manage saved SSH tunnels (add, list, up, remove)
    #[command(display_order = 205, long_about = help::TUNNEL_LONG_ABOUT)]
    Tunnel {
        #[command(subcommand)]
        command: TunnelCommands,
    },

    /// Start a SOCKS5 dynamic proxy through an SSH connection
    #[command(display_order = 205, alias = "socks", long_about = help::PROXY_LONG_ABOUT)]
    Proxy(ProxyArgs),

    /// Create, remove, or list short aliases for connections
    #[command(display_order = 108, long_about = help::ALIAS_LONG_ABOUT)]
    Alias {
        #[command(subcommand)]
        action: AliasSubcommand,
    },

    /// Close active SSH sessions or clean up stale ones
    #[command(display_order = 206, alias = "kill", long_about = help::CLOSE_LONG_ABOUT)]
    Close(CloseArgs),

    /// Manage and run reusable parameterized snippets and runbooks
    #[command(display_order = 207, long_about = help::SNIPPET_LONG_ABOUT)]
    Snippet {
        #[command(subcommand)]
        command: SnippetCommands,
    },

    /// Schedule recurring or one-shot jobs (cron, presets, sync, backups, audits)
    #[command(display_order = 209)]
    Schedule {
        #[command(subcommand)]
        command: ScheduleCommands,
    },

    /// Explain the predictive ranking score of a connection in the current context
    #[command(display_order = 304, long_about = help::WHY_LONG_ABOUT)]
    Why {
        /// Connection name, alias, or ID
        target: String,
    },

    /// Diagnose a failed command offline with automatic secret redaction
    #[command(display_order = 305, long_about = help::DIAGNOSE_LONG_ABOUT)]
    Diagnose(DiagnoseArgs),

    /// Remote session multiplexer helpers (probe snippet and safe attach commands)
    #[command(display_order = 208, long_about = help::MUX_LONG_ABOUT)]
    Mux {
        #[command(subcommand)]
        command: MuxCommands,
    },

    /// Check for and install Bayesian SSH updates
    #[command(display_order = 610)]
    Update(UpdateArgs),

    /// Show version, platform, install method, and project links
    #[command(display_order = 611)]
    About {
        /// Emit application metadata as JSON
        #[arg(long)]
        json: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::args_ops::parse_octal;

    #[test]
    fn parse_octal_bounds() {
        assert_eq!(parse_octal("0o644"), Ok(0o644));
        assert_eq!(parse_octal("755"), Ok(0o755));
        assert_eq!(parse_octal("0o7777"), Ok(0o7777));
        assert!(parse_octal("0o10000").is_err());
        assert!(parse_octal("0o").is_err());
        assert!(parse_octal("9").is_err());
    }
}
