//! The `bssh <command>` subcommand tree.

mod help;

use super::alias::AliasSubcommand;
use super::credentials::CredentialsCommands;
use super::env::EnvCommands;
use super::key::KeyCommands;
use super::org::OrgCommands;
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
    Connect {
        /// Connection name, alias, or hostname (fuzzy-matched)
        target: String,
        /// Override the SSH username for this session
        #[arg(short = 'u', long, value_name = "USER")]
        user: Option<String>,
        /// Override the stored SSH port for this session
        #[arg(short = 'p', long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
        port: Option<u16>,
        /// Force Kerberos auth on or off for this session
        #[arg(short = 'k', long, value_name = "BOOL")]
        kerberos: Option<bool>,
        /// Route through this bastion/jump host
        #[arg(short = 'b', long, value_name = "HOST")]
        bastion: Option<String>,
        /// Bypass any configured bastion and connect directly
        #[arg(long)]
        no_bastion: bool,
        /// Username for the bastion host
        #[arg(short = 'B', long, value_name = "USER")]
        bastion_user: Option<String>,
        /// Path to an SSH private key to use
        #[arg(short = 'i', long, value_name = "FILE")]
        key: Option<String>,
        /// Record this session's output (overrides config)
        #[arg(long, conflicts_with = "no_record")]
        record: bool,
        /// Do not record this session's output (overrides config)
        #[arg(long, conflicts_with = "record")]
        no_record: bool,
        /// Open an out-of-band, container, pod, or SSM console session instead of SSH
        #[arg(long)]
        console: bool,
    },

    /// Save a new SSH connection
    #[command(display_order = 104, long_about = help::ADD_LONG_ABOUT)]
    Add {
        /// Friendly name for this connection (must be unique)
        name: String,
        /// Server hostname or IP address
        host: String,
        /// SSH username (falls back to config default or $USER)
        #[arg(short = 'u', long, value_name = "USER")]
        user: Option<String>,
        /// SSH port (default: the configured default port, usually 22)
        #[arg(short = 'p', long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
        port: Option<u16>,
        /// Enable Kerberos (GSSAPI) authentication
        #[arg(short = 'k', long, value_name = "BOOL")]
        kerberos: Option<bool>,
        /// Bastion/jump host to route through
        #[arg(short = 'b', long, value_name = "HOST")]
        bastion: Option<String>,
        /// Mark as direct connection (ignore default bastion)
        #[arg(long)]
        no_bastion: bool,
        /// Username for the bastion host
        #[arg(short = 'B', long, value_name = "USER")]
        bastion_user: Option<String>,
        /// Path to an SSH private key
        #[arg(short = 'i', long, value_name = "FILE")]
        key: Option<String>,
        /// Forward your ssh-agent to the server (ssh -A). Off by default
        #[arg(long, conflicts_with = "no_forward_agent")]
        forward_agent: bool,
        /// Explicitly do not forward your ssh-agent (the default)
        #[arg(long, conflicts_with = "forward_agent")]
        no_forward_agent: bool,
        /// Tags for grouping and filtering (repeatable or comma-separated)
        #[arg(short = 't', long, value_name = "TAG", value_delimiter = ',')]
        tags: Vec<String>,
    },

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
    Edit {
        /// Connection name, alias, or ID to edit
        target: String,
        /// Rename the connection
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
        /// Change the hostname or IP
        #[arg(long, value_name = "HOST")]
        host: Option<String>,
        /// Change the SSH username
        #[arg(long, value_name = "USER")]
        user: Option<String>,
        /// Change the SSH port
        #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
        port: Option<u16>,
        /// Enable or disable Kerberos authentication
        #[arg(long, value_name = "BOOL")]
        kerberos: Option<bool>,
        /// Set or change the bastion host
        #[arg(long, value_name = "HOST")]
        bastion: Option<String>,
        /// Remove the bastion (switch to direct connection)
        #[arg(long)]
        no_bastion: bool,
        /// Change the bastion username
        #[arg(long, value_name = "USER")]
        bastion_user: Option<String>,
        /// Set or change the SSH private key path
        #[arg(long, value_name = "FILE")]
        key: Option<String>,
        /// Forward your ssh-agent to the server (ssh -A)
        #[arg(long, conflicts_with = "no_forward_agent")]
        forward_agent: bool,
        /// Stop forwarding your ssh-agent
        #[arg(long, conflicts_with = "forward_agent")]
        no_forward_agent: bool,
        /// Add tags (repeatable or comma-separated)
        #[arg(long, value_name = "TAG", value_delimiter = ',')]
        add_tags: Vec<String>,
        /// Remove tags (repeatable or comma-separated)
        #[arg(long, value_name = "TAG", value_delimiter = ',')]
        remove_tags: Vec<String>,
        /// Override whether to jump through the hypervisor host when connecting
        #[arg(long, value_name = "BOOL")]
        jump_via_hypervisor: Option<bool>,
        /// Clear all local override markers so future inventory syncs can update fields again
        #[arg(long)]
        reset_overrides: bool,
    },

    /// View or update global application settings
    #[command(display_order = 605, long_about = help::CONFIG_LONG_ABOUT)]
    Config {
        /// Default SSH username for new connections
        #[arg(long, value_name = "USER")]
        default_user: Option<String>,
        /// Default bastion host applied to new connections
        #[arg(long, value_name = "HOST")]
        default_bastion: Option<String>,
        /// Default username for the bastion host
        #[arg(long, value_name = "USER")]
        default_bastion_user: Option<String>,
        /// Default SSH port for new connections
        #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
        default_port: Option<u16>,
        /// Enable Kerberos authentication by default for new connections
        #[arg(long, value_name = "BOOL")]
        use_kerberos: Option<bool>,
        /// Application log level (trace, debug, info, warn, error, off)
        #[arg(long, value_parser = ["trace", "debug", "info", "warn", "error", "off"], value_name = "LEVEL")]
        log_level: Option<String>,
        /// Remove the default bastion so new connections are direct
        #[arg(long)]
        clear_bastion: bool,
        /// Connection search algorithm: "bayesian" (usage-ranked) or "fuzzy" (substring)
        #[arg(long, value_parser = ["bayesian", "fuzzy"], value_name = "MODE")]
        search_mode: Option<String>,
        /// Host-key verification: "strict", "accept-new" (pin first-seen) or "off"
        /// ("yes"/"no" are accepted as aliases of strict/off)
        #[arg(long, value_name = "POLICY")]
        strict_host_key_checking: Option<String>,
        /// Enable or disable session output recording ("on" or "off")
        #[arg(long, value_parser = ["on", "off"], value_name = "STATE")]
        recording: Option<String>,
        /// Record only connections carrying these comma-separated tags (empty string clears)
        #[arg(long, value_name = "TAGS")]
        recording_tags: Option<String>,
        /// Enable or disable context-aware predictive ranking ("on" or "off")
        #[arg(long, value_parser = ["on", "off"], value_name = "STATE")]
        prediction: Option<String>,
        /// Enable or disable capturing working directory and git root ("on" or "off")
        #[arg(long, value_parser = ["on", "off"], value_name = "STATE")]
        capture_cwd: Option<String>,
        /// Enable or disable passive 24h update checks (true/false)
        #[arg(long, value_name = "BOOL")]
        update_auto_check: Option<bool>,
        /// Release channel for updates: "stable" or "prerelease"
        #[arg(long, value_parser = ["stable", "prerelease"], value_name = "CHANNEL")]
        update_channel: Option<String>,
    },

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
        #[arg(long)]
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
    Export {
        /// Output format: json, toml, or ssh-config
        #[arg(long, value_name = "FMT")]
        format: Option<String>,
        /// Write output to this file instead of stdout
        #[arg(short = 'o', long, value_name = "FILE")]
        output: Option<String>,
        /// Export only connections matching this tag
        #[arg(short = 't', long, value_name = "TAG")]
        tag: Option<String>,
        /// Encrypt export payload with a secret passphrase
        #[arg(short = 'p', long, value_name = "PASSPHRASE")]
        passphrase: Option<String>,
    },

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
    Ping {
        /// Connection name, alias, or hostname
        target: Option<String>,
        /// Ping all saved connections in parallel
        #[arg(short = 'a', long)]
        all: bool,
        /// Ping connections matching this tag
        #[arg(short = 'g', long, value_name = "TAG")]
        tag: Option<String>,
        /// Connection timeout in seconds (default: 5)
        #[arg(short = 't', long, value_name = "SECS", value_parser = clap::value_parser!(u64).range(1..=600))]
        timeout: Option<u64>,
    },

    /// List tag groups, or show connections in a specific group
    #[command(display_order = 109)]
    Groups {
        /// Tag name to filter by (omit to list all groups)
        group_name: Option<String>,
    },

    /// Import SSH hosts from an OpenSSH config file or encrypted JSON backup
    #[command(display_order = 402, long_about = help::IMPORT_LONG_ABOUT)]
    Import {
        /// Path to the SSH config file or backup file (default: ~/.ssh/config)
        #[arg(short = 'f', long, value_name = "FILE")]
        file: Option<String>,
        /// Import all hosts as direct connections (ignore ProxyJump)
        #[arg(long)]
        no_bastion: bool,
        /// Passphrase to decrypt encrypted backup file
        #[arg(short = 'p', long, value_name = "PASSPHRASE")]
        passphrase: Option<String>,
    },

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
    History {
        /// Show only sessions for this connection name
        #[arg(short = 'c', long, value_name = "NAME")]
        connection: Option<String>,
        /// Maximum number of entries to display
        #[arg(short = 'n', long, default_value = "20", value_name = "COUNT")]
        limit: usize,
        /// Limit to sessions from the last N days
        #[arg(short = 'D', long, value_name = "DAYS")]
        days: Option<u32>,
        /// Show only sessions that exited with an error
        #[arg(short = 'f', long)]
        failed: bool,
        /// Search recorded session output for a text phrase
        #[arg(short = 'g', long, value_name = "TEXT")]
        grep: Option<String>,
    },

    /// Replay a recorded SSH session in the terminal
    #[command(display_order = 302, long_about = help::REPLAY_LONG_ABOUT)]
    Replay {
        /// Session ID or unique prefix (at least 6 characters)
        session: String,
        /// Playback speed multiplier
        #[arg(short = 's', long, default_value_t = 1.0, value_name = "FACTOR")]
        speed: f64,
        /// Cap idle pauses to at most this many seconds
        #[arg(long, default_value_t = 2.0, value_name = "SECONDS")]
        idle_cap: f64,
        /// Synthesize a redacted Markdown runbook from the recording instead of playing it back
        #[arg(long)]
        runbook: bool,
        /// Write the synthesized runbook Markdown to this file (requires --runbook)
        #[arg(short = 'o', long, value_name = "PATH", requires = "runbook")]
        out: Option<std::path::PathBuf>,
    },

    /// Launch the native GPUI desktop workstation (runs detached in the background)
    #[command(display_order = 607, alias = "gui", long_about = help::DESKTOP_LONG_ABOUT)]
    Desktop,

    /// Run a command on remote host(s) and print output locally
    #[command(display_order = 201, alias = "run", long_about = help::EXEC_LONG_ABOUT)]
    Exec {
        /// Connection name, alias, or hostname
        target: Option<String>,
        /// Run command on all saved connections in parallel
        #[arg(short = 'a', long)]
        all: bool,
        /// Run command on connections matching this tag
        #[arg(short = 't', long, value_name = "TAG")]
        tag: Option<String>,
        /// Preview target hosts and command without executing
        #[arg(long)]
        dry_run: bool,
        /// Kill the command after this many seconds (exit code 124, like timeout(1))
        #[arg(long, value_name = "SECS", value_parser = clap::value_parser!(u64).range(1..))]
        timeout: Option<u64>,
        /// Keep at most this many bytes of stdout and of stderr per host
        #[arg(long, value_name = "BYTES", value_parser = clap::value_parser!(u64).range(1..))]
        max_output: Option<u64>,
        /// Remote command and arguments (put -- before the command)
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },

    /// Upload a file or directory to one or many remote hosts in parallel
    #[command(
        display_order = 202,
        override_usage = "bssh upload [OPTIONS] [TARGETS] <LOCAL> <REMOTE>",
        long_about = help::UPLOAD_LONG_ABOUT,
    )]
    Upload {
        /// Targets, local path and remote path: [TARGETS] LOCAL REMOTE
        #[arg(value_names = ["TARGETS", "LOCAL", "REMOTE"], num_args = 1..=3)]
        args: Vec<String>,
        /// Upload to all saved connections in parallel
        #[arg(short = 'a', long, conflicts_with = "tag")]
        all: bool,
        /// Upload to connections matching this tag
        #[arg(short = 't', long, value_name = "TAG", conflicts_with = "all")]
        tag: Option<String>,
        /// Preview target hosts and resolved remote paths without connecting
        #[arg(long)]
        dry_run: bool,
        /// Maximum number of hosts to upload to concurrently
        #[arg(short = 'j', long, value_name = "N", default_value_t = crate::cli::utils::MAX_PARALLEL_HOSTS)]
        parallel: usize,
        /// Resume an interrupted upload starting at this byte offset (single host only)
        #[arg(long, default_value = "0", value_name = "BYTES")]
        offset: u64,
        /// Set file permissions on the remote side (octal, e.g. 0o644)
        #[arg(long, default_value = "0o644", value_parser = parse_octal, value_name = "OCTAL")]
        mode: u32,
        /// Recursively upload an entire directory tree
        #[arg(short = 'r', long)]
        recursive: bool,
    },

    /// Download a file or directory from a remote host (SFTP or SCP fallback)
    #[command(display_order = 203, long_about = help::DOWNLOAD_LONG_ABOUT)]
    Download {
        /// Connection name, alias, or hostname
        target: String,
        /// Path to the file or directory on the remote host
        #[arg(value_name = "REMOTE")]
        remote: String,
        /// Local destination path
        #[arg(value_name = "LOCAL")]
        local: std::path::PathBuf,
        /// Recursively download an entire directory tree
        #[arg(short = 'r', long)]
        recursive: bool,
    },

    /// Forward a local (-L) or remote (-R) port through an SSH tunnel
    #[command(display_order = 204, long_about = help::FORWARD_LONG_ABOUT)]
    Forward {
        /// Connection name, alias, or hostname to tunnel through
        target: String,
        /// Local forward spec: [bind_addr:]bind_port:remote_host:remote_port
        #[arg(
            short = 'L',
            value_name = "SPEC",
            conflicts_with = "remote",
            required_unless_present = "remote"
        )]
        local: Option<String>,
        /// Remote forward spec: [remote_bind:]remote_port:local_host:local_port
        #[arg(
            short = 'R',
            value_name = "SPEC",
            conflicts_with = "local",
            required_unless_present = "local"
        )]
        remote: Option<String>,
    },

    /// Manage saved SSH tunnels (add, list, up, remove)
    #[command(display_order = 205, long_about = help::TUNNEL_LONG_ABOUT)]
    Tunnel {
        #[command(subcommand)]
        command: TunnelCommands,
    },

    /// Start a SOCKS5 dynamic proxy through an SSH connection
    #[command(display_order = 205, alias = "socks", long_about = help::PROXY_LONG_ABOUT)]
    Proxy {
        /// Connection name, alias, or hostname to proxy through
        target: String,
        /// Local port for the SOCKS5 listener
        #[arg(short = 'D', value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
        dynamic: u16,
        /// Bind address for the SOCKS5 listener
        #[arg(long, default_value = "127.0.0.1", value_name = "ADDR")]
        bind: String,
    },

    /// Create, remove, or list short aliases for connections
    #[command(display_order = 108, long_about = help::ALIAS_LONG_ABOUT)]
    Alias {
        #[command(subcommand)]
        action: AliasSubcommand,
    },

    /// Close active SSH sessions or clean up stale ones
    #[command(display_order = 206, alias = "kill", long_about = help::CLOSE_LONG_ABOUT)]
    Close {
        /// Connection name to close (omit to list active sessions)
        target: Option<String>,
        /// Close all active sessions at once
        #[arg(short = 'a', long)]
        all: bool,
        /// Remove stale session entries (PIDs that are no longer running)
        #[arg(long)]
        cleanup: bool,
        /// Skip confirmation prompts
        #[arg(short = 'f', long)]
        force: bool,
    },

    /// Manage and run reusable parameterized snippets and runbooks
    #[command(display_order = 207, long_about = help::SNIPPET_LONG_ABOUT)]
    Snippet {
        #[command(subcommand)]
        command: SnippetCommands,
    },

    /// Explain the predictive ranking score of a connection in the current context
    #[command(display_order = 304, long_about = help::WHY_LONG_ABOUT)]
    Why {
        /// Connection name, alias, or ID
        target: String,
    },

    /// Diagnose a failed command offline with automatic secret redaction
    #[command(display_order = 305, long_about = help::DIAGNOSE_LONG_ABOUT)]
    Diagnose {
        /// Command string that failed
        #[arg(short = 'c', long, value_name = "CMD")]
        command: String,
        /// Exit code returned by the command
        #[arg(short = 'e', long, value_name = "CODE", allow_hyphen_values = true)]
        exit_code: i32,
        /// Captured stderr/stdout tail (reads stdin if omitted and stdin is piped)
        #[arg(short = 'o', long, value_name = "TEXT")]
        output: Option<String>,
        /// Working directory when the command ran
        #[arg(long, value_name = "DIR")]
        cwd: Option<String>,
        /// Target host label for context
        #[arg(long, value_name = "HOST")]
        host: Option<String>,
        /// Emit the structured diagnosis as JSON
        #[arg(long)]
        json: bool,
    },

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

fn parse_octal(s: &str) -> Result<u32, String> {
    let digits = s.trim_start_matches("0o").trim_start_matches("0O");
    let mode =
        u32::from_str_radix(digits, 8).map_err(|e| format!("invalid octal mode '{s}': {e}"))?;
    if mode > 0o7777 {
        return Err(format!("mode '{s}' exceeds 0o7777"));
    }
    Ok(mode)
}

#[cfg(test)]
mod tests {
    use super::parse_octal;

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
