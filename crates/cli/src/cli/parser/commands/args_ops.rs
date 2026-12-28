//! Argument structs for operational, transfer, and session subcommands.

/// Flags for `bssh export`.
#[derive(Debug, Clone, clap::Args)]
pub struct ExportArgs {
    /// Output format: json, toml, or ssh-config
    #[arg(long, value_name = "FMT")]
    pub format: Option<String>,
    /// Write output to this file instead of stdout
    #[arg(short = 'o', long, value_name = "FILE")]
    pub output: Option<String>,
    /// Export only connections matching this tag
    #[arg(short = 't', long, value_name = "TAG")]
    pub tag: Option<String>,
    /// Encrypt export payload with a secret passphrase
    #[arg(short = 'p', long, value_name = "PASSPHRASE")]
    pub passphrase: Option<String>,
}

/// Flags for `bssh ping`.
#[derive(Debug, Clone, clap::Args)]
pub struct PingArgs {
    /// Connection name, alias, or hostname
    pub target: Option<String>,
    /// Ping all saved connections in parallel
    #[arg(short = 'a', long)]
    pub all: bool,
    /// Ping connections matching this tag
    #[arg(short = 'g', long, value_name = "TAG")]
    pub tag: Option<String>,
    /// Connection timeout in seconds (default: 5)
    #[arg(short = 't', long, value_name = "SECS", value_parser = clap::value_parser!(u64).range(1..=600))]
    pub timeout: Option<u64>,
}

/// Flags for `bssh import`.
#[derive(Debug, Clone, clap::Args)]
pub struct ImportArgs {
    /// Path to the SSH config file or backup file (default: ~/.ssh/config)
    #[arg(short = 'f', long, value_name = "FILE")]
    pub file: Option<String>,
    /// Import all hosts as direct connections (ignore ProxyJump)
    #[arg(long)]
    pub no_bastion: bool,
    /// Passphrase to decrypt encrypted backup file
    #[arg(short = 'p', long, value_name = "PASSPHRASE")]
    pub passphrase: Option<String>,
}

/// Flags for `bssh history`.
#[derive(Debug, Clone, clap::Args)]
pub struct HistoryArgs {
    /// Show only sessions for this connection name
    #[arg(short = 'c', long, value_name = "NAME")]
    pub connection: Option<String>,
    /// Maximum number of entries to display
    #[arg(short = 'n', long, default_value = "20", value_name = "COUNT")]
    pub limit: usize,
    /// Limit to sessions from the last N days
    #[arg(short = 'D', long, value_name = "DAYS")]
    pub days: Option<u32>,
    /// Show only sessions that exited with an error
    #[arg(short = 'f', long)]
    pub failed: bool,
    /// Search recorded session output for a text phrase
    #[arg(short = 'g', long, value_name = "TEXT")]
    pub grep: Option<String>,
}

/// Flags for `bssh replay`.
#[derive(Debug, Clone, clap::Args)]
pub struct ReplayArgs {
    /// Session ID or unique prefix (at least 6 characters)
    pub session: String,
    /// Playback speed multiplier
    #[arg(short = 's', long, default_value_t = 1.0, value_name = "FACTOR")]
    pub speed: f64,
    /// Cap idle pauses to at most this many seconds
    #[arg(long, default_value_t = 2.0, value_name = "SECONDS")]
    pub idle_cap: f64,
    /// Synthesize a redacted Markdown runbook from the recording instead of playing it back
    #[arg(long)]
    pub runbook: bool,
    /// Write the synthesized runbook Markdown to this file (requires --runbook)
    #[arg(short = 'o', long, value_name = "PATH", requires = "runbook")]
    pub out: Option<std::path::PathBuf>,
}

/// Flags for `bssh exec`.
#[derive(Debug, Clone, clap::Args)]
pub struct ExecArgs {
    /// Connection name, alias, or hostname
    pub target: Option<String>,
    /// Run command on all saved connections in parallel
    #[arg(short = 'a', long)]
    pub all: bool,
    /// Run command on connections matching this tag
    #[arg(short = 't', long, value_name = "TAG")]
    pub tag: Option<String>,
    /// Preview target hosts and command without executing
    #[arg(long)]
    pub dry_run: bool,
    /// Kill the command after this many seconds (exit code 124, like timeout(1))
    #[arg(long, value_name = "SECS", value_parser = clap::value_parser!(u64).range(1..))]
    pub timeout: Option<u64>,
    /// Keep at most this many bytes of stdout and of stderr per host
    #[arg(long, value_name = "BYTES", value_parser = clap::value_parser!(u64).range(1..))]
    pub max_output: Option<u64>,
    /// Remote command and arguments (put -- before the command)
    #[arg(last = true, required = true)]
    pub command: Vec<String>,
}

/// Flags for `bssh upload`.
#[derive(Debug, Clone, clap::Args)]
pub struct UploadArgs {
    /// Targets, local path and remote path: [TARGETS] LOCAL REMOTE
    #[arg(value_names = ["TARGETS", "LOCAL", "REMOTE"], num_args = 1..=3)]
    pub args: Vec<String>,
    /// Upload to all saved connections in parallel
    #[arg(short = 'a', long, conflicts_with = "tag")]
    pub all: bool,
    /// Upload to connections matching this tag
    #[arg(short = 't', long, value_name = "TAG", conflicts_with = "all")]
    pub tag: Option<String>,
    /// Preview target hosts and resolved remote paths without connecting
    #[arg(long)]
    pub dry_run: bool,
    /// Maximum number of hosts to upload to concurrently
    #[arg(short = 'j', long, value_name = "N", default_value_t = crate::cli::utils::MAX_PARALLEL_HOSTS)]
    pub parallel: usize,
    /// Resume an interrupted upload starting at this byte offset (single host only)
    #[arg(long, default_value = "0", value_name = "BYTES")]
    pub offset: u64,
    /// Set file permissions on the remote side (octal, e.g. 0o644)
    #[arg(long, default_value = "0o644", value_parser = parse_octal, value_name = "OCTAL")]
    pub mode: u32,
    /// Recursively upload an entire directory tree
    #[arg(short = 'r', long)]
    pub recursive: bool,
}

/// Flags for `bssh download`.
#[derive(Debug, Clone, clap::Args)]
pub struct DownloadArgs {
    /// Connection name, alias, or hostname
    pub target: String,
    /// Path to the file or directory on the remote host
    #[arg(value_name = "REMOTE")]
    pub remote: String,
    /// Local destination path
    #[arg(value_name = "LOCAL")]
    pub local: std::path::PathBuf,
    /// Recursively download an entire directory tree
    #[arg(short = 'r', long)]
    pub recursive: bool,
}

/// Flags for `bssh forward`.
#[derive(Debug, Clone, clap::Args)]
pub struct ForwardArgs {
    /// Connection name, alias, or hostname to tunnel through
    pub target: String,
    /// Local forward spec: [bind_addr:]bind_port:remote_host:remote_port
    #[arg(
        short = 'L',
        value_name = "SPEC",
        conflicts_with = "remote",
        required_unless_present = "remote"
    )]
    pub local: Option<String>,
    /// Remote forward spec: [remote_bind:]remote_port:local_host:local_port
    #[arg(
        short = 'R',
        value_name = "SPEC",
        conflicts_with = "local",
        required_unless_present = "local"
    )]
    pub remote: Option<String>,
}

/// Flags for `bssh proxy`.
#[derive(Debug, Clone, clap::Args)]
pub struct ProxyArgs {
    /// Connection name, alias, or hostname to proxy through
    pub target: String,
    /// Local port for the SOCKS5 listener
    #[arg(short = 'D', value_name = "PORT", value_parser = clap::value_parser!(u16).range(1..))]
    pub dynamic: u16,
    /// Bind address for the SOCKS5 listener
    #[arg(long, default_value = "127.0.0.1", value_name = "ADDR")]
    pub bind: String,
}

/// Flags for `bssh close`.
#[derive(Debug, Clone, clap::Args)]
pub struct CloseArgs {
    /// Connection name to close (omit to list active sessions)
    pub target: Option<String>,
    /// Close all active sessions at once
    #[arg(short = 'a', long)]
    pub all: bool,
    /// Remove stale session entries (PIDs that are no longer running)
    #[arg(long)]
    pub cleanup: bool,
    /// Skip confirmation prompts
    #[arg(short = 'f', long)]
    pub force: bool,
}

/// Flags for `bssh diagnose`.
#[derive(Debug, Clone, clap::Args)]
pub struct DiagnoseArgs {
    /// Command string that failed
    #[arg(short = 'c', long, value_name = "CMD")]
    pub command: String,
    /// Exit code returned by the command
    #[arg(short = 'e', long, value_name = "CODE", allow_hyphen_values = true)]
    pub exit_code: i32,
    /// Captured stderr/stdout tail (reads stdin if omitted and stdin is piped)
    #[arg(short = 'o', long, value_name = "TEXT")]
    pub output: Option<String>,
    /// Working directory when the command ran
    #[arg(long, value_name = "DIR")]
    pub cwd: Option<String>,
    /// Target host label for context
    #[arg(long, value_name = "HOST")]
    pub host: Option<String>,
    /// Emit the structured diagnosis as JSON
    #[arg(long)]
    pub json: bool,
}

pub(super) fn parse_octal(s: &str) -> Result<u32, String> {
    let digits = s.trim_start_matches("0o").trim_start_matches("0O");
    let mode =
        u32::from_str_radix(digits, 8).map_err(|e| format!("invalid octal mode '{s}': {e}"))?;
    if mode > 0o7777 {
        return Err(format!("mode '{s}' exceeds 0o7777"));
    }
    Ok(mode)
}
