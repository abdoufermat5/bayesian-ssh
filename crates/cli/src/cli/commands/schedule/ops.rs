//! Execution, history, log inspection, daemon, and OS-timer handlers for `bssh schedule`.

use std::collections::HashMap;

use anyhow::{Result, anyhow, bail};
use uuid::Uuid;

use super::format_runs;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::TriggerKind;
use crate::services::scheduler::{
    TriggerOutcome, install_os_timer, run_daemon, runner_id, tick_once, trigger_job_now,
};
use crate::ui::{Glyph, Style, Tone, short_id};

pub(super) async fn execute_run(
    db: &Database,
    config: &AppConfig,
    target: &str,
    dry_run: bool,
) -> Result<()> {
    let job = db
        .scheduled_job(target)?
        .ok_or_else(|| anyhow!("Scheduled job '{target}' not found"))?;
    let trigger = if dry_run {
        TriggerKind::DryRun
    } else {
        TriggerKind::Manual
    };
    let style = Style::terminal();

    match trigger_job_now(db, config, &job, trigger, &runner_id()).await? {
        TriggerOutcome::Started(run) => {
            let targets = db.list_schedule_run_targets(run.id)?;
            print!(
                "{}",
                format_runs::render_run_outcome(&job, &run, &targets, &style)
            );
            if run.status.is_failure() {
                bail!(
                    "Scheduled job '{}' run {} finished with status {}",
                    job.name,
                    short_id(&run.id.to_string()),
                    run.status
                );
            }
            Ok(())
        }
        TriggerOutcome::Queued(run) => {
            println!(
                "{} Queued run {} for {} (active run in progress)",
                style.mark(Glyph::Waiting),
                short_id(&run.id.to_string()),
                style.paint(Tone::Strong, &job.name)
            );
            Ok(())
        }
        TriggerOutcome::SkippedOverlap(run) => {
            println!(
                "{} Skipped run {} for {} due to active overlap (concurrency=skip)",
                style.mark(Glyph::Dot),
                short_id(&run.id.to_string()),
                style.paint(Tone::Strong, &job.name)
            );
            Ok(())
        }
    }
}

pub(super) fn execute_history(
    db: &Database,
    target: Option<&str>,
    limit: usize,
    json: bool,
) -> Result<()> {
    let job_id = match target {
        Some(name_or_id) => {
            let job = db
                .scheduled_job(name_or_id)?
                .ok_or_else(|| anyhow!("Scheduled job '{name_or_id}' not found"))?;
            Some(job.id)
        }
        None => None,
    };

    let runs = db.list_schedule_runs(job_id, limit)?;
    let job_names: HashMap<Uuid, String> = db
        .list_scheduled_jobs()?
        .into_iter()
        .map(|j| (j.id, j.name))
        .collect();

    if json {
        let items = format_runs::build_history_json(&runs, &job_names);
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }
    print!(
        "{}",
        format_runs::render_history(&runs, &job_names, target, &Style::terminal())
    );
    Ok(())
}

pub(super) fn execute_logs(db: &Database, run_id: &str, json: bool) -> Result<()> {
    let run = db
        .schedule_run(run_id)?
        .ok_or_else(|| anyhow!("Schedule run '{run_id}' not found"))?;
    let job = db.scheduled_job(&run.job_id.to_string())?;
    let targets = db.list_schedule_run_targets(run.id)?;

    if json {
        let payload = format_runs::build_logs_json(job.as_ref(), &run, &targets);
        println!("{}", serde_json::to_string_pretty(&payload)?);
        return Ok(());
    }
    print!(
        "{}",
        format_runs::render_logs(job.as_ref(), &run, &targets, &Style::terminal())
    );
    Ok(())
}

pub(super) async fn execute_tick(db: &Database, config: &AppConfig) -> Result<()> {
    let outcome = tick_once(db, config, &runner_id()).await?;
    print!(
        "{}",
        format_runs::render_tick_outcome(&outcome, &Style::terminal())
    );
    Ok(())
}

pub(super) async fn execute_daemon(config: AppConfig, interval: u64) -> Result<()> {
    let style = Style::stderr();
    eprintln!(
        "{} Starting scheduler daemon (env: {}, interval: {}s). Press Ctrl+C to stop.",
        style.mark(Glyph::Running),
        config.environment,
        interval
    );
    let (_tx, rx) = tokio::sync::watch::channel(false);
    run_daemon(config, interval, rx).await
}

pub(super) fn execute_install_timer(config: &AppConfig, uninstall: bool) -> Result<()> {
    let res = install_os_timer(config, uninstall)?;
    print!(
        "{}",
        format_runs::render_timer_install(&res, &Style::terminal())
    );
    Ok(())
}
