//! Edit command handler for `bssh schedule edit`.

use anyhow::{Result, anyhow, bail};
use chrono::Utc;

use super::crud::{parse_kv_params, resolve_host_ids, resolve_source_ids, resolve_tunnel_ids};
use crate::cli::parser::ScheduleEditArgs;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{JobAction, ScheduleKind, ScheduledJob, TargetSelector};
use crate::services::scheduler::{cron, notify};
use crate::services::snippet::render_snippet;
use crate::ui::{Glyph, Style, Tone};

pub(super) fn execute_edit(
    db: &Database,
    config: &AppConfig,
    args: ScheduleEditArgs,
) -> Result<()> {
    if !has_any_edit_flag(&args) {
        bail!("No changes specified. Pass at least one field flag to `bssh schedule edit`.");
    }
    let mut job = db
        .scheduled_job(&args.target_job)?
        .ok_or_else(|| anyhow!("Scheduled job '{}' not found", args.target_job))?;
    let now = Utc::now();

    if let Some(ref new_name) = args.name {
        let trimmed = new_name.trim().to_string();
        if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
            bail!("Scheduled job name must be non-empty and contain no control characters");
        }
        job.name = trimmed;
    }
    if let Some(ref desc) = args.description {
        job.description = desc.trim().to_string();
    }

    apply_schedule_edits(&mut job, &args, now)?;
    apply_action_edits(db, &mut job, &args)?;
    apply_target_edits(db, &mut job, &args)?;

    if let Some(v) = args.allow_prod {
        job.allow_prod = v;
    }
    if let Some(v) = args.allow_destructive {
        job.allow_destructive = v;
    }
    if let Some(v) = args.concurrency {
        job.concurrency_policy = v;
    }
    if let Some(v) = args.missed {
        job.missed_run_policy = v;
    }
    if let Some(v) = args.timeout {
        job.timeout_secs = v;
    }
    if let Some(v) = args.retries {
        job.max_retries = v;
    }
    if let Some(v) = args.backoff {
        job.retry_backoff_secs = v;
    }
    if let Some(v) = args.ai_mode {
        job.ai_analysis_mode = v;
    }
    apply_notify_edits(config, &mut job, &args)?;

    job.updated_at = now;
    db.update_scheduled_job(&job)?;

    let style = Style::terminal();
    println!(
        "{} Updated scheduled job {} ({})",
        style.mark(Glyph::Ok),
        style.paint(Tone::Strong, &job.name),
        cron::describe_human(job.schedule_kind, &job.schedule_expr, job.timezone),
    );
    Ok(())
}

fn apply_schedule_edits(
    job: &mut ScheduledJob,
    args: &ScheduleEditArgs,
    now: chrono::DateTime<Utc>,
) -> Result<()> {
    let mut changed = false;
    if let Some(ref expr) = args.cron {
        job.schedule_kind = ScheduleKind::Cron;
        job.schedule_expr = cron::normalize_schedule_input(ScheduleKind::Cron, expr, now)?;
        changed = true;
    } else if let Some(preset) = args.preset {
        job.schedule_kind = ScheduleKind::Preset;
        job.schedule_expr = preset.as_str().to_string();
        changed = true;
    } else if let Some(ref at) = args.at {
        job.schedule_kind = ScheduleKind::Once;
        job.schedule_expr = cron::normalize_schedule_input(ScheduleKind::Once, at, now)?;
        changed = true;
    }
    if let Some(tz) = args.tz {
        job.timezone = tz;
        changed = true;
    }
    if changed && job.enabled {
        let next = cron::next_run_after(job.schedule_kind, &job.schedule_expr, job.timezone, now)?;
        if job.schedule_kind == ScheduleKind::Once && next.is_none() {
            bail!("One-shot schedule '{}' is in the past", job.schedule_expr);
        }
        job.next_run_at = next;
    }
    Ok(())
}

fn apply_action_edits(
    db: &Database,
    job: &mut ScheduledJob,
    args: &ScheduleEditArgs,
) -> Result<()> {
    if let Some(ref snip_ref) = args.snippet {
        let snip = db
            .snippet(snip_ref)?
            .ok_or_else(|| anyhow!("Snippet '{snip_ref}' not found"))?;
        let params = parse_kv_params(&args.param)?;
        render_snippet(&snip, &params)?;
        job.action = JobAction::Snippet {
            snippet_id: snip.id,
            params,
        };
    } else if let Some(ref cmd) = args.cmd {
        if cmd.trim().is_empty() {
            bail!("--cmd command must not be empty");
        }
        job.action = JobAction::Command {
            command: cmd.clone(),
            shell: args.shell.clone(),
        };
    } else if args.sync {
        job.action = JobAction::InventorySync {
            source_ids: resolve_source_ids(db, &args.source)?,
        };
    } else if args.pqc_audit {
        job.action = JobAction::PqcAudit {
            fail_on_classical: args.fail_on_classical.unwrap_or(false),
            include_local_audit: args.include_local_audit.unwrap_or(false),
        };
    } else if args.backup {
        job.action = JobAction::VaultBackup {
            output_dir: args.output_dir.clone(),
            keep_last: args.keep_last.unwrap_or(10),
            encrypt_export: args.encrypt_export.unwrap_or(false),
        };
    } else if args.tunnel_health {
        job.action = JobAction::TunnelHealth {
            tunnel_ids: resolve_tunnel_ids(db, &args.tunnel)?,
            auto_restart: args.auto_restart.unwrap_or(false),
        };
    } else if args.ai_summary {
        job.action = JobAction::AiSummary {
            lookback_hours: args.lookback_hours.unwrap_or(24),
            include_pqc: true,
            include_failed_runs: true,
            use_llm: args.use_llm.unwrap_or(false),
        };
    } else {
        update_existing_action_options(db, &mut job.action, args)?;
    }
    Ok(())
}

fn update_existing_action_options(
    db: &Database,
    action: &mut JobAction,
    args: &ScheduleEditArgs,
) -> Result<()> {
    match action {
        JobAction::Snippet { snippet_id, params } if !args.param.is_empty() => {
            let updates = parse_kv_params(&args.param)?;
            params.extend(updates);
            if let Some(snip) = db.snippet(&snippet_id.to_string())? {
                render_snippet(&snip, params)?;
            }
        }
        JobAction::Command { shell, .. } if args.shell.is_some() => {
            *shell = args.shell.clone().filter(|s| !s.trim().is_empty());
        }
        JobAction::InventorySync { source_ids } if !args.source.is_empty() => {
            *source_ids = resolve_source_ids(db, &args.source)?;
        }
        JobAction::PqcAudit {
            fail_on_classical,
            include_local_audit,
        } => {
            if let Some(v) = args.fail_on_classical {
                *fail_on_classical = v;
            }
            if let Some(v) = args.include_local_audit {
                *include_local_audit = v;
            }
        }
        JobAction::VaultBackup {
            output_dir,
            keep_last,
            encrypt_export,
        } => {
            if let Some(ref dir) = args.output_dir {
                *output_dir = Some(dir.clone());
            }
            if let Some(k) = args.keep_last {
                *keep_last = k;
            }
            if let Some(enc) = args.encrypt_export {
                *encrypt_export = enc;
            }
        }
        JobAction::TunnelHealth {
            tunnel_ids,
            auto_restart,
        } => {
            if !args.tunnel.is_empty() {
                *tunnel_ids = resolve_tunnel_ids(db, &args.tunnel)?;
            }
            if let Some(v) = args.auto_restart {
                *auto_restart = v;
            }
        }
        JobAction::AiSummary {
            lookback_hours,
            use_llm,
            ..
        } => {
            if let Some(h) = args.lookback_hours {
                *lookback_hours = h;
            }
            if let Some(v) = args.use_llm {
                *use_llm = v;
            }
        }
        _ => {}
    }
    Ok(())
}

fn apply_target_edits(
    db: &Database,
    job: &mut ScheduledJob,
    args: &ScheduleEditArgs,
) -> Result<()> {
    if !args.host.is_empty() {
        job.target = TargetSelector::Hosts(resolve_host_ids(db, &args.host)?);
    } else if let Some(ref tag) = args.tag {
        let t = tag.trim();
        if t.is_empty() {
            bail!("--tag must not be empty");
        }
        job.target = TargetSelector::Tag(t.to_string());
    } else if let Some(ref group) = args.group {
        let g = group.trim();
        if g.is_empty() {
            bail!("--group must not be empty");
        }
        job.target = TargetSelector::Group(g.to_string());
    } else if args.all {
        job.target = TargetSelector::AllHosts;
    } else if args.local {
        job.target = TargetSelector::WorkspaceLocal;
    }

    if job.target == TargetSelector::WorkspaceLocal
        && matches!(
            job.action,
            JobAction::Snippet { .. } | JobAction::Command { .. }
        )
    {
        bail!("SSH actions (--snippet / --cmd) cannot use --local target");
    }
    Ok(())
}

fn apply_notify_edits(
    config: &AppConfig,
    job: &mut ScheduledJob,
    args: &ScheduleEditArgs,
) -> Result<()> {
    if let Some(preset) = args.webhook_preset {
        job.notify.preset = preset;
    }
    if let Some(v) = args.allow_localhost {
        job.notify.allow_localhost = v;
    }
    if let Some(v) = args.notify_on_failure {
        job.notify.on_failure = v;
    }
    if let Some(v) = args.notify_on_success {
        job.notify.on_success = v;
    }
    if let Some(v) = args.desktop_notify {
        job.notify.desktop_notify = v;
    }
    if let Some(v) = args.notify_enabled {
        job.notify.enabled = v;
    }

    if args.clear_webhook {
        notify::delete_webhook_secret(config, job.id)?;
        job.notify.secret_ref = None;
        if args.notify_enabled.is_none() {
            job.notify.enabled = false;
        }
        return Ok(());
    }

    if let Some(ref url) = args.webhook {
        notify::validate_webhook_url(url, job.notify.allow_localhost)?;
        notify::store_webhook_secret(config, job.id, Some(url), args.webhook_bearer.as_deref())?;
        job.notify.secret_ref = Some(notify::webhook_secret_ref(job.id));
        if args.notify_enabled.is_none() {
            job.notify.enabled = true;
        }
        return Ok(());
    }

    if args.allow_localhost == Some(false)
        && let (Some(existing_url), _) = notify::load_webhook_secret(config, job.id)?
    {
        notify::validate_webhook_url(&existing_url, false)?;
    }

    if let Some(ref bearer) = args.webhook_bearer {
        let (existing_url, _) = notify::load_webhook_secret(config, job.id)?;
        if existing_url.is_none() {
            bail!(
                "Cannot set --webhook-bearer without a configured webhook URL; pass --webhook <URL>"
            );
        }
        notify::store_webhook_secret(config, job.id, None, Some(bearer))?;
    }
    Ok(())
}

fn has_any_edit_flag(args: &ScheduleEditArgs) -> bool {
    args.name.is_some()
        || args.description.is_some()
        || args.cron.is_some()
        || args.preset.is_some()
        || args.at.is_some()
        || args.tz.is_some()
        || args.snippet.is_some()
        || args.cmd.is_some()
        || args.sync
        || args.pqc_audit
        || args.backup
        || args.tunnel_health
        || args.ai_summary
        || !args.param.is_empty()
        || args.shell.is_some()
        || !args.source.is_empty()
        || args.fail_on_classical.is_some()
        || args.include_local_audit.is_some()
        || args.output_dir.is_some()
        || args.keep_last.is_some()
        || args.encrypt_export.is_some()
        || !args.tunnel.is_empty()
        || args.auto_restart.is_some()
        || args.lookback_hours.is_some()
        || args.use_llm.is_some()
        || !args.host.is_empty()
        || args.tag.is_some()
        || args.group.is_some()
        || args.all
        || args.local
        || args.allow_prod.is_some()
        || args.allow_destructive.is_some()
        || args.concurrency.is_some()
        || args.missed.is_some()
        || args.timeout.is_some()
        || args.retries.is_some()
        || args.backoff.is_some()
        || args.ai_mode.is_some()
        || args.webhook.is_some()
        || args.clear_webhook
        || args.webhook_preset.is_some()
        || args.webhook_bearer.is_some()
        || args.allow_localhost.is_some()
        || args.notify_enabled.is_some()
        || args.notify_on_failure.is_some()
        || args.notify_on_success.is_some()
        || args.desktop_notify.is_some()
}
