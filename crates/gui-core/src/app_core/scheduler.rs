use anyhow::{Context, Result, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{ScheduleKind, ScheduleRunTarget, ScheduledJob};
use bayesian_ssh::services::scheduler::{cron, install_timer, notify};
use chrono::Utc;
use uuid::Uuid;

use super::AppCore;
use crate::events::CoreEvent;
use crate::scheduler_live;

impl AppCore {
    /// Loads the active workspace [`AppConfig`].
    fn load_active_config(&self) -> Result<AppConfig> {
        AppConfig::load(Some(self.active_workspace.clone())).context("failed to load bssh config")
    }

    /// Rebuilds the cached scheduler snapshot from the active workspace database
    /// (preserving `last_tick_at` and `last_tick_error`) and nudges the background runner.
    pub fn refresh_scheduler(&mut self) {
        if let Ok(db) = self.open_active_db() {
            let last_tick_at = self.scheduler_snapshot.last_tick_at;
            let last_tick_error = self.scheduler_snapshot.last_tick_error.clone();
            if let Ok(snapshot) = scheduler_live::build_snapshot(
                &db,
                &self.active_workspace,
                Utc::now(),
                last_tick_at,
                last_tick_error,
            ) {
                self.scheduler_snapshot = snapshot;
            }
        }
        self.scheduler.request_refresh();
    }

    /// Validates, normalizes, and persists a new scheduled job (plus optional webhook secret).
    pub fn create_scheduled_job(
        &mut self,
        mut job: ScheduledJob,
        webhook_url: Option<String>,
        webhook_bearer: Option<String>,
    ) -> Result<ScheduledJob> {
        let now = Utc::now();
        job.schedule_expr =
            cron::normalize_schedule_input(job.schedule_kind, &job.schedule_expr, now)?;
        let computed_next =
            cron::next_run_after(job.schedule_kind, &job.schedule_expr, job.timezone, now)?;
        if job.schedule_kind == ScheduleKind::Once && job.enabled && computed_next.is_none() {
            bail!("One-shot schedule '{}' is in the past", job.schedule_expr);
        }
        job.next_run_at = if job.enabled { computed_next } else { None };
        job.updated_at = now;

        let trimmed_url = webhook_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let trimmed_bearer = webhook_bearer
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if let Some(url) = trimmed_url {
            notify::validate_webhook_url(url, job.notify.allow_localhost)?;
            job.notify.secret_ref = Some(notify::webhook_secret_ref(job.id));
        } else {
            job.notify.secret_ref = None;
        }

        let config = self.load_active_config()?;
        let db = Database::new(&config).context("failed to open bssh SQLite database")?;
        db.add_scheduled_job(&job)?;

        if let Some(url) = trimmed_url
            && let Err(err) =
                notify::store_webhook_secret(&config, job.id, Some(url), trimmed_bearer)
        {
            let _ = db.remove_scheduled_job(&job.id.to_string());
            return Err(err);
        }

        self.refresh_scheduler();
        self.bus.emit(CoreEvent::SchedulerUpdated);
        Ok(job)
    }

    /// Validates, normalizes, and updates an existing scheduled job and its webhook secret.
    ///
    /// Passing `Some("")` for `webhook_url` clears the stored webhook secret and `secret_ref`.
    /// Passing `Some("")` for `webhook_bearer` clears only the stored bearer token.
    pub fn update_scheduled_job(
        &mut self,
        mut job: ScheduledJob,
        webhook_url: Option<String>,
        webhook_bearer: Option<String>,
    ) -> Result<ScheduledJob> {
        let now = Utc::now();
        job.schedule_expr =
            cron::normalize_schedule_input(job.schedule_kind, &job.schedule_expr, now)?;
        job.next_run_at = if job.enabled {
            let next =
                cron::next_run_after(job.schedule_kind, &job.schedule_expr, job.timezone, now)?;
            if job.schedule_kind == ScheduleKind::Once && next.is_none() {
                bail!("One-shot schedule '{}' is in the past", job.schedule_expr);
            }
            next
        } else {
            None
        };
        job.updated_at = now;

        let url_update = webhook_url.as_deref().map(str::trim);
        let bearer_update = webhook_bearer.as_deref().map(str::trim);
        match url_update {
            Some("") => {
                job.notify.secret_ref = None;
            }
            Some(url) => {
                notify::validate_webhook_url(url, job.notify.allow_localhost)?;
                job.notify.secret_ref = Some(notify::webhook_secret_ref(job.id));
            }
            None => {}
        }

        let config = self.load_active_config()?;
        let db = Database::new(&config).context("failed to open bssh SQLite database")?;
        if !db.update_scheduled_job(&job)? {
            bail!("scheduled job '{}' not found", job.id);
        }

        match url_update {
            Some("") => {
                notify::delete_webhook_secret(&config, job.id)?;
            }
            Some(url) => {
                notify::store_webhook_secret(&config, job.id, Some(url), bearer_update)?;
            }
            None if bearer_update.is_some() => {
                notify::store_webhook_secret(&config, job.id, None, bearer_update)?;
            }
            None => {}
        }

        self.refresh_scheduler();
        self.bus.emit(CoreEvent::SchedulerUpdated);
        Ok(job)
    }

    /// Enables or disables a scheduled job, recomputing `next_run_at` when enabling.
    pub fn toggle_scheduled_job(&mut self, job_id: Uuid, enabled: bool) -> Result<bool> {
        let db = self.open_active_db()?;
        let id_str = job_id.to_string();
        let Some(job) = db.scheduled_job(&id_str)? else {
            return Ok(false);
        };
        let next_run_at = if enabled {
            let next = cron::next_run_after(
                job.schedule_kind,
                &job.schedule_expr,
                job.timezone,
                Utc::now(),
            )?;
            if job.schedule_kind == ScheduleKind::Once && next.is_none() {
                bail!(
                    "One-shot schedule '{}' is in the past; update it before enabling",
                    job.name
                );
            }
            next
        } else {
            None
        };

        let updated = db.set_scheduled_job_enabled(&id_str, enabled, next_run_at)?;
        if updated {
            self.refresh_scheduler();
            self.bus.emit(CoreEvent::SchedulerUpdated);
        }
        Ok(updated)
    }

    /// Deletes a scheduled job and cleans up any associated webhook secret.
    pub fn delete_scheduled_job(&mut self, job_id: Uuid) -> Result<bool> {
        let config = self.load_active_config()?;
        let db = Database::new(&config).context("failed to open bssh SQLite database")?;
        let Some(removed_id) = db.remove_scheduled_job(&job_id.to_string())? else {
            return Ok(false);
        };
        notify::delete_webhook_secret(&config, removed_id)?;
        self.refresh_scheduler();
        self.bus.emit(CoreEvent::SchedulerUpdated);
        Ok(true)
    }

    /// Requests an immediate run (or dry-run) of `job_id` on the background scheduler worker.
    pub fn trigger_scheduled_job(&self, job_id: Uuid, dry_run: bool) {
        self.scheduler.trigger_now(job_id, dry_run);
    }

    /// Sends a test webhook notification for `job_id` via the background scheduler worker.
    pub fn test_job_webhook(&self, job_id: Uuid) {
        self.scheduler.test_webhook(job_id);
    }

    /// Loads per-target execution records for a completed or active run.
    pub fn load_run_targets(&self, run_id: Uuid) -> Result<Vec<ScheduleRunTarget>> {
        let db = self.open_active_db()?;
        db.list_schedule_run_targets(run_id)
    }

    /// Installs or uninstalls the OS-native periodic scheduler timer (`systemd` / `launchd`).
    pub fn install_os_timer(&self, uninstall: bool) -> Result<String> {
        let config = self.load_active_config()?;
        let result = install_timer::install_os_timer(&config, uninstall)?;
        Ok(result.message)
    }
}
