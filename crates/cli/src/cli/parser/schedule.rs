//! `bssh schedule` subcommands and argument definitions.

use std::path::PathBuf;

use crate::models::{
    AiAnalysisMode, ConcurrencyPolicy, MissedRunPolicy, SchedulePreset, ScheduleTimezone,
    WebhookPreset,
};
use clap::{ArgGroup, Args, Subcommand};

#[derive(Subcommand)]
pub enum ScheduleCommands {
    /// List scheduled jobs in the active environment
    List {
        /// Output scheduled jobs as pretty-printed JSON
        #[arg(long)]
        json: bool,
    },

    /// Show full definition, human schedule explanation, and next 5 runs for a job
    Show {
        /// Scheduled job name or ID
        #[arg(value_name = "NAME_OR_ID")]
        target: String,
        /// Output job definition and upcoming runs as JSON
        #[arg(long)]
        json: bool,
    },

    /// Create a new scheduled job
    Add(Box<ScheduleAddArgs>),

    /// Update an existing scheduled job
    Edit(Box<ScheduleEditArgs>),

    /// Enable a scheduled job and recompute its next run timestamp
    Enable {
        /// Scheduled job name or ID
        #[arg(value_name = "NAME_OR_ID")]
        target: String,
    },

    /// Disable a scheduled job and clear its next run timestamp
    Disable {
        /// Scheduled job name or ID
        #[arg(value_name = "NAME_OR_ID")]
        target: String,
    },

    /// Delete a scheduled job and its stored webhook secrets
    #[command(alias = "rm")]
    Remove {
        /// Scheduled job name or ID
        #[arg(value_name = "NAME_OR_ID")]
        target: String,
    },

    /// Trigger an immediate manual or dry-run execution of a scheduled job
    Run {
        /// Scheduled job name or ID
        #[arg(value_name = "NAME_OR_ID")]
        target: String,
        /// Simulate target resolution and guardrails without mutating or running SSH commands
        #[arg(long)]
        dry_run: bool,
    },

    /// Show recent execution history across all jobs or for a specific job
    History {
        /// Optional scheduled job name or ID to filter by
        #[arg(value_name = "NAME_OR_ID")]
        target: Option<String>,
        /// Maximum number of runs to display
        #[arg(
            short = 'n',
            long,
            default_value_t = 20,
            value_name = "COUNT",
            value_parser = parse_positive_usize
        )]
        limit: usize,
        /// Output run history as pretty-printed JSON
        #[arg(long)]
        json: bool,
    },

    /// Show run metadata, AI diagnosis (if present), and per-target stdout/stderr logs
    Logs {
        /// Schedule run ID or unique prefix
        #[arg(value_name = "RUN_ID")]
        run_id: String,
        /// Output run logs and targets as pretty-printed JSON
        #[arg(long)]
        json: bool,
    },

    /// Run a single due-job claim, execution, and retention pass
    Tick,

    /// Run the background scheduler loop until Ctrl+C or SIGTERM
    Daemon {
        /// Polling interval in seconds between scheduler ticks
        #[arg(
            long,
            default_value_t = 5,
            value_name = "SECS",
            value_parser = clap::value_parser!(u64).range(1..)
        )]
        interval: u64,
    },

    /// Install or uninstall the OS-native periodic timer (`systemd --user` or `launchd`)
    InstallTimer {
        /// Remove the installed OS timer instead of installing it
        #[arg(long)]
        uninstall: bool,
    },
}

/// Flags accepted by `bssh schedule add`.
#[derive(Args, Debug, Clone)]
#[command(
    group(
        ArgGroup::new("schedule_spec")
            .required(true)
            .multiple(false)
            .args(["cron", "preset", "at"])
    ),
    group(
        ArgGroup::new("action_spec")
            .required(true)
            .multiple(false)
            .args(["snippet", "cmd", "sync", "pqc_audit", "backup", "tunnel_health", "ai_summary"])
    ),
    group(
        ArgGroup::new("target_spec")
            .required(false)
            .multiple(false)
            .args(["host", "tag", "group", "all", "local"])
    )
)]
pub struct ScheduleAddArgs {
    /// Unique name for the scheduled job
    pub name: String,

    /// 5-field POSIX cron expression (e.g. "*/15 * * * *")
    #[arg(long, value_name = "EXPR")]
    pub cron: Option<String>,
    /// Built-in schedule preset (every_5m, every_15m, every_30m, hourly, daily_0200, weekly_sun)
    #[arg(long, value_parser = parse_preset, value_name = "PRESET")]
    pub preset: Option<SchedulePreset>,
    /// One-shot RFC3339 timestamp or relative delay (+30m, +2h, +1d, +90s)
    #[arg(long, value_name = "WHEN")]
    pub at: Option<String>,
    /// Schedule evaluation timezone: local or utc
    #[arg(long, default_value = "local", value_parser = parse_timezone, value_name = "TZ")]
    pub tz: ScheduleTimezone,

    /// Run a saved snippet by name or ID
    #[arg(long, value_name = "SNIPPET")]
    pub snippet: Option<String>,
    /// Run an inline shell command on target hosts
    #[arg(long, value_name = "COMMAND")]
    pub cmd: Option<String>,
    /// Sync configured inventory sources
    #[arg(long)]
    pub sync: bool,
    /// Probe target hosts for post-quantum SSH key exchange readiness
    #[arg(long)]
    pub pqc_audit: bool,
    /// Create a vault/database backup
    #[arg(long)]
    pub backup: bool,
    /// Verify saved SSH tunnel health
    #[arg(long)]
    pub tunnel_health: bool,
    /// Generate an AI fleet health summary
    #[arg(long)]
    pub ai_summary: bool,

    /// Snippet parameter values as KEY=VALUE (for --snippet, repeatable)
    #[arg(short = 'p', long = "param", value_name = "KEY=VAL")]
    pub param: Vec<String>,
    /// Optional shell wrapper for --cmd (e.g. bash)
    #[arg(long, value_name = "SHELL")]
    pub shell: Option<String>,
    /// Specific inventory source name/ID to sync (for --sync, repeatable)
    #[arg(long = "source", value_name = "SOURCE", value_delimiter = ',')]
    pub source: Vec<String>,
    /// Fail the PQC audit run if any host lacks post-quantum KEX (for --pqc-audit)
    #[arg(long)]
    pub fail_on_classical: bool,
    /// Include local security configuration audit (for --pqc-audit)
    #[arg(long)]
    pub include_local_audit: bool,
    /// Backup output directory override (for --backup)
    #[arg(long, value_name = "DIR")]
    pub output_dir: Option<PathBuf>,
    /// Number of recent backups to retain (for --backup)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub keep_last: Option<u32>,
    /// Encrypt backup archive with stored backup passphrase (for --backup)
    #[arg(long)]
    pub encrypt_export: bool,
    /// Specific saved tunnel name/ID to check (for --tunnel-health, repeatable)
    #[arg(long = "tunnel", value_name = "TUNNEL", value_delimiter = ',')]
    pub tunnel: Vec<String>,
    /// Attempt to restart down tunnels (for --tunnel-health)
    #[arg(long)]
    pub auto_restart: bool,
    /// Lookback window in hours for AI fleet summary (for --ai-summary)
    #[arg(long, value_name = "HOURS", value_parser = clap::value_parser!(u32).range(1..))]
    pub lookback_hours: Option<u32>,
    /// Use configured LLM backend for AI summary synthesis (for --ai-summary)
    #[arg(long)]
    pub use_llm: bool,

    /// Target host name, alias, or ID (repeatable or comma-separated)
    #[arg(long = "host", value_name = "HOST", value_delimiter = ',')]
    pub host: Vec<String>,
    /// Target all hosts carrying this tag
    #[arg(long, value_name = "TAG")]
    pub tag: Option<String>,
    /// Target hosts in this source/pool/cluster/group
    #[arg(long, value_name = "GROUP")]
    pub group: Option<String>,
    /// Target all saved SSH hosts
    #[arg(long)]
    pub all: bool,
    /// Target local workspace only (for sync, backup, tunnel health, AI summary)
    #[arg(long)]
    pub local: bool,

    /// Allow running against production-tagged or production-env hosts
    #[arg(long)]
    pub allow_prod: bool,
    /// Allow executing snippets marked as destructive
    #[arg(long)]
    pub allow_destructive: bool,
    /// Overlap handling: skip, queue, or cancel_previous
    #[arg(long, default_value = "skip", value_parser = parse_concurrency, value_name = "POLICY")]
    pub concurrency: ConcurrencyPolicy,
    /// Catch-up handling when overdue >120s: skip or run_once_on_wake
    #[arg(long, default_value = "skip", value_parser = parse_missed, value_name = "POLICY")]
    pub missed: MissedRunPolicy,
    /// Per-attempt timeout in seconds
    #[arg(
        long,
        default_value_t = 300,
        value_name = "SECS",
        value_parser = clap::value_parser!(u64).range(1..)
    )]
    pub timeout: u64,
    /// Retry attempts after failure or timeout
    #[arg(long, default_value_t = 0, value_name = "COUNT")]
    pub retries: u32,
    /// Delay in seconds between retry attempts
    #[arg(long, default_value_t = 30, value_name = "SECS")]
    pub backoff: u64,
    /// Post-mortem AI diagnosis mode: off, on_failure, or always
    #[arg(long, default_value = "off", value_parser = parse_ai_mode, value_name = "MODE")]
    pub ai_mode: AiAnalysisMode,

    /// HTTPS webhook URL (stored in secret store, never in SQLite)
    #[arg(long, value_name = "URL")]
    pub webhook: Option<String>,
    /// Webhook payload preset: generic_json, slack, discord, or ntfy
    #[arg(long, default_value = "generic_json", value_parser = parse_webhook_preset, value_name = "PRESET")]
    pub webhook_preset: WebhookPreset,
    /// Optional Bearer authorization token for the webhook
    #[arg(long, requires = "webhook", value_name = "TOKEN")]
    pub webhook_bearer: Option<String>,
    /// Allow http:// loopback webhooks (127.0.0.1, ::1, localhost)
    #[arg(long)]
    pub allow_localhost: bool,

    /// Create the job in disabled state
    #[arg(long)]
    pub disabled: bool,
    /// Human-readable description for this scheduled job
    #[arg(short = 'd', long, default_value = "", value_name = "TEXT")]
    pub description: String,
}

/// Flags accepted by `bssh schedule edit`.
#[derive(Args, Debug, Clone, Default)]
#[command(
    group(ArgGroup::new("edit_schedule_spec").required(false).multiple(false).args(["cron", "preset", "at"])),
    group(ArgGroup::new("edit_action_spec").required(false).multiple(false).args(["snippet", "cmd", "sync", "pqc_audit", "backup", "tunnel_health", "ai_summary"])),
    group(ArgGroup::new("edit_target_spec").required(false).multiple(false).args(["host", "tag", "group", "all", "local"]))
)]
pub struct ScheduleEditArgs {
    /// Scheduled job name or ID to edit
    #[arg(value_name = "NAME_OR_ID")]
    pub target_job: String,

    /// Rename the scheduled job
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// Update the job description
    #[arg(short = 'd', long, value_name = "TEXT")]
    pub description: Option<String>,

    /// Replace schedule with a 5-field POSIX cron expression
    #[arg(long, value_name = "EXPR")]
    pub cron: Option<String>,
    /// Replace schedule with a built-in preset
    #[arg(long, value_parser = parse_preset, value_name = "PRESET")]
    pub preset: Option<SchedulePreset>,
    /// Replace schedule with a one-shot RFC3339 timestamp or relative delay
    #[arg(long, value_name = "WHEN")]
    pub at: Option<String>,
    /// Update schedule timezone: local or utc
    #[arg(long, value_parser = parse_timezone, value_name = "TZ")]
    pub tz: Option<ScheduleTimezone>,

    /// Replace action with a saved snippet name or ID
    #[arg(long, value_name = "SNIPPET")]
    pub snippet: Option<String>,
    /// Replace action with an inline shell command
    #[arg(long, value_name = "COMMAND")]
    pub cmd: Option<String>,
    /// Replace action with inventory sync
    #[arg(long)]
    pub sync: bool,
    /// Replace action with PQC SSH KEX audit
    #[arg(long)]
    pub pqc_audit: bool,
    /// Replace action with vault/database backup
    #[arg(long)]
    pub backup: bool,
    /// Replace action with tunnel health check
    #[arg(long)]
    pub tunnel_health: bool,
    /// Replace action with AI fleet summary
    #[arg(long)]
    pub ai_summary: bool,

    /// Snippet parameter values as KEY=VALUE (repeatable)
    #[arg(short = 'p', long = "param", value_name = "KEY=VAL")]
    pub param: Vec<String>,
    /// Shell wrapper for command action
    #[arg(long, value_name = "SHELL")]
    pub shell: Option<String>,
    /// Inventory source name/ID for sync action (repeatable)
    #[arg(long = "source", value_name = "SOURCE", value_delimiter = ',')]
    pub source: Vec<String>,
    /// Fail PQC audit if any host lacks post-quantum KEX
    #[arg(long, value_name = "BOOL")]
    pub fail_on_classical: Option<bool>,
    /// Include local security audit in PQC audit
    #[arg(long, value_name = "BOOL")]
    pub include_local_audit: Option<bool>,
    /// Backup output directory override
    #[arg(long, value_name = "DIR")]
    pub output_dir: Option<PathBuf>,
    /// Number of recent backups to retain
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub keep_last: Option<u32>,
    /// Encrypt backup export (true/false)
    #[arg(long, value_name = "BOOL")]
    pub encrypt_export: Option<bool>,
    /// Saved tunnel name/ID for tunnel-health action (repeatable)
    #[arg(long = "tunnel", value_name = "TUNNEL", value_delimiter = ',')]
    pub tunnel: Vec<String>,
    /// Auto-restart down tunnels (true/false)
    #[arg(long, value_name = "BOOL")]
    pub auto_restart: Option<bool>,
    /// Lookback window in hours for AI summary
    #[arg(long, value_name = "HOURS", value_parser = clap::value_parser!(u32).range(1..))]
    pub lookback_hours: Option<u32>,
    /// Use LLM backend for AI summary (true/false)
    #[arg(long, value_name = "BOOL")]
    pub use_llm: Option<bool>,

    /// Replace targets with specific host names, aliases, or IDs
    #[arg(long = "host", value_name = "HOST", value_delimiter = ',')]
    pub host: Vec<String>,
    /// Replace targets with hosts carrying this tag
    #[arg(long, value_name = "TAG")]
    pub tag: Option<String>,
    /// Replace targets with hosts in this group
    #[arg(long, value_name = "GROUP")]
    pub group: Option<String>,
    /// Replace targets with all saved SSH hosts
    #[arg(long)]
    pub all: bool,
    /// Replace targets with workspace-local
    #[arg(long)]
    pub local: bool,

    /// Allow running against production hosts (true/false)
    #[arg(long, value_name = "BOOL")]
    pub allow_prod: Option<bool>,
    /// Allow executing destructive snippets (true/false)
    #[arg(long, value_name = "BOOL")]
    pub allow_destructive: Option<bool>,
    /// Overlap handling: skip, queue, or cancel_previous
    #[arg(long, value_parser = parse_concurrency, value_name = "POLICY")]
    pub concurrency: Option<ConcurrencyPolicy>,
    /// Catch-up handling: skip or run_once_on_wake
    #[arg(long, value_parser = parse_missed, value_name = "POLICY")]
    pub missed: Option<MissedRunPolicy>,
    /// Per-attempt timeout in seconds
    #[arg(long, value_name = "SECS", value_parser = clap::value_parser!(u64).range(1..))]
    pub timeout: Option<u64>,
    /// Retry attempts after failure or timeout
    #[arg(long, value_name = "COUNT")]
    pub retries: Option<u32>,
    /// Delay in seconds between retry attempts
    #[arg(long, value_name = "SECS")]
    pub backoff: Option<u64>,
    /// Post-mortem AI diagnosis mode: off, on_failure, or always
    #[arg(long, value_parser = parse_ai_mode, value_name = "MODE")]
    pub ai_mode: Option<AiAnalysisMode>,

    /// Set or replace HTTPS webhook URL in secret store
    #[arg(long, value_name = "URL")]
    pub webhook: Option<String>,
    /// Remove stored webhook secret and clear secret_ref
    #[arg(long, conflicts_with = "webhook")]
    pub clear_webhook: bool,
    /// Update webhook payload preset: generic_json, slack, discord, or ntfy
    #[arg(long, value_parser = parse_webhook_preset, value_name = "PRESET")]
    pub webhook_preset: Option<WebhookPreset>,
    /// Set or update webhook Bearer token
    #[arg(long, value_name = "TOKEN")]
    pub webhook_bearer: Option<String>,
    /// Allow http:// loopback webhooks (true/false)
    #[arg(long, value_name = "BOOL")]
    pub allow_localhost: Option<bool>,
    /// Enable or disable notifications (true/false)
    #[arg(long, value_name = "BOOL")]
    pub notify_enabled: Option<bool>,
    /// Notify on failure (true/false)
    #[arg(long, value_name = "BOOL")]
    pub notify_on_failure: Option<bool>,
    /// Notify on success (true/false)
    #[arg(long, value_name = "BOOL")]
    pub notify_on_success: Option<bool>,
    /// Send desktop notifications (true/false)
    #[arg(long, value_name = "BOOL")]
    pub desktop_notify: Option<bool>,
}

fn normalize_enum_token(s: &str) -> String {
    s.trim().replace('-', "_")
}

fn parse_positive_usize(s: &str) -> Result<usize, String> {
    let val: usize = s
        .parse()
        .map_err(|_| format!("invalid positive integer '{s}'"))?;
    if val == 0 {
        return Err("value must be >= 1".to_string());
    }
    Ok(val)
}

fn parse_preset(s: &str) -> Result<SchedulePreset, String> {
    SchedulePreset::parse(s).ok_or_else(|| {
        format!(
            "invalid preset '{s}': expected every_5m, every_15m, every_30m, hourly, daily_0200, or weekly_sun"
        )
    })
}

fn parse_timezone(s: &str) -> Result<ScheduleTimezone, String> {
    ScheduleTimezone::parse(s)
        .ok_or_else(|| format!("invalid timezone '{s}': expected local or utc"))
}

fn parse_concurrency(s: &str) -> Result<ConcurrencyPolicy, String> {
    ConcurrencyPolicy::parse(&normalize_enum_token(s)).ok_or_else(|| {
        format!("invalid concurrency policy '{s}': expected skip, queue, or cancel_previous")
    })
}

fn parse_missed(s: &str) -> Result<MissedRunPolicy, String> {
    MissedRunPolicy::parse(&normalize_enum_token(s))
        .ok_or_else(|| format!("invalid missed policy '{s}': expected skip or run_once_on_wake"))
}

fn parse_ai_mode(s: &str) -> Result<AiAnalysisMode, String> {
    AiAnalysisMode::parse(&normalize_enum_token(s))
        .ok_or_else(|| format!("invalid AI mode '{s}': expected off, on_failure, or always"))
}

fn parse_webhook_preset(s: &str) -> Result<WebhookPreset, String> {
    WebhookPreset::parse(&normalize_enum_token(s)).ok_or_else(|| {
        format!("invalid webhook preset '{s}': expected generic_json, slack, discord, or ntfy")
    })
}
