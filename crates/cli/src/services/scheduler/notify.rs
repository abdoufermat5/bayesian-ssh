//! Scheduler notification dispatch (desktop notifications and webhook delivery).

use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::Utc;
use reqwest::header::AUTHORIZATION;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::config::AppConfig;
use crate::models::{
    RunStatus, ScheduleRun, ScheduleRunTarget, ScheduledJob, TargetRunStatus, TriggerKind,
    WebhookPreset,
};
use crate::services::ai::approval::desktop_notify;
use crate::services::inventory::secrets::SourceSecretStore;

/// Secret store field name for a job's webhook URL.
pub const WEBHOOK_URL_FIELD: &str = "webhook_url";
/// Secret store field name for a job's optional webhook bearer token.
pub const WEBHOOK_BEARER_FIELD: &str = "webhook_bearer";

const WEBHOOK_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_ERROR_BODY_CHARS: usize = 256;

/// Metadata secret reference string stored in `NotifyPolicy.secret_ref`.
#[must_use]
pub fn webhook_secret_ref(job_id: Uuid) -> String {
    format!("scheduler:webhook:{job_id}")
}

/// Validate a webhook URL, enforcing HTTPS except for explicitly allowed loopback HTTP.
pub fn validate_webhook_url(raw: &str, allow_localhost: bool) -> Result<reqwest::Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        bail!("webhook URL must be non-empty and contain no control characters or whitespace");
    }
    let parsed = reqwest::Url::parse(trimmed).context("invalid webhook URL")?;
    let host = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| anyhow::anyhow!("webhook URL must include a valid host"))?;
    let is_loopback = matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "::1" | "[::1]" | "localhost"
    );
    match parsed.scheme() {
        "https" => Ok(parsed),
        "http" if allow_localhost && is_loopback => Ok(parsed),
        "http" => bail!("refusing insecure http:// webhook URL for host '{host}'"),
        other => bail!("unsupported webhook URL scheme '{other}' (expected https or http)"),
    }
}

/// Persist optional webhook URL and bearer token in [`SourceSecretStore`] for `job_id`.
pub fn store_webhook_secret(
    config: &AppConfig,
    job_id: Uuid,
    webhook_url: Option<&str>,
    webhook_bearer: Option<&str>,
) -> Result<()> {
    let store = SourceSecretStore::for_config(config);
    store_in(&store, job_id, webhook_url, webhook_bearer)
}

fn store_in(
    store: &SourceSecretStore,
    job_id: Uuid,
    webhook_url: Option<&str>,
    webhook_bearer: Option<&str>,
) -> Result<()> {
    for (field, value) in [
        (WEBHOOK_URL_FIELD, webhook_url),
        (WEBHOOK_BEARER_FIELD, webhook_bearer),
    ] {
        let Some(trimmed) = value.map(str::trim) else {
            continue;
        };
        if !trimmed.is_empty() {
            store.set(job_id, field, trimmed)?;
        } else if store.get(job_id, field)?.is_some() {
            store.set(job_id, field, "")?;
        }
    }
    Ok(())
}

/// Load `(webhook_url, webhook_bearer)` from [`SourceSecretStore`] for `job_id`.
pub fn load_webhook_secret(
    config: &AppConfig,
    job_id: Uuid,
) -> Result<(Option<String>, Option<String>)> {
    load_in(&SourceSecretStore::for_config(config), job_id)
}

fn load_in(store: &SourceSecretStore, job_id: Uuid) -> Result<(Option<String>, Option<String>)> {
    let read = |field| -> Result<Option<String>> {
        Ok(store
            .get(job_id, field)?
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty()))
    };
    Ok((read(WEBHOOK_URL_FIELD)?, read(WEBHOOK_BEARER_FIELD)?))
}

/// Delete all stored webhook secrets associated with `job_id`.
pub fn delete_webhook_secret(config: &AppConfig, job_id: Uuid) -> Result<()> {
    SourceSecretStore::for_config(config).delete_source(job_id)
}

/// Dispatch desktop and/or webhook notifications for a completed job run when enabled.
pub async fn dispatch_notifications(
    config: &AppConfig,
    job: &ScheduledJob,
    run: &ScheduleRun,
    targets: &[ScheduleRunTarget],
) -> Result<()> {
    if !should_dispatch(job, run) {
        return Ok(());
    }
    if job.notify.desktop_notify {
        let (title, body, _) = summarize(job, run, targets, false);
        desktop_notify(&title, &body);
    }
    let (Some(raw_url), bearer) = load_webhook_secret(config, job.id)? else {
        return Ok(());
    };
    deliver_webhook(job, run, targets, false, &raw_url, bearer.as_deref()).await
}

/// Send a synthetic test webhook event using the job's stored webhook secret.
pub async fn send_test_webhook(config: &AppConfig, job: &ScheduledJob) -> Result<()> {
    let (Some(raw_url), bearer) = load_webhook_secret(config, job.id)? else {
        bail!("no webhook URL configured for job '{}'", job.name);
    };
    let now = Utc::now();
    let synthetic = ScheduleRun {
        id: Uuid::new_v4(),
        job_id: job.id,
        trigger_kind: TriggerKind::Manual,
        status: RunStatus::Succeeded,
        attempt: 1,
        runner_id: "test-webhook".to_string(),
        lease_expires_at: None,
        started_at: now,
        finished_at: Some(now),
        duration_ms: Some(0),
        summary: format!("Test webhook notification for scheduled job '{}'", job.name),
        ai_diagnosis: None,
        error_message: None,
    };
    deliver_webhook(job, &synthetic, &[], true, &raw_url, bearer.as_deref()).await
}

async fn deliver_webhook(
    job: &ScheduledJob,
    run: &ScheduleRun,
    targets: &[ScheduleRunTarget],
    is_test: bool,
    raw_url: &str,
    bearer: Option<&str>,
) -> Result<()> {
    let url = validate_webhook_url(raw_url, job.notify.allow_localhost)?;
    let payload = format_webhook_payload(job.notify.preset, job, run, targets, is_test, Some(&url));
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        .timeout(WEBHOOK_TIMEOUT)
        .build()
        .context("building webhook HTTP client")?;
    let mut req = client.post(url.clone()).json(&payload);
    if let Some(token) = bearer.map(str::trim).filter(|t| !t.is_empty()) {
        req = req.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    let resp = req.send().await.with_context(|| {
        format!(
            "sending webhook request to {}",
            url.host_str().unwrap_or("")
        )
    })?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let snippet = truncate_chars(body.trim(), MAX_ERROR_BODY_CHARS);
        if snippet.is_empty() {
            bail!("webhook returned HTTP {status}");
        }
        bail!("webhook returned HTTP {status}: {snippet}");
    }
    Ok(())
}

fn should_dispatch(job: &ScheduledJob, run: &ScheduleRun) -> bool {
    job.notify.enabled
        && ((run.status.is_failure() && job.notify.on_failure)
            || (run.status == RunStatus::Succeeded && job.notify.on_success))
}

fn summarize(
    job: &ScheduledJob,
    run: &ScheduleRun,
    targets: &[ScheduleRunTarget],
    is_test: bool,
) -> (String, String, (usize, usize, usize)) {
    let total = targets.len();
    let ok = targets
        .iter()
        .filter(|t| t.status == TargetRunStatus::Succeeded)
        .count();
    let fail = targets
        .iter()
        .filter(|t| {
            !matches!(
                t.status,
                TargetRunStatus::Succeeded | TargetRunStatus::DryRun
            )
        })
        .count();
    let prefix = if is_test { "[TEST] " } else { "" };
    let title = format!(
        "{prefix}bssh scheduler: {} ({})",
        job.name,
        run.status.as_str()
    );
    let mut parts = Vec::new();
    if !run.summary.trim().is_empty() {
        parts.push(run.summary.trim().to_string());
    }
    if total > 0 {
        parts.push(format!("targets: {ok}/{total} succeeded, {fail} failed"));
    }
    if let Some(err) = run
        .error_message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(format!("error: {err}"));
    }
    if parts.is_empty() {
        parts.push(format!(
            "action={}, trigger={}",
            job.action.kind().as_str(),
            run.trigger_kind.as_str()
        ));
    }
    (title, parts.join(" | "), (total, ok, fail))
}

fn format_webhook_payload(
    preset: WebhookPreset,
    job: &ScheduledJob,
    run: &ScheduleRun,
    targets: &[ScheduleRunTarget],
    is_test: bool,
    url: Option<&reqwest::Url>,
) -> Value {
    let (title, body, (total, ok, fail)) = summarize(job, run, targets, is_test);
    let is_failure = run.status.is_failure();
    match preset {
        WebhookPreset::GenericJson => json!({
            "event": if is_test { "schedule_test" } else { "schedule_run" },
            "job_id": job.id.to_string(),
            "job_name": job.name,
            "action": job.action.kind().as_str(),
            "run_id": run.id.to_string(),
            "trigger": run.trigger_kind.as_str(),
            "status": run.status.as_str(),
            "attempt": run.attempt,
            "started_at": run.started_at.to_rfc3339(),
            "finished_at": run.finished_at.map(|t| t.to_rfc3339()),
            "duration_ms": run.duration_ms,
            "summary": run.summary,
            "error_message": run.error_message,
            "targets_total": total,
            "targets_succeeded": ok,
            "targets_failed": fail,
        }),
        WebhookPreset::Slack => json!({
            "text": format!("{title}\n{body}"),
            "blocks": [
                { "type": "header", "text": { "type": "plain_text", "text": truncate_chars(&title, 150) } },
                { "type": "section", "text": { "type": "mrkdwn", "text": format!("*Action:* `{}` | *Trigger:* `{}`\n{body}", job.action.kind().as_str(), run.trigger_kind.as_str()) } }
            ]
        }),
        WebhookPreset::Discord => json!({
            "content": title,
            "embeds": [{
                "title": truncate_chars(&title, 256),
                "description": truncate_chars(&body, 2000),
                "color": if is_failure { 0xdc3545_u32 } else { 0x2eb886_u32 },
                "timestamp": run.finished_at.unwrap_or(run.started_at).to_rfc3339(),
            }]
        }),
        WebhookPreset::Ntfy => {
            let topic = url
                .and_then(|u| u.path_segments())
                .and_then(|mut s| s.rfind(|p| !p.is_empty()));
            let mut obj = json!({
                "title": title,
                "message": body,
                "priority": if is_failure { 4 } else { 3 },
                "tags": if is_failure { ["warning", "bssh"] } else { ["white_check_mark", "bssh"] },
            });
            if let (Some(topic), Some(map)) = (topic, obj.as_object_mut()) {
                map.insert("topic".to_string(), Value::String(topic.to_string()));
            }
            obj
        }
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!(
            "{}...",
            s.chars().take(max.saturating_sub(3)).collect::<String>()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        AiAnalysisMode, ConcurrencyPolicy, JobAction, MissedRunPolicy, NotifyPolicy, ScheduleKind,
        ScheduleTimezone, TargetSelector,
    };

    fn sample_job(preset: WebhookPreset) -> ScheduledJob {
        let now = Utc::now();
        let id = Uuid::new_v4();
        ScheduledJob {
            id,
            name: "nightly-patch".into(),
            description: String::new(),
            enabled: true,
            schedule_kind: ScheduleKind::Cron,
            schedule_expr: "0 2 * * *".into(),
            timezone: ScheduleTimezone::Utc,
            next_run_at: None,
            last_run_at: None,
            action: JobAction::Command {
                command: "uptime".into(),
                shell: None,
            },
            target: TargetSelector::AllHosts,
            allow_prod: false,
            allow_destructive: false,
            concurrency_policy: ConcurrencyPolicy::Skip,
            missed_run_policy: MissedRunPolicy::Skip,
            timeout_secs: 300,
            max_retries: 0,
            retry_backoff_secs: 30,
            ai_analysis_mode: AiAnalysisMode::Off,
            notify: NotifyPolicy {
                enabled: true,
                desktop_notify: false,
                preset,
                secret_ref: Some(webhook_secret_ref(id)),
                ..NotifyPolicy::default()
            },
            created_at: now,
            updated_at: now,
        }
    }

    fn sample_run(job_id: Uuid, status: RunStatus) -> ScheduleRun {
        let now = Utc::now();
        ScheduleRun {
            id: Uuid::new_v4(),
            job_id,
            trigger_kind: TriggerKind::Scheduled,
            status,
            attempt: 1,
            runner_id: "runner-1".into(),
            lease_expires_at: None,
            started_at: now,
            finished_at: Some(now),
            duration_ms: Some(420),
            summary: "1 succeeded, 1 failed".into(),
            ai_diagnosis: None,
            error_message: status.is_failure().then(|| "exit code 1".into()),
        }
    }

    #[test]
    fn validate_webhook_url_enforces_https_and_localhost_policy() {
        assert!(validate_webhook_url("https://hooks.example.com/abc", false).is_ok());
        assert!(validate_webhook_url("  https://ntfy.sh/bssh-ops  ", false).is_ok());
        for bad in [
            "",
            "ftp://e.com/h",
            "file:///etc/passwd",
            "https://a.com/x y",
            "http://e.com/h",
            "http://localhost.evil.com/h",
        ] {
            assert!(validate_webhook_url(bad, true).is_err(), "{bad}");
        }
        for local in [
            "http://127.0.0.1:8080/h",
            "http://localhost:9000/h",
            "http://LOCALHOST/h",
            "http://[::1]:8080/h",
        ] {
            assert!(validate_webhook_url(local, false).is_err());
            assert!(validate_webhook_url(local, true).is_ok());
        }
    }

    #[test]
    fn webhook_secret_store_roundtrip_update_and_delete() {
        let temp = tempfile::tempdir().expect("tempdir");
        let store = SourceSecretStore::with_dir(temp.path().join("creds"), false);
        let id = Uuid::new_v4();
        assert_eq!(webhook_secret_ref(id), format!("scheduler:webhook:{id}"));
        assert_eq!(load_in(&store, id).unwrap(), (None, None));
        let url = Some("https://hooks.example.com/1".to_string());
        store_in(&store, id, url.as_deref(), Some("tok-1")).unwrap();
        assert_eq!(
            load_in(&store, id).unwrap(),
            (url.clone(), Some("tok-1".into()))
        );
        store_in(&store, id, None, Some("tok-2")).unwrap();
        assert_eq!(
            load_in(&store, id).unwrap(),
            (url.clone(), Some("tok-2".into()))
        );
        store_in(&store, id, None, Some("")).unwrap();
        assert_eq!(load_in(&store, id).unwrap(), (url, None));
        store.delete_source(id).unwrap();
        assert_eq!(load_in(&store, id).unwrap(), (None, None));
    }

    #[test]
    fn payload_formatting_covers_all_four_presets() {
        let job = sample_job(WebhookPreset::GenericJson);
        let run = sample_run(job.id, RunStatus::Failed);
        let targets = vec![ScheduleRunTarget {
            id: Uuid::new_v4(),
            run_id: run.id,
            target_name: "web-01".into(),
            connection_id: None,
            status: TargetRunStatus::Failed,
            exit_code: Some(1),
            duration_ms: Some(100),
            stdout_text: String::new(),
            stderr_text: "boom".into(),
            truncated: false,
        }];
        let fmt = |p, t, u| format_webhook_payload(p, &job, &run, &targets, t, u);
        let g = fmt(WebhookPreset::GenericJson, false, None);
        assert_eq!(
            (
                g["event"].as_str(),
                g["job_name"].as_str(),
                g["status"].as_str()
            ),
            (Some("schedule_run"), Some("nightly-patch"), Some("failed"))
        );
        assert_eq!(
            (g["targets_total"].as_u64(), g["targets_failed"].as_u64()),
            (Some(1), Some(1))
        );
        let s = fmt(WebhookPreset::Slack, false, None);
        assert!(s["text"].as_str().unwrap().contains("nightly-patch"));
        assert_eq!(s["blocks"][0]["type"], "header");
        let d = fmt(WebhookPreset::Discord, false, None);
        assert!(d["content"].as_str().unwrap().contains("failed"));
        assert_eq!(d["embeds"][0]["color"], 0xdc3545);
        let ntfy_url = reqwest::Url::parse("https://ntfy.sh/bssh-alerts").unwrap();
        let n = fmt(WebhookPreset::Ntfy, true, Some(&ntfy_url));
        assert_eq!(
            (n["priority"].as_u64(), n["topic"].as_str()),
            (Some(4), Some("bssh-alerts"))
        );
        assert!(n["title"].as_str().unwrap().starts_with("[TEST] "));
    }

    #[test]
    fn should_dispatch_respects_enabled_and_outcome_flags() {
        let mut job = sample_job(WebhookPreset::GenericJson);
        let failed = sample_run(job.id, RunStatus::Failed);
        let ok = sample_run(job.id, RunStatus::Succeeded);
        assert!(should_dispatch(&job, &failed));
        assert!(!should_dispatch(&job, &ok));
        assert!(!should_dispatch(
            &job,
            &sample_run(job.id, RunStatus::SkippedOverlap)
        ));
        job.notify.on_success = true;
        assert!(should_dispatch(&job, &ok));
        job.notify.enabled = false;
        assert!(!should_dispatch(&job, &failed));
    }
}
