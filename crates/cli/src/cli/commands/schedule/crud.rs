//! CRUD command handlers for `bssh schedule` (`list`, `show`, `add`, `enable`, `disable`, `remove`).

use std::collections::{HashMap, HashSet};

use anyhow::{Result, anyhow, bail};
use chrono::Utc;
use uuid::Uuid;

use super::format;
use crate::cli::parser::ScheduleAddArgs;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{
    JobAction, NotifyPolicy, ScheduleKind, ScheduledJob, SnippetRisk, SourceKind, TargetSelector,
};
use crate::services::scheduler::{cron, notify};
use crate::services::snippet::render_snippet;
use crate::ui::{Glyph, Style, Tone};

pub(super) fn execute_list(db: &Database, json: bool) -> Result<()> {
    let jobs = db.list_scheduled_jobs()?;
    let latest_runs = db.latest_runs_by_job()?;
    if json {
        let items = format::build_job_list_json(&jobs, &latest_runs);
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }
    print!(
        "{}",
        format::render_job_list(&jobs, &latest_runs, &Style::terminal())
    );
    Ok(())
}

pub(super) fn execute_show(db: &Database, target: &str, json: bool) -> Result<()> {
    let job = db
        .scheduled_job(target)?
        .ok_or_else(|| anyhow!("Scheduled job '{target}' not found"))?;
    let now = Utc::now();
    let human = cron::describe_human(job.schedule_kind, &job.schedule_expr, job.timezone);
    let next_runs = if job.enabled {
        cron::next_runs(job.schedule_kind, &job.schedule_expr, job.timezone, now, 5)?
    } else {
        Vec::new()
    };
    let last_run = db.list_schedule_runs(Some(job.id), 1)?.into_iter().next();

    if json {
        let payload = format::build_job_show_json(&job, human, next_runs, last_run);
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }
    print!(
        "{}",
        format::render_job_show(
            &job,
            &human,
            &next_runs,
            last_run.as_ref(),
            &Style::terminal()
        )
    );
    Ok(())
}

pub(super) fn execute_add(db: &Database, config: &AppConfig, args: ScheduleAddArgs) -> Result<()> {
    let name = args.name.trim().to_string();
    if name.is_empty() || name.chars().any(char::is_control) {
        bail!("Scheduled job name must be non-empty and contain no control characters");
    }
    if db.scheduled_job(&name)?.is_some() {
        bail!("Scheduled job '{name}' already exists (use `bssh schedule edit {name}`)");
    }

    let now = Utc::now();
    let (schedule_kind, raw_expr) = match (&args.cron, args.preset, &args.at) {
        (Some(expr), None, None) => (ScheduleKind::Cron, expr.clone()),
        (None, Some(preset), None) => (ScheduleKind::Preset, preset.as_str().to_string()),
        (None, None, Some(at)) => (ScheduleKind::Once, at.clone()),
        _ => bail!("Specify exactly one of --cron, --preset, or --at"),
    };
    let schedule_expr = cron::normalize_schedule_input(schedule_kind, &raw_expr, now)?;
    let computed_next = cron::next_run_after(schedule_kind, &schedule_expr, args.tz, now)?;
    if schedule_kind == ScheduleKind::Once && !args.disabled && computed_next.is_none() {
        bail!("One-shot schedule '{schedule_expr}' is in the past");
    }
    let next_run_at = if args.disabled { None } else { computed_next };

    let (action, destructive_snippet) = resolve_add_action(db, &args)?;
    let target = resolve_add_target(db, &args, &action)?;
    if let Some(ref url) = args.webhook {
        notify::validate_webhook_url(url, args.allow_localhost)?;
    }

    let job_id = Uuid::new_v4();
    let mut notify = NotifyPolicy {
        enabled: args.webhook.is_some(),
        preset: args.webhook_preset,
        allow_localhost: args.allow_localhost,
        ..NotifyPolicy::default()
    };
    if args.webhook.is_some() {
        notify.secret_ref = Some(notify::webhook_secret_ref(job_id));
    }

    let job = ScheduledJob {
        id: job_id,
        name,
        description: args.description.trim().to_string(),
        enabled: !args.disabled,
        schedule_kind,
        schedule_expr,
        timezone: args.tz,
        next_run_at,
        last_run_at: None,
        action,
        target,
        allow_prod: args.allow_prod,
        allow_destructive: args.allow_destructive,
        concurrency_policy: args.concurrency,
        missed_run_policy: args.missed,
        timeout_secs: args.timeout,
        max_retries: args.retries,
        retry_backoff_secs: args.backoff,
        ai_analysis_mode: args.ai_mode,
        notify,
        created_at: now,
        updated_at: now,
    };

    db.add_scheduled_job(&job)?;
    if let Some(ref url) = args.webhook
        && let Err(err) =
            notify::store_webhook_secret(config, job.id, Some(url), args.webhook_bearer.as_deref())
    {
        let _ = db.remove_scheduled_job(&job.id.to_string());
        return Err(err);
    }

    let style = Style::terminal();
    let state_label = if job.enabled { "enabled" } else { "disabled" };
    println!(
        "{} Created scheduled job {} ({}, {})",
        style.mark(Glyph::Ok),
        style.paint(Tone::Strong, &job.name),
        cron::describe_human(job.schedule_kind, &job.schedule_expr, job.timezone),
        state_label
    );
    if let Some(snip_name) = destructive_snippet
        && !job.allow_destructive
    {
        println!(
            "  {} {}",
            style.mark(Glyph::Ask),
            style.paint(
                Tone::Warn,
                &format!(
                    "Snippet '{snip_name}' is marked destructive and will be blocked until --allow-destructive is enabled."
                )
            )
        );
    }
    Ok(())
}

pub(super) fn execute_set_enabled(db: &Database, target: &str, enabled: bool) -> Result<()> {
    let job = db
        .scheduled_job(target)?
        .ok_or_else(|| anyhow!("Scheduled job '{target}' not found"))?;
    let next_run = if enabled {
        let next = cron::next_run_after(
            job.schedule_kind,
            &job.schedule_expr,
            job.timezone,
            Utc::now(),
        )?;
        if job.schedule_kind == ScheduleKind::Once && next.is_none() {
            bail!(
                "One-shot schedule '{}' is in the past; update it with `bssh schedule edit {} --at ...` before enabling",
                job.name,
                job.name
            );
        }
        next
    } else {
        None
    };

    db.set_scheduled_job_enabled(&job.id.to_string(), enabled, next_run)?;
    let style = Style::terminal();
    let verb = if enabled { "Enabled" } else { "Disabled" };
    println!(
        "{} {verb} scheduled job {}",
        style.mark(Glyph::Ok),
        style.paint(Tone::Strong, &job.name)
    );
    Ok(())
}

pub(super) fn execute_remove(db: &Database, config: &AppConfig, target: &str) -> Result<()> {
    let Some(job_id) = db.remove_scheduled_job(target)? else {
        bail!("Scheduled job '{target}' not found");
    };
    notify::delete_webhook_secret(config, job_id)?;

    let style = Style::terminal();
    println!(
        "{} Removed scheduled job {}",
        style.mark(Glyph::Ok),
        style.paint(Tone::Strong, target)
    );
    Ok(())
}

fn resolve_add_action(
    db: &Database,
    args: &ScheduleAddArgs,
) -> Result<(JobAction, Option<String>)> {
    if let Some(ref snip_ref) = args.snippet {
        let snip = db
            .snippet(snip_ref)?
            .ok_or_else(|| anyhow!("Snippet '{snip_ref}' not found"))?;
        let params = parse_kv_params(&args.param)?;
        render_snippet(&snip, &params)?;
        let warn_name = (snip.risk == SnippetRisk::Destructive).then_some(snip.name);
        return Ok((
            JobAction::Snippet {
                snippet_id: snip.id,
                params,
            },
            warn_name,
        ));
    }
    if let Some(ref command) = args.cmd {
        if command.trim().is_empty() {
            bail!("--cmd command must not be empty");
        }
        return Ok((
            JobAction::Command {
                command: command.clone(),
                shell: args.shell.clone(),
            },
            None,
        ));
    }
    if args.sync {
        let source_ids = resolve_source_ids(db, &args.source)?;
        return Ok((JobAction::InventorySync { source_ids }, None));
    }
    if args.pqc_audit {
        return Ok((
            JobAction::PqcAudit {
                fail_on_classical: args.fail_on_classical,
                include_local_audit: args.include_local_audit,
            },
            None,
        ));
    }
    if args.backup {
        return Ok((
            JobAction::VaultBackup {
                output_dir: args.output_dir.clone(),
                keep_last: args.keep_last.unwrap_or(10),
                encrypt_export: args.encrypt_export,
            },
            None,
        ));
    }
    if args.tunnel_health {
        let tunnel_ids = resolve_tunnel_ids(db, &args.tunnel)?;
        return Ok((
            JobAction::TunnelHealth {
                tunnel_ids,
                auto_restart: args.auto_restart,
            },
            None,
        ));
    }
    if args.ai_summary {
        return Ok((
            JobAction::AiSummary {
                lookback_hours: args.lookback_hours.unwrap_or(24),
                include_pqc: true,
                include_failed_runs: true,
                use_llm: args.use_llm,
            },
            None,
        ));
    }
    bail!("Specify an action flag")
}

fn resolve_add_target(
    db: &Database,
    args: &ScheduleAddArgs,
    action: &JobAction,
) -> Result<TargetSelector> {
    if !args.host.is_empty() {
        return Ok(TargetSelector::Hosts(resolve_host_ids(db, &args.host)?));
    }
    if let Some(ref tag) = args.tag {
        let t = tag.trim();
        if t.is_empty() {
            bail!("--tag must not be empty");
        }
        return Ok(TargetSelector::Tag(t.to_string()));
    }
    if let Some(ref group) = args.group {
        let g = group.trim();
        if g.is_empty() {
            bail!("--group must not be empty");
        }
        return Ok(TargetSelector::Group(g.to_string()));
    }
    if args.all {
        return Ok(TargetSelector::AllHosts);
    }
    if args.local {
        if matches!(
            action,
            JobAction::Snippet { .. } | JobAction::Command { .. }
        ) {
            bail!("SSH actions (--snippet / --cmd) require --host, --tag, --group, or --all");
        }
        return Ok(TargetSelector::WorkspaceLocal);
    }
    match action {
        JobAction::Snippet { .. } | JobAction::Command { .. } => {
            bail!("Specify a target with --host, --tag, --group, or --all")
        }
        JobAction::PqcAudit { .. } => Ok(TargetSelector::AllHosts),
        JobAction::InventorySync { .. }
        | JobAction::VaultBackup { .. }
        | JobAction::TunnelHealth { .. }
        | JobAction::AiSummary { .. } => Ok(TargetSelector::WorkspaceLocal),
    }
}

pub(super) fn parse_kv_params(specs: &[String]) -> Result<HashMap<String, String>> {
    let mut map = HashMap::with_capacity(specs.len());
    for spec in specs {
        let (k, v) = spec
            .split_once('=')
            .ok_or_else(|| anyhow!("invalid parameter '{spec}': expected KEY=VALUE"))?;
        let key = k.trim();
        if key.is_empty() {
            bail!("invalid parameter '{spec}': key must not be empty");
        }
        map.insert(key.to_string(), v.to_string());
    }
    Ok(map)
}

pub(super) fn resolve_host_ids(db: &Database, hosts: &[String]) -> Result<Vec<Uuid>> {
    let mut ids = Vec::with_capacity(hosts.len());
    let mut seen = HashSet::new();
    for raw in hosts {
        let name = raw.trim();
        if name.is_empty() {
            bail!("--host value must not be empty");
        }
        let conn = db
            .connection_or_alias(name)?
            .ok_or_else(|| anyhow!("Connection '{name}' not found"))?;
        if seen.insert(conn.id) {
            ids.push(conn.id);
        }
    }
    Ok(ids)
}

pub(super) fn resolve_source_ids(db: &Database, sources: &[String]) -> Result<Vec<Uuid>> {
    let mut ids = Vec::with_capacity(sources.len());
    let mut seen = HashSet::new();
    for raw in sources {
        let name = raw.trim();
        if name.is_empty() {
            bail!("--source value must not be empty");
        }
        let source = db
            .source(name)?
            .ok_or_else(|| anyhow!("Inventory source '{name}' not found"))?;
        if source.kind == SourceKind::Team {
            bail!(
                "Team source '{}' cannot be synced via scheduler",
                source.name
            );
        }
        if seen.insert(source.id) {
            ids.push(source.id);
        }
    }
    Ok(ids)
}

pub(super) fn resolve_tunnel_ids(db: &Database, tunnels: &[String]) -> Result<Vec<Uuid>> {
    let mut ids = Vec::with_capacity(tunnels.len());
    let mut seen = HashSet::new();
    for raw in tunnels {
        let name = raw.trim();
        if name.is_empty() {
            bail!("--tunnel value must not be empty");
        }
        let tunnel = db
            .tunnel(name)?
            .ok_or_else(|| anyhow!("Tunnel '{name}' not found"))?;
        if seen.insert(tunnel.id) {
            ids.push(tunnel.id);
        }
    }
    Ok(ids)
}
