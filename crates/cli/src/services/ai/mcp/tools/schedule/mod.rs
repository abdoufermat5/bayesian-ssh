//! Policy-gated scheduler MCP tools: `schedule_list`, `schedule_get`,
//! `schedule_history`, `schedule_create`, `schedule_toggle`, `schedule_trigger`.

mod read;
mod write;

pub(super) use read::{schedule_get, schedule_history, schedule_list};
pub(super) use write::{schedule_create, schedule_toggle, schedule_trigger};

use super::convert::to_value;
use super::outputs::{ScheduleDiagnosisOut, ScheduleRunOut, ScheduleRunTargetOut};
use crate::database::Database;
use crate::models::{ScheduleRun, ScheduleRunTarget, ScheduledJob};
use crate::services::ai::mcp::context::{RunContext, ToolError, ToolResult, merge_redactions};
use crate::services::ai::mcp::util::sha256_hex;
use crate::services::ai::types::{Profile, Redaction, ToolCall};
use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;
use serde_json::Value;
use std::fmt::Display;

struct Redact<'a>(&'a RunContext, Vec<Vec<Redaction>>);

impl<'a> Redact<'a> {
    fn text(&mut self, s: &str) -> String {
        let (clean, r) = self.0.deps.redactor.redact(s);
        if !r.is_empty() {
            self.1.push(r);
        }
        clean
    }

    fn value(&mut self, v: &mut Value) {
        let r = self.0.redact_value(v);
        if !r.is_empty() {
            self.1.push(r);
        }
    }

    fn finish(self) -> Vec<Redaction> {
        merge_redactions(self.1)
    }
}

fn fail<E: Display>(ctx: &str) -> impl FnOnce(E) -> ToolError + '_ {
    move |e| ToolError::Failed(format!("{ctx}: {e}"))
}

fn inv<E: Display>(ctx: &str) -> impl FnOnce(E) -> ToolError + '_ {
    move |e| ToolError::Invalid(format!("{ctx}: {e}"))
}

fn ts(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn open_db(ctx: &RunContext) -> Result<Database, ToolError> {
    Database::new(&ctx.config).map_err(fail("open database"))
}

fn non_empty(raw: &str, label: &str) -> Result<String, ToolError> {
    let s = raw.trim().to_string();
    if s.is_empty() {
        return Err(ToolError::Invalid(format!("{label} must not be empty")));
    }
    Ok(s)
}

fn load_job(db: &Database, raw: &str) -> Result<ScheduledJob, ToolError> {
    let job_ref = non_empty(raw, "job")?;
    db.scheduled_job(&job_ref)
        .map_err(fail("load scheduled job"))?
        .ok_or_else(|| ToolError::Invalid(format!("scheduled job '{job_ref}' not found")))
}

fn check_write(ctx: &RunContext, call: &ToolCall, consume: bool) -> Result<(), ToolError> {
    if ctx.policy.profile == Profile::Observe {
        return Err(ctx.deny_call(
            call,
            "profile.observe: the observe profile cannot change anything or modify schedules",
        ));
    }
    if consume {
        ctx.consume_change()?;
    }
    Ok(())
}

fn emit_out<T: Serialize>(
    ctx: &RunContext,
    call: &ToolCall,
    out: T,
    redactions: Vec<Redaction>,
) -> ToolResult {
    let val = to_value(out)?;
    let digest = sha256_hex(serde_json::to_string(&val).unwrap_or_default().as_bytes());
    ctx.emit_result(call, None, digest, redactions, None);
    Ok(val)
}

fn parse_opt<T>(
    raw: Option<&str>,
    def: T,
    f: fn(&str) -> Option<T>,
    k: &str,
) -> Result<T, ToolError> {
    raw.map_or(Ok(def), |s| {
        f(s).ok_or_else(|| ToolError::Invalid(format!("invalid {k} '{s}'")))
    })
}

fn format_targets(
    targets: Vec<ScheduleRunTarget>,
    rc: &mut Redact<'_>,
) -> Vec<ScheduleRunTargetOut> {
    targets
        .into_iter()
        .map(|t| ScheduleRunTargetOut {
            target_name: rc.text(&t.target_name),
            connection_id: t.connection_id.map(|id| id.to_string()),
            status: t.status.as_str().to_string(),
            exit_code: t.exit_code,
            duration_ms: t.duration_ms,
            untrusted_stdout: rc.text(&t.stdout_text),
            untrusted_stderr: rc.text(&t.stderr_text),
            truncated: t.truncated,
        })
        .collect()
}

fn format_run(run: ScheduleRun, rc: &mut Redact<'_>) -> ScheduleRunOut {
    let ai_diagnosis = run.ai_diagnosis.map(|d| ScheduleDiagnosisOut {
        root_cause: rc.text(&d.root_cause),
        explanation: rc.text(&d.explanation),
        suggested_fix: d.suggested_fix.as_deref().map(|s| rc.text(s)),
        risk_level: d.risk_level,
    });
    ScheduleRunOut {
        id: run.id.to_string(),
        job_id: run.job_id.to_string(),
        trigger_kind: run.trigger_kind.as_str().to_string(),
        status: run.status.as_str().to_string(),
        attempt: run.attempt,
        runner_id: rc.text(&run.runner_id),
        started_at: ts(run.started_at),
        finished_at: run.finished_at.map(ts),
        duration_ms: run.duration_ms,
        summary: rc.text(&run.summary),
        ai_diagnosis,
        error_message: run.error_message.as_deref().map(|s| rc.text(s)),
    }
}
