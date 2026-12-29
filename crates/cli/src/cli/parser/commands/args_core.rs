//! Argument structs for core connection and config subcommands.

/// Flags for `bssh connect`.
#[derive(Debug, Clone, clap::Args)]
pub struct ConnectArgs {
    /// Connection name, alias, or hostname (fuzzy-matched)
    pub target: String,
    /// Override the SSH username for this session
    #[arg(short = 'u', long, value_name = "USER")]
    pub user: Option<String>,
    /// Override the stored SSH port for this session
    #[arg(short = 'p', long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub port: Option<u16>,
    /// Force Kerberos auth on or off for this session
    #[arg(short = 'k', long, value_name = "BOOL")]
    pub kerberos: Option<bool>,
    /// Route through this bastion/jump host
    #[arg(short = 'b', long, value_name = "HOST")]
    pub bastion: Option<String>,
    /// Bypass any configured bastion and connect directly
    #[arg(long)]
    pub no_bastion: bool,
    /// Username for the bastion host
    #[arg(short = 'B', long, value_name = "USER")]
    pub bastion_user: Option<String>,
    /// Path to an SSH private key to use
    #[arg(short = 'i', long, value_name = "FILE")]
    pub key: Option<String>,
    /// Record this session's output (overrides config)
    #[arg(long, conflicts_with = "no_record")]
    pub record: bool,
    /// Do not record this session's output (overrides config)
    #[arg(long, conflicts_with = "record")]
    pub no_record: bool,
    /// Open an out-of-band, container, pod, or SSM console session instead of SSH
    #[arg(long)]
    pub console: bool,
}

/// Flags for `bssh add`.
#[derive(Debug, Clone, clap::Args)]
pub struct AddArgs {
    /// Friendly name for this connection (must be unique)
    pub name: String,
    /// Server hostname or IP address
    pub host: String,
    /// SSH username (falls back to config default or $USER)
    #[arg(short = 'u', long, value_name = "USER")]
    pub user: Option<String>,
    /// SSH port (default: the configured default port, usually 22)
    #[arg(short = 'p', long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub port: Option<u16>,
    /// Enable Kerberos (GSSAPI) authentication
    #[arg(short = 'k', long, value_name = "BOOL")]
    pub kerberos: Option<bool>,
    /// Bastion/jump host to route through
    #[arg(short = 'b', long, value_name = "HOST")]
    pub bastion: Option<String>,
    /// Mark as direct connection (ignore default bastion)
    #[arg(long)]
    pub no_bastion: bool,
    /// Username for the bastion host
    #[arg(short = 'B', long, value_name = "USER")]
    pub bastion_user: Option<String>,
    /// Path to an SSH private key
    #[arg(short = 'i', long, value_name = "FILE")]
    pub key: Option<String>,
    /// Forward your ssh-agent to the server (ssh -A). Off by default
    #[arg(long, conflicts_with = "no_forward_agent")]
    pub forward_agent: bool,
    /// Explicitly do not forward your ssh-agent (the default)
    #[arg(long, conflicts_with = "forward_agent")]
    pub no_forward_agent: bool,
    /// Tags for grouping and filtering (repeatable or comma-separated)
    #[arg(short = 't', long, value_name = "TAG", value_delimiter = ',')]
    pub tags: Vec<String>,
}

/// Flags for `bssh edit`.
#[derive(Debug, Clone, clap::Args)]
pub struct EditArgs {
    /// Connection name, alias, or ID to edit
    pub target: String,
    /// Rename the connection
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// Change the hostname or IP
    #[arg(long, value_name = "HOST")]
    pub host: Option<String>,
    /// Change the SSH username
    #[arg(long, value_name = "USER")]
    pub user: Option<String>,
    /// Change the SSH port
    #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub port: Option<u16>,
    /// Enable or disable Kerberos authentication
    #[arg(long, value_name = "BOOL")]
    pub kerberos: Option<bool>,
    /// Set or change the bastion host
    #[arg(long, value_name = "HOST")]
    pub bastion: Option<String>,
    /// Remove the bastion (switch to direct connection)
    #[arg(long)]
    pub no_bastion: bool,
    /// Change the bastion username
    #[arg(long, value_name = "USER")]
    pub bastion_user: Option<String>,
    /// Set or change the SSH private key path
    #[arg(long, value_name = "FILE")]
    pub key: Option<String>,
    /// Forward your ssh-agent to the server (ssh -A)
    #[arg(long, conflicts_with = "no_forward_agent")]
    pub forward_agent: bool,
    /// Stop forwarding your ssh-agent
    #[arg(long, conflicts_with = "forward_agent")]
    pub no_forward_agent: bool,
    /// Add tags (repeatable or comma-separated)
    #[arg(long, value_name = "TAG", value_delimiter = ',')]
    pub add_tags: Vec<String>,
    /// Remove tags (repeatable or comma-separated)
    #[arg(long, value_name = "TAG", value_delimiter = ',')]
    pub remove_tags: Vec<String>,
    /// Override whether to jump through the hypervisor host when connecting
    #[arg(long, value_name = "BOOL")]
    pub jump_via_hypervisor: Option<bool>,
    /// Clear all local override markers so future inventory syncs can update fields again
    #[arg(long)]
    pub reset_overrides: bool,
}

/// Flags for `bssh config`.
#[derive(Debug, Clone, clap::Args)]
pub struct ConfigArgs {
    /// Default SSH username for new connections
    #[arg(long, value_name = "USER")]
    pub default_user: Option<String>,
    /// Default bastion host applied to new connections
    #[arg(long, value_name = "HOST")]
    pub default_bastion: Option<String>,
    /// Default username for the bastion host
    #[arg(long, value_name = "USER")]
    pub default_bastion_user: Option<String>,
    /// Default SSH port for new connections
    #[arg(long, value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub default_port: Option<u16>,
    /// Enable Kerberos authentication by default for new connections
    #[arg(long, value_name = "BOOL")]
    pub use_kerberos: Option<bool>,
    /// Application log level (trace, debug, info, warn, error, off)
    #[arg(long, value_parser = ["trace", "debug", "info", "warn", "error", "off"], value_name = "LEVEL")]
    pub log_level: Option<String>,
    /// Remove the default bastion so new connections are direct
    #[arg(long)]
    pub clear_bastion: bool,
    /// Connection search algorithm: "bayesian" (usage-ranked) or "fuzzy" (substring)
    #[arg(long, value_parser = ["bayesian", "fuzzy"], value_name = "MODE")]
    pub search_mode: Option<String>,
    /// Host-key verification: "strict", "accept-new" (pin first-seen) or "off"
    /// ("yes"/"no" are accepted as aliases of strict/off)
    #[arg(long, value_name = "POLICY")]
    pub strict_host_key_checking: Option<String>,
    /// Enable or disable session output recording ("on" or "off")
    #[arg(long, value_parser = ["on", "off"], value_name = "STATE")]
    pub recording: Option<String>,
    /// Record only connections carrying these comma-separated tags (empty string clears)
    #[arg(long, value_name = "TAGS")]
    pub recording_tags: Option<String>,
    /// Enable or disable context-aware predictive ranking ("on" or "off")
    #[arg(long, value_parser = ["on", "off"], value_name = "STATE")]
    pub prediction: Option<String>,
    /// Enable or disable capturing working directory and git root ("on" or "off")
    #[arg(long, value_parser = ["on", "off"], value_name = "STATE")]
    pub capture_cwd: Option<String>,
    /// Enable or disable passive 24h update checks (true/false)
    #[arg(long, value_name = "BOOL")]
    pub update_auto_check: Option<bool>,
    /// Release channel for updates: "stable" or "prerelease"
    #[arg(long, value_parser = ["stable", "prerelease"], value_name = "CHANNEL")]
    pub update_channel: Option<String>,
    /// Display timezone: "local", "utc", an IANA zone (e.g. "Europe/Paris"), or offset (e.g. "+01:00")
    #[arg(long, visible_alias = "tz", value_name = "ZONE")]
    pub timezone: Option<String>,
}
