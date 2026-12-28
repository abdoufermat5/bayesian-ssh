use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::Connection;
use crate::services::ai::synthesis::{ErrorDiagnosisResult, strip_ansi_escapes};

/// Maximum stdout/stderr bytes retained per target run (64 KiB).
pub const MAX_TARGET_OUTPUT_BYTES: usize = 64 * 1024;
/// Maximum terminal run records retained per job during pruning.
pub const MAX_RETENTION_RUNS_PER_JOB: usize = 200;
/// Maximum age in days for terminal run records before pruning.
pub const MAX_RETENTION_DAYS: i64 = 90;
/// Grace window in seconds before a missed due slot triggers catch-up policy.
pub const OVERDUE_GRACE_SECS: i64 = 120;
/// Lease duration in seconds for a claimed running job execution.
pub const LEASE_DURATION_SECS: i64 = 60;
/// Interval in seconds between active runner lease heartbeat extensions.
pub const HEARTBEAT_INTERVAL_SECS: u64 = 20;

macro_rules! str_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $(
                $(#[$vmeta:meta])*
                $variant:ident => $str_val:literal $(| $alias:literal)*
            ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name {
            $(
                $(#[$vmeta])*
                $variant,
            )+
        }

        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $str_val,)+
                }
            }

            pub fn parse(s: &str) -> Option<Self> {
                match s.trim().to_ascii_lowercase().as_str() {
                    $($str_val $(| $alias)* => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }
    };
}

str_enum!(pub enum ScheduleKind { Cron => "cron", Preset => "preset", Once => "once" });

str_enum!(#[derive(Default)] pub enum ScheduleTimezone { #[default] Local => "local", Utc => "utc" });

str_enum!(pub enum SchedulePreset {
    Every5m => "every_5m" | "every-5m",
    Every15m => "every_15m" | "every-15m",
    Every30m => "every_30m" | "every-30m",
    Hourly => "hourly" | "@hourly",
    Daily0200 => "daily_0200" | "daily-0200" | "@daily",
    WeeklySun => "weekly_sun" | "weekly-sun" | "@weekly",
});

impl SchedulePreset {
    pub const ALL: [Self; 6] = [
        Self::Every5m,
        Self::Every15m,
        Self::Every30m,
        Self::Hourly,
        Self::Daily0200,
        Self::WeeklySun,
    ];

    pub const fn cron_expr(self) -> &'static str {
        match self {
            Self::Every5m => "*/5 * * * *",
            Self::Every15m => "*/15 * * * *",
            Self::Every30m => "*/30 * * * *",
            Self::Hourly => "0 * * * *",
            Self::Daily0200 => "0 2 * * *",
            Self::WeeklySun => "0 3 * * 0",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Every5m => "Every 5 minutes",
            Self::Every15m => "Every 15 minutes",
            Self::Every30m => "Every 30 minutes",
            Self::Hourly => "Hourly",
            Self::Daily0200 => "Daily at 02:00",
            Self::WeeklySun => "Weekly on Sunday 03:00",
        }
    }
}

str_enum!(pub enum ActionKind {
    Snippet => "snippet",
    Command => "command",
    InventorySync => "inventory_sync",
    PqcAudit => "pqc_audit",
    VaultBackup => "vault_backup",
    TunnelHealth => "tunnel_health",
    AiSummary => "ai_summary",
});

str_enum!(#[derive(Default)] pub enum ConcurrencyPolicy {
    #[default] Skip => "skip",
    Queue => "queue",
    CancelPrevious => "cancel_previous",
});

str_enum!(#[derive(Default)] pub enum MissedRunPolicy {
    #[default] Skip => "skip",
    RunOnceOnWake => "run_once_on_wake",
});

str_enum!(#[derive(Default)] pub enum AiAnalysisMode {
    #[default] Off => "off",
    OnFailure => "on_failure",
    Always => "always",
});

str_enum!(#[derive(Default)] pub enum WebhookPreset {
    #[default] GenericJson => "generic_json",
    Slack => "slack",
    Discord => "discord",
    Ntfy => "ntfy",
});

str_enum!(pub enum TriggerKind {
    Scheduled => "scheduled",
    Manual => "manual",
    DryRun => "dry_run",
    WakeCatchup => "wake_catchup",
    Mcp => "mcp",
});

str_enum!(pub enum RunStatus {
    Queued => "queued",
    Running => "running",
    Succeeded => "succeeded",
    PartialFailure => "partial_failure",
    Failed => "failed",
    TimedOut => "timed_out",
    Cancelled => "cancelled",
    SkippedOverlap => "skipped_overlap",
    BlockedGuardrail => "blocked_guardrail",
});

impl RunStatus {
    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::Queued | Self::Running)
    }

    pub const fn is_failure(self) -> bool {
        matches!(
            self,
            Self::PartialFailure | Self::Failed | Self::TimedOut | Self::BlockedGuardrail
        )
    }
}

str_enum!(pub enum TargetRunStatus {
    Succeeded => "succeeded",
    Failed => "failed",
    TimedOut => "timed_out",
    AuthRequired => "auth_required",
    PendingChangeBlocked => "pending_change_blocked",
    ProdBlocked => "prod_blocked",
    DryRun => "dry_run",
});

fn default_keep_last() -> u32 {
    10
}

fn default_lookback_hours() -> u32 {
    24
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum JobAction {
    Snippet {
        snippet_id: Uuid,
        #[serde(default)]
        params: HashMap<String, String>,
    },
    Command {
        command: String,
        #[serde(default)]
        shell: Option<String>,
    },
    InventorySync {
        #[serde(default)]
        source_ids: Vec<Uuid>,
    },
    PqcAudit {
        #[serde(default)]
        fail_on_classical: bool,
        #[serde(default)]
        include_local_audit: bool,
    },
    VaultBackup {
        #[serde(default)]
        output_dir: Option<PathBuf>,
        #[serde(default = "default_keep_last")]
        keep_last: u32,
        #[serde(default)]
        encrypt_export: bool,
    },
    TunnelHealth {
        #[serde(default)]
        tunnel_ids: Vec<Uuid>,
        #[serde(default)]
        auto_restart: bool,
    },
    AiSummary {
        #[serde(default = "default_lookback_hours")]
        lookback_hours: u32,
        #[serde(default = "default_true")]
        include_pqc: bool,
        #[serde(default = "default_true")]
        include_failed_runs: bool,
        #[serde(default)]
        use_llm: bool,
    },
}

impl JobAction {
    pub const fn kind(&self) -> ActionKind {
        match self {
            Self::Snippet { .. } => ActionKind::Snippet,
            Self::Command { .. } => ActionKind::Command,
            Self::InventorySync { .. } => ActionKind::InventorySync,
            Self::PqcAudit { .. } => ActionKind::PqcAudit,
            Self::VaultBackup { .. } => ActionKind::VaultBackup,
            Self::TunnelHealth { .. } => ActionKind::TunnelHealth,
            Self::AiSummary { .. } => ActionKind::AiSummary,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum TargetSelector {
    Hosts(Vec<Uuid>),
    Tag(String),
    Group(String),
    AllHosts,
    WorkspaceLocal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifyPolicy {
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub on_failure: bool,
    pub on_success: bool,
    #[serde(default = "default_true")]
    pub desktop_notify: bool,
    #[serde(default = "default_true")]
    pub in_app_toast: bool,
    pub preset: WebhookPreset,
    /// Metadata reference only (e.g. `"scheduler:webhook:<job_id>"`), never a raw secret.
    pub secret_ref: Option<String>,
    pub allow_localhost: bool,
}

impl Default for NotifyPolicy {
    fn default() -> Self {
        Self {
            enabled: false,
            on_failure: true,
            on_success: false,
            desktop_notify: true,
            in_app_toast: true,
            preset: WebhookPreset::default(),
            secret_ref: None,
            allow_localhost: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledJob {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub schedule_kind: ScheduleKind,
    pub schedule_expr: String,
    pub timezone: ScheduleTimezone,
    pub next_run_at: Option<DateTime<Utc>>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub action: JobAction,
    pub target: TargetSelector,
    pub allow_prod: bool,
    pub allow_destructive: bool,
    pub concurrency_policy: ConcurrencyPolicy,
    pub missed_run_policy: MissedRunPolicy,
    pub timeout_secs: u64,
    pub max_retries: u32,
    pub retry_backoff_secs: u64,
    pub ai_analysis_mode: AiAnalysisMode,
    pub notify: NotifyPolicy,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRun {
    pub id: Uuid,
    pub job_id: Uuid,
    pub trigger_kind: TriggerKind,
    pub status: RunStatus,
    pub attempt: u32,
    pub runner_id: String,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub duration_ms: Option<i64>,
    pub summary: String,
    pub ai_diagnosis: Option<ErrorDiagnosisResult>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleRunTarget {
    pub id: Uuid,
    pub run_id: Uuid,
    pub target_name: String,
    pub connection_id: Option<Uuid>,
    pub status: TargetRunStatus,
    pub exit_code: Option<i32>,
    pub duration_ms: Option<i64>,
    pub stdout_text: String,
    pub stderr_text: String,
    pub truncated: bool,
}

/// True when the environment name or any connection tag marks this host as production.
pub fn is_prod_connection(conn: &Connection, env_name: &str) -> bool {
    let env = env_name.trim();
    env.eq_ignore_ascii_case("prod")
        || env.eq_ignore_ascii_case("production")
        || conn.tags.iter().any(|t| {
            let tag = t.trim();
            tag.eq_ignore_ascii_case("prod") || tag.eq_ignore_ascii_case("production")
        })
}

/// Strip ANSI escape sequences and cap UTF-8 output cleanly at `<= max_bytes`.
pub fn cap_and_strip_output(raw: &[u8], max_bytes: usize) -> (String, bool) {
    let decoded = String::from_utf8_lossy(raw);
    let stripped = strip_ansi_escapes(&decoded);
    if stripped.len() <= max_bytes {
        return (stripped, false);
    }
    let mut end = max_bytes;
    while end > 0 && !stripped.is_char_boundary(end) {
        end -= 1;
    }
    (stripped[..end].to_string(), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enums_roundtrip_str_and_serde() {
        assert_eq!(ScheduleKind::parse("CRON"), Some(ScheduleKind::Cron));
        assert_eq!(ScheduleTimezone::default(), ScheduleTimezone::Local);
        assert_eq!(ConcurrencyPolicy::default(), ConcurrencyPolicy::Skip);
        assert_eq!(MissedRunPolicy::default(), MissedRunPolicy::Skip);
        assert_eq!(AiAnalysisMode::default(), AiAnalysisMode::Off);
        assert_eq!(WebhookPreset::default(), WebhookPreset::GenericJson);

        for preset in SchedulePreset::ALL {
            assert_eq!(SchedulePreset::parse(preset.as_str()), Some(preset));
            assert!(!preset.cron_expr().is_empty());
            assert!(!preset.label().is_empty());
        }
        assert_eq!(
            SchedulePreset::parse("@daily"),
            Some(SchedulePreset::Daily0200)
        );
        assert_eq!(
            ActionKind::parse("inventory_sync"),
            Some(ActionKind::InventorySync)
        );
        assert_eq!(
            TargetRunStatus::parse("prod_blocked"),
            Some(TargetRunStatus::ProdBlocked)
        );
        assert_eq!(
            TriggerKind::parse("wake_catchup"),
            Some(TriggerKind::WakeCatchup)
        );
        assert_eq!(
            serde_json::to_string(&RunStatus::PartialFailure).unwrap(),
            "\"partial_failure\""
        );
    }

    #[test]
    fn run_status_predicates_match_contract() {
        assert!(!RunStatus::Queued.is_terminal());
        assert!(!RunStatus::Running.is_terminal());
        assert!(RunStatus::Succeeded.is_terminal());
        assert!(RunStatus::Cancelled.is_terminal());
        assert!(RunStatus::SkippedOverlap.is_terminal());
        assert!(!RunStatus::Succeeded.is_failure());
        assert!(!RunStatus::Cancelled.is_failure());
        assert!(!RunStatus::SkippedOverlap.is_failure());
        assert!(RunStatus::PartialFailure.is_failure());
        assert!(RunStatus::Failed.is_failure());
        assert!(RunStatus::TimedOut.is_failure());
        assert!(RunStatus::BlockedGuardrail.is_failure());
    }

    #[test]
    fn payloads_serialize_with_tagged_json_and_defaults() {
        let backup: JobAction = serde_json::from_str(r#"{"kind":"vault_backup"}"#).unwrap();
        assert_eq!(backup.kind(), ActionKind::VaultBackup);
        assert!(matches!(
            backup,
            JobAction::VaultBackup {
                keep_last: 10,
                encrypt_export: false,
                ..
            }
        ));
        let summary: JobAction = serde_json::from_str(r#"{"kind":"ai_summary"}"#).unwrap();
        assert!(matches!(
            summary,
            JobAction::AiSummary {
                lookback_hours: 24,
                include_pqc: true,
                include_failed_runs: true,
                use_llm: false
            }
        ));
        let tag_target: TargetSelector =
            serde_json::from_str(r#"{"kind":"tag","value":"web"}"#).unwrap();
        assert_eq!(tag_target, TargetSelector::Tag("web".into()));
        let notify: NotifyPolicy = serde_json::from_str("{}").unwrap();
        assert_eq!(notify, NotifyPolicy::default());
        assert!(!notify.enabled && notify.on_failure && notify.desktop_notify);
    }

    #[test]
    fn prod_detection_checks_env_and_tags() {
        let mut conn = Connection::new("app".into(), "10.0.0.1".into(), "ops".into(), 22);
        assert!(!is_prod_connection(&conn, "staging"));
        assert!(is_prod_connection(&conn, "PROD"));
        assert!(is_prod_connection(&conn, "production"));
        conn.tags.push("Production".into());
        assert!(is_prod_connection(&conn, "dev"));
    }

    #[test]
    fn cap_and_strip_output_strips_ansi_and_respects_utf8_boundaries() {
        let ansi = b"\x1b[31merror:\x1b[0m \x1b]0;title\x07boom";
        assert_eq!(
            cap_and_strip_output(ansi, 1024),
            ("error: boom".to_string(), false)
        );
        let multi = "ab🦀cd".as_bytes();
        let (cut, truncated) = cap_and_strip_output(multi, 4);
        assert!(truncated);
        assert_eq!(cut, "ab");
        assert_eq!(cap_and_strip_output(b"hello", 0), (String::new(), true));
    }
}
