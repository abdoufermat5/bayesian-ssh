//! Argument structs of the tools, as the agent sends them.

use crate::services::ai::observe::What;
use crate::services::ai::plan::ServiceActionArg;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListHostsArgs {
    /// Only hosts carrying this tag.
    #[serde(default)]
    pub tag: Option<String>,
    /// Substring of name, address or tag.
    #[serde(default)]
    pub query: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HostArgs {
    /// Connection name from list_hosts.
    pub host: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ObserveArgs {
    pub host: String,
    /// Which fact to collect.
    pub what: What,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ByteRange {
    /// First byte to return.
    pub offset: u64,
    /// Bytes to return (default 65536, max 262144).
    pub length: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadFileArgs {
    pub host: String,
    /// Absolute path.
    pub path: String,
    #[serde(default)]
    pub range: Option<ByteRange>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SearchLogsArgs {
    pub host: String,
    /// A systemd unit (`nginx.service`), `journal` for the whole journal, or an absolute log
    /// file path (`/var/log/nginx/error.log`).
    pub source: String,
    /// Extended regular expression; matching lines only.
    #[serde(default)]
    pub pattern: Option<String>,
    /// Journal only: `2h ago`, `2026-10-24 10:00:00`, `yesterday`.
    #[serde(default)]
    pub since: Option<String>,
    /// Last N lines (default 200, max 1000).
    #[serde(default)]
    pub lines: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunArgs {
    pub host: String,
    pub command: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunManyArgs {
    /// Every in-scope host with this tag.
    pub tag: String,
    pub command: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeIdArgs {
    pub change_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditFileArgs {
    pub host: String,
    /// Absolute path of an existing text file.
    pub path: String,
    /// Unified diff (`--- a/x`, `+++ b/x`, `@@` hunks). Must apply cleanly.
    pub patch: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceArgs {
    pub host: String,
    /// systemd unit name.
    pub unit: String,
    pub action: ServiceActionArg,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScopeArg {
    /// Host tags to add.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Host names to add.
    #[serde(default)]
    pub hosts: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestAccessArgs {
    pub scope: ScopeArg,
    /// Why you need it. Shown to the approver labelled "the agent says".
    pub reason: String,
    /// How long, e.g. `30m` (max 8h).
    pub duration: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WaitApprovalArgs {
    /// The request_id from a `{status: "pending"}` result.
    pub request_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HandoffSessionArgs {
    /// Target host name from list_hosts.
    pub host: String,
    /// Brief operator-facing summary of findings and why handoff is requested.
    pub summary: String,
    /// Optional absolute working directory to open on the remote host.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Optional command to pre-fill in the Desktop Console (never auto-executed).
    #[serde(default)]
    pub suggested_command: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FetchArtifactArgs {
    /// Target host name from list_hosts.
    pub host: String,
    /// Absolute remote file path to download (capped at 25 MiB).
    pub remote_path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PushFileArgs {
    /// Target host name from list_hosts.
    pub host: String,
    /// Absolute local file path to upload.
    pub local_path: String,
    /// Absolute remote destination path (enforces write_paths and deny_paths).
    pub remote_path: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenTunnelArgs {
    /// SSH host name from list_hosts through which to forward traffic.
    pub host: String,
    /// Destination host reachable from the SSH server (e.g. `127.0.0.1`).
    pub remote_host: String,
    /// Destination TCP port (1..=65535).
    pub remote_port: u16,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CloseTunnelArgs {
    /// Tunnel id returned by `open_tunnel`.
    pub tunnel_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListSnippetsArgs {
    /// Only snippets carrying this tag.
    #[serde(default)]
    pub tag: Option<String>,
    /// Substring match across snippet name, description, body, or tags.
    #[serde(default)]
    pub query: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleListArgs {
    /// Filter by enabled state (`true` = enabled only, `false` = disabled only).
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Filter by action kind (`snippet`, `command`, `inventory_sync`, `pqc_audit`, `vault_backup`, `tunnel_health`, `ai_summary`).
    #[serde(default)]
    pub action_kind: Option<String>,
    /// Substring match across job name or description.
    #[serde(default)]
    pub query: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleGetArgs {
    /// Job name or UUID.
    pub job: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleHistoryArgs {
    /// Optional job name or UUID to filter runs.
    #[serde(default)]
    pub job: Option<String>,
    /// Optional run UUID (or unique prefix) to include per-target results.
    #[serde(default)]
    pub run_id: Option<String>,
    /// Maximum runs to return (default 20, max 100).
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleCreateArgs {
    /// Unique job name.
    pub name: String,
    /// Optional description of the job.
    #[serde(default)]
    pub description: String,
    /// `cron`, `preset`, or `once`.
    pub schedule_kind: String,
    /// 5-field POSIX cron, preset (`every_5m`, `hourly`, `daily_0200`, ...), or RFC3339 / `+30m`.
    pub schedule_expr: String,
    /// `local` (default) or `utc`.
    #[serde(default)]
    pub timezone: Option<String>,
    /// Tagged action object (e.g. `{"kind":"command","command":"uptime"}` or `{"kind":"pqc_audit"}`).
    pub action: Value,
    /// Tagged target selector (e.g. `{"kind":"all_hosts"}`, `{"kind":"tag","value":"web"}`, `{"kind":"workspace_local"}`).
    pub target: Value,
    /// Whether the job starts enabled (defaults to `true`).
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Allow running on production hosts (requires human approval even in `yolo` profile).
    #[serde(default)]
    pub allow_prod: bool,
    /// Allow destructive snippets (requires human approval even in `yolo` profile).
    #[serde(default)]
    pub allow_destructive: bool,
    /// `skip` (default), `queue`, or `cancel_previous`.
    #[serde(default)]
    pub concurrency_policy: Option<String>,
    /// `skip` (default) or `run_once_on_wake`.
    #[serde(default)]
    pub missed_run_policy: Option<String>,
    /// Per-run timeout in seconds (default 300).
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Retry attempts on failure (default 0).
    #[serde(default)]
    pub max_retries: Option<u32>,
    /// Delay between retries in seconds (default 30).
    #[serde(default)]
    pub retry_backoff_secs: Option<u64>,
    /// `off` (default), `on_failure`, or `always`.
    #[serde(default)]
    pub ai_analysis_mode: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleToggleArgs {
    /// Job name or UUID.
    pub job: String,
    /// Desired enabled state.
    pub enabled: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScheduleTriggerArgs {
    /// Job name or UUID.
    pub job: String,
    /// When `true`, simulate execution without making remote changes or consuming change budget.
    #[serde(default)]
    pub dry_run: bool,
}
