//! Job loading, validation, and serialization for [`SchedulerViewState`].

use std::collections::HashMap;

use bayesian_ssh::models::{
    ActionKind, ConcurrencyPolicy, JobAction, MissedRunPolicy, NotifyPolicy, ScheduledJob,
    TargetSelector,
};
use bayesian_ssh::services::scheduler::cron::{next_run_after, normalize_schedule_input};
use chrono::Utc;
use uuid::Uuid;

use super::{SchedulerViewState, TargetKind};

impl SchedulerViewState {
    /// Populates all builder fields from an existing [`ScheduledJob`].
    pub fn load_job_into_builder(&mut self, job: &ScheduledJob) {
        self.editing_job_id = Some(job.id);
        self.selected_job_id = Some(job.id);
        self.creating_new = false;
        self.form_error = None;
        self.name_field.set_value(job.name.clone());
        self.description_field.set_value(job.description.clone());
        self.schedule_kind = job.schedule_kind;
        self.schedule_expr_field
            .set_value(job.schedule_expr.clone());
        self.timezone = job.timezone;
        self.enabled = job.enabled;
        self.allow_prod = job.allow_prod;
        self.allow_destructive = job.allow_destructive;
        self.concurrency_policy = job.concurrency_policy;
        self.missed_run_policy = job.missed_run_policy;
        self.timeout_secs_field
            .set_value(job.timeout_secs.to_string());
        self.max_retries_field
            .set_value(job.max_retries.to_string());
        self.advanced_execution_open = job.timeout_secs != 300
            || job.max_retries != 0
            || job.concurrency_policy != ConcurrencyPolicy::Skip
            || job.missed_run_policy != MissedRunPolicy::Skip;
        self.ai_analysis_mode = job.ai_analysis_mode;
        self.notify_enabled = job.notify.enabled;
        self.notify_on_failure = job.notify.on_failure;
        self.notify_on_success = job.notify.on_success;
        self.notify_desktop = job.notify.desktop_notify;
        self.notify_allow_localhost = job.notify.allow_localhost;
        self.webhook_preset = job.notify.preset;
        self.existing_secret_ref = job.notify.secret_ref.clone();
        self.webhook_url_field.clear();
        self.webhook_bearer_field.clear();
        self.action_kind = job.action.kind();
        match &job.action {
            JobAction::Snippet { snippet_id, .. } => {
                self.selected_snippet_id = Some(*snippet_id);
                self.command_field.clear();
            }
            JobAction::Command { command, .. } => {
                self.command_field.set_value(command.clone());
                self.selected_snippet_id = None;
            }
            JobAction::PqcAudit {
                fail_on_classical, ..
            } => self.fail_on_classical = *fail_on_classical,
            JobAction::VaultBackup { encrypt_export, .. } => self.encrypt_export = *encrypt_export,
            JobAction::TunnelHealth { auto_restart, .. } => {
                self.auto_restart_tunnels = *auto_restart
            }
            JobAction::AiSummary { use_llm, .. } => self.ai_use_llm = *use_llm,
            JobAction::InventorySync { .. } => {}
        }
        match &job.target {
            TargetSelector::AllHosts => {
                self.target_kind = TargetKind::AllHosts;
                self.target_value_field.clear();
                self.selected_host_ids.clear();
            }
            TargetSelector::WorkspaceLocal => {
                self.target_kind = TargetKind::WorkspaceLocal;
                self.target_value_field.clear();
                self.selected_host_ids.clear();
            }
            TargetSelector::Tag(tag) => {
                self.target_kind = TargetKind::Tag;
                self.target_value_field.set_value(tag.clone());
                self.selected_host_ids.clear();
            }
            TargetSelector::Group(group) => {
                self.target_kind = TargetKind::Group;
                self.target_value_field.set_value(group.clone());
                self.selected_host_ids.clear();
            }
            TargetSelector::Hosts(ids) => {
                self.target_kind = TargetKind::Host;
                self.selected_host_ids = ids.clone();
                self.target_value_field.clear();
            }
        }
    }

    /// Validates builder inputs and returns `(ScheduledJob, webhook_url, webhook_bearer)`.
    pub fn build_job(
        &self,
        existing_id: Option<Uuid>,
    ) -> Result<(ScheduledJob, Option<String>, Option<String>), String> {
        let name = self.name_field.value.trim().to_string();
        if name.is_empty() {
            return Err("Job name is required.".to_string());
        }

        let now = Utc::now();
        let raw_expr = self.schedule_expr_field.value.trim();
        let normalized_expr = normalize_schedule_input(self.schedule_kind, raw_expr, now)
            .map_err(|err| format!("Invalid schedule: {err}"))?;
        let next_run_at = if self.enabled {
            next_run_after(self.schedule_kind, &normalized_expr, self.timezone, now)
                .map_err(|err| format!("Unable to compute next run: {err}"))?
        } else {
            None
        };

        let timeout_secs: u64 = self
            .timeout_secs_field
            .value
            .trim()
            .parse()
            .map_err(|_| "Timeout must be a positive integer (seconds).".to_string())?;
        if timeout_secs == 0 {
            return Err("Timeout must be at least 1 second.".to_string());
        }
        let max_retries: u32 = self
            .max_retries_field
            .value
            .trim()
            .parse()
            .map_err(|_| "Max retries must be a non-negative integer.".to_string())?;

        let action = self.build_action()?;
        let target = self.build_target()?;

        let job_id = existing_id.unwrap_or_else(Uuid::new_v4);
        let webhook_url = non_empty_opt(&self.webhook_url_field.value);
        let webhook_bearer = non_empty_opt(&self.webhook_bearer_field.value);
        let secret_ref = if webhook_url.is_some() {
            Some(format!("scheduler:webhook:{job_id}"))
        } else {
            self.existing_secret_ref.clone()
        };

        let job = ScheduledJob {
            id: job_id,
            name,
            description: self.description_field.value.trim().to_string(),
            enabled: self.enabled,
            schedule_kind: self.schedule_kind,
            schedule_expr: normalized_expr,
            timezone: self.timezone,
            next_run_at,
            last_run_at: None,
            action,
            target,
            allow_prod: self.allow_prod,
            allow_destructive: self.allow_destructive,
            concurrency_policy: self.concurrency_policy,
            missed_run_policy: self.missed_run_policy,
            timeout_secs,
            max_retries,
            retry_backoff_secs: 30,
            ai_analysis_mode: self.ai_analysis_mode,
            notify: NotifyPolicy {
                enabled: self.notify_enabled,
                on_failure: self.notify_on_failure,
                on_success: self.notify_on_success,
                desktop_notify: self.notify_desktop,
                in_app_toast: true,
                preset: self.webhook_preset,
                secret_ref,
                allow_localhost: self.notify_allow_localhost,
            },
            created_at: now,
            updated_at: now,
        };

        Ok((job, webhook_url, webhook_bearer))
    }

    fn build_action(&self) -> Result<JobAction, String> {
        match self.action_kind {
            ActionKind::Snippet => Ok(JobAction::Snippet {
                snippet_id: self
                    .selected_snippet_id
                    .ok_or_else(|| "Select a saved snippet for this job.".to_string())?,
                params: HashMap::new(),
            }),
            ActionKind::Command => {
                let command = self.command_field.value.trim().to_string();
                if command.is_empty() {
                    return Err("Enter a shell command to execute.".to_string());
                }
                Ok(JobAction::Command {
                    command,
                    shell: None,
                })
            }
            ActionKind::InventorySync => Ok(JobAction::InventorySync {
                source_ids: Vec::new(),
            }),
            ActionKind::PqcAudit => Ok(JobAction::PqcAudit {
                fail_on_classical: self.fail_on_classical,
                include_local_audit: true,
            }),
            ActionKind::VaultBackup => Ok(JobAction::VaultBackup {
                output_dir: None,
                keep_last: 10,
                encrypt_export: self.encrypt_export,
            }),
            ActionKind::TunnelHealth => Ok(JobAction::TunnelHealth {
                tunnel_ids: Vec::new(),
                auto_restart: self.auto_restart_tunnels,
            }),
            ActionKind::AiSummary => Ok(JobAction::AiSummary {
                lookback_hours: 24,
                include_pqc: true,
                include_failed_runs: true,
                use_llm: self.ai_use_llm,
            }),
        }
    }

    fn build_target(&self) -> Result<TargetSelector, String> {
        match self.target_kind {
            TargetKind::AllHosts => Ok(TargetSelector::AllHosts),
            TargetKind::WorkspaceLocal => Ok(TargetSelector::WorkspaceLocal),
            TargetKind::Tag => non_empty_opt(&self.target_value_field.value)
                .map(TargetSelector::Tag)
                .ok_or_else(|| "Select or enter a target tag name.".to_string()),
            TargetKind::Group => non_empty_opt(&self.target_value_field.value)
                .map(TargetSelector::Group)
                .ok_or_else(|| "Select or enter a target group or source name.".to_string()),
            TargetKind::Host => {
                if self.selected_host_ids.is_empty() {
                    return Err("Select at least one host from your fleet.".to_string());
                }
                Ok(TargetSelector::Hosts(self.selected_host_ids.clone()))
            }
        }
    }
}

fn non_empty_opt(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}
