//! Output structs for the scheduler MCP tools.

use super::RedactionOut;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::Value;

#[derive(Serialize, JsonSchema)]
pub struct ScheduleJobSummaryOut {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub schedule_kind: String,
    pub schedule_expr: String,
    pub timezone: String,
    pub human_schedule: String,
    pub action_kind: String,
    pub next_run_at: Option<String>,
    pub last_run_at: Option<String>,
    pub allow_prod: bool,
    pub allow_destructive: bool,
    pub last_run_status: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ScheduleListOut {
    pub jobs: Vec<ScheduleJobSummaryOut>,
    pub count: usize,
    pub redactions: Vec<RedactionOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct ScheduleGetOut {
    pub id: String,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub schedule_kind: String,
    pub schedule_expr: String,
    pub timezone: String,
    pub human_schedule: String,
    pub next_run_at: Option<String>,
    pub last_run_at: Option<String>,
    pub next_runs: Vec<String>,
    pub action_kind: String,
    pub action: Value,
    pub target: Value,
    pub allow_prod: bool,
    pub allow_destructive: bool,
    pub concurrency_policy: String,
    pub missed_run_policy: String,
    pub timeout_secs: u64,
    pub max_retries: u32,
    pub retry_backoff_secs: u64,
    pub ai_analysis_mode: String,
    pub notify_enabled: bool,
    pub created_at: String,
    pub updated_at: String,
    pub redactions: Vec<RedactionOut>,
}

#[derive(Serialize, JsonSchema)]
pub struct ScheduleDiagnosisOut {
    pub root_cause: String,
    pub explanation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggested_fix: Option<String>,
    pub risk_level: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ScheduleRunOut {
    pub id: String,
    pub job_id: String,
    pub trigger_kind: String,
    pub status: String,
    pub attempt: u32,
    pub runner_id: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub duration_ms: Option<i64>,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai_diagnosis: Option<ScheduleDiagnosisOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ScheduleRunTargetOut {
    pub target_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
    pub status: String,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<i64>,
    pub untrusted_stdout: String,
    pub untrusted_stderr: String,
    pub truncated: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct ScheduleHistoryOut {
    pub runs: Vec<ScheduleRunOut>,
    pub count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<ScheduleRunTargetOut>,
    pub redactions: Vec<RedactionOut>,
    pub notice: String,
}

#[derive(Serialize, JsonSchema)]
pub struct ScheduleCreateOut {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub schedule_kind: String,
    pub schedule_expr: String,
    pub timezone: String,
    pub human_schedule: String,
    pub action_kind: String,
    pub next_run_at: Option<String>,
    pub allow_prod: bool,
    pub allow_destructive: bool,
}

#[derive(Serialize, JsonSchema)]
pub struct ScheduleToggleOut {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub next_run_at: Option<String>,
}

#[derive(Serialize, JsonSchema)]
pub struct ScheduleTriggerOut {
    pub job_id: String,
    pub job_name: String,
    pub run_id: String,
    /// `started`, `queued`, or `skipped_overlap`.
    pub outcome: String,
    pub status: String,
    pub dry_run: bool,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<ScheduleRunTargetOut>,
    pub redactions: Vec<RedactionOut>,
    pub notice: String,
}
