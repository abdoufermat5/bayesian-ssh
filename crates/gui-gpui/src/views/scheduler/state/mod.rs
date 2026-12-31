//! State management, form serialization, and keyboard routing for the Scheduler workbench.

mod build;
#[cfg(test)]
mod tests;

use bayesian_ssh::models::{
    ActionKind, AiAnalysisMode, ConcurrencyPolicy, MissedRunPolicy, ScheduleKind, SchedulePreset,
    ScheduleRunTarget, ScheduleTimezone, WebhookPreset,
};
use gpui::{Context, Keystroke, Modifiers};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::text_input::TextFieldState;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SchedulerFilter {
    #[default]
    All,
    Active,
    Failed,
    Paused,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SchedulerDetailTab {
    #[default]
    Overview,
    History,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    WorkspaceLocal,
    AllHosts,
    Tag,
    Group,
    Host,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarterTemplate {
    NightlyPqcAudit,
    DailyVaultBackup,
    FleetDiskHealth,
    TunnelWatchdog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerField {
    Search,
    Name,
    Description,
    Command,
    TargetValue,
    ScheduleExpr,
    TimeoutSecs,
    MaxRetries,
    WebhookUrl,
    WebhookBearer,
}

/// Persistent UI state for the GPUI Scheduler workbench (`WorkspaceMode::Scheduler`).
pub struct SchedulerViewState {
    pub filter: SchedulerFilter,
    pub detail_tab: SchedulerDetailTab,
    pub selected_job_id: Option<Uuid>,
    pub selected_run_id: Option<Uuid>,
    pub selected_run_targets: Vec<ScheduleRunTarget>,
    pub editing_job_id: Option<Uuid>,
    pub creating_new: bool,
    pub active_field: Option<SchedulerField>,
    pub advanced_execution_open: bool,

    // Search & text inputs
    pub search_field: TextFieldState,
    pub name_field: TextFieldState,
    pub description_field: TextFieldState,
    pub schedule_expr_field: TextFieldState,
    pub command_field: TextFieldState,
    pub target_value_field: TextFieldState,
    pub timeout_secs_field: TextFieldState,
    pub max_retries_field: TextFieldState,
    pub webhook_url_field: TextFieldState,
    pub webhook_bearer_field: TextFieldState,

    // Builder selectors
    pub schedule_kind: ScheduleKind,
    pub timezone: ScheduleTimezone,
    pub action_kind: ActionKind,
    pub snippet_index: usize,
    pub selected_snippet_id: Option<Uuid>,
    pub target_kind: TargetKind,
    pub selected_host_ids: Vec<Uuid>,
    pub concurrency_policy: ConcurrencyPolicy,
    pub missed_run_policy: MissedRunPolicy,
    pub ai_analysis_mode: AiAnalysisMode,
    pub webhook_preset: WebhookPreset,

    // Builder toggles
    pub enabled: bool,
    pub allow_prod: bool,
    pub allow_destructive: bool,
    pub notify_enabled: bool,
    pub notify_on_failure: bool,
    pub notify_on_success: bool,
    pub notify_desktop: bool,
    pub notify_allow_localhost: bool,
    pub fail_on_classical: bool,
    pub encrypt_export: bool,
    pub auto_restart_tunnels: bool,
    pub ai_use_llm: bool,

    // Preserved secret reference when editing an existing job
    pub existing_secret_ref: Option<String>,
    pub form_error: Option<String>,
}

impl Default for SchedulerViewState {
    fn default() -> Self {
        Self {
            filter: SchedulerFilter::All,
            detail_tab: SchedulerDetailTab::Overview,
            selected_job_id: None,
            selected_run_id: None,
            selected_run_targets: Vec::new(),
            editing_job_id: None,
            creating_new: false,
            active_field: None,
            advanced_execution_open: false,

            search_field: TextFieldState::new("Search jobs by name, action, or schedule..."),
            name_field: TextFieldState::new("e.g. Nightly PQC Audit"),
            description_field: TextFieldState::new(
                "Optional note about what this automation checks",
            ),
            schedule_expr_field: TextFieldState::with_value("0 2 * * *", "daily_0200"),
            command_field: TextFieldState::new("e.g. df -hT && uptime"),
            target_value_field: TextFieldState::new("Type a tag or group name"),
            timeout_secs_field: TextFieldState::with_value("300", "300"),
            max_retries_field: TextFieldState::with_value("0", "0"),
            webhook_url_field: TextFieldState::new(
                "https://hooks.example.com/... (leave blank to keep saved)",
            ),
            webhook_bearer_field: TextFieldState::new(
                "Optional bearer token (leave blank to keep saved)",
            ),

            schedule_kind: ScheduleKind::Preset,
            timezone: ScheduleTimezone::Local,
            action_kind: ActionKind::Command,
            snippet_index: 0,
            selected_snippet_id: None,
            target_kind: TargetKind::AllHosts,
            selected_host_ids: Vec::new(),
            concurrency_policy: ConcurrencyPolicy::Skip,
            missed_run_policy: MissedRunPolicy::Skip,
            ai_analysis_mode: AiAnalysisMode::OnFailure,
            webhook_preset: WebhookPreset::GenericJson,

            enabled: true,
            allow_prod: false,
            allow_destructive: false,
            notify_enabled: false,
            notify_on_failure: true,
            notify_on_success: false,
            notify_desktop: true,
            notify_allow_localhost: false,
            fail_on_classical: false,
            encrypt_export: true,
            auto_restart_tunnels: false,
            ai_use_llm: false,

            existing_secret_ref: None,
            form_error: None,
        }
    }
}

impl SchedulerViewState {
    /// Resets the builder form for creating a brand-new scheduled job.
    pub fn reset_builder_for_new(&mut self) {
        let keep_search = self.search_field.clone();
        let keep_filter = self.filter;
        *self = Self::default();
        self.search_field = keep_search;
        self.filter = keep_filter;
        self.creating_new = true;
        self.detail_tab = SchedulerDetailTab::Overview;
        self.active_field = Some(SchedulerField::Name);
    }

    /// Returns to the clean idle/welcome state while keeping list filters intact.
    pub fn reset_to_idle(&mut self) {
        let keep_search = self.search_field.clone();
        let keep_filter = self.filter;
        *self = Self::default();
        self.search_field = keep_search;
        self.filter = keep_filter;
    }

    /// Populates a ready-to-save draft from one of the starter templates.
    pub fn apply_template(&mut self, template: StarterTemplate) {
        self.reset_builder_for_new();
        match template {
            StarterTemplate::NightlyPqcAudit => {
                self.name_field.set_value("Nightly PQC Audit");
                self.description_field
                    .set_value("Verify post-quantum SSH key exchange across the fleet.");
                self.action_kind = ActionKind::PqcAudit;
                self.fail_on_classical = false;
                self.target_kind = TargetKind::AllHosts;
                self.apply_preset(SchedulePreset::Daily0200);
                self.ai_analysis_mode = AiAnalysisMode::OnFailure;
            }
            StarterTemplate::DailyVaultBackup => {
                self.name_field.set_value("Daily Vault Backup");
                self.description_field
                    .set_value("Create an encrypted local backup of workspace credentials.");
                self.action_kind = ActionKind::VaultBackup;
                self.encrypt_export = true;
                self.target_kind = TargetKind::WorkspaceLocal;
                self.apply_preset(SchedulePreset::Daily0200);
                self.ai_analysis_mode = AiAnalysisMode::Off;
            }
            StarterTemplate::FleetDiskHealth => {
                self.name_field.set_value("Hourly Disk & Uptime Check");
                self.description_field
                    .set_value("Collect disk usage and load average across hosts.");
                self.action_kind = ActionKind::Command;
                self.command_field.set_value("df -hT && uptime");
                self.target_kind = TargetKind::AllHosts;
                self.apply_preset(SchedulePreset::Hourly);
                self.ai_analysis_mode = AiAnalysisMode::OnFailure;
            }
            StarterTemplate::TunnelWatchdog => {
                self.name_field.set_value("Tunnel Health Watchdog");
                self.description_field
                    .set_value("Probe active tunnels and restart any degraded forwards.");
                self.action_kind = ActionKind::TunnelHealth;
                self.auto_restart_tunnels = true;
                self.target_kind = TargetKind::WorkspaceLocal;
                self.apply_preset(SchedulePreset::Every15m);
                self.ai_analysis_mode = AiAnalysisMode::OnFailure;
            }
        }
        self.active_field = Some(SchedulerField::Name);
    }

    /// Clones the currently loaded job configuration into a fresh unsaved draft.
    pub fn duplicate_current_as_draft(&mut self) {
        let base_name = self.name_field.value.trim().to_string();
        let copy_name = if base_name.is_empty() {
            "Untitled Job Copy".to_string()
        } else {
            format!("{base_name} (Copy)")
        };
        self.editing_job_id = None;
        self.selected_job_id = None;
        self.creating_new = true;
        self.existing_secret_ref = None;
        self.form_error = None;
        self.name_field.set_value(copy_name);
        self.detail_tab = SchedulerDetailTab::Overview;
        self.active_field = Some(SchedulerField::Name);
    }

    /// Toggles a host UUID inside the interactive Specific Hosts selector.
    pub fn toggle_selected_host(&mut self, host_id: Uuid) {
        if let Some(pos) = self.selected_host_ids.iter().position(|id| *id == host_id) {
            self.selected_host_ids.remove(pos);
        } else {
            self.selected_host_ids.push(host_id);
        }
        self.form_error = None;
    }

    /// Returns the currently focused [`TextFieldState`], if any.
    pub fn active_field_mut(&mut self) -> Option<&mut TextFieldState> {
        Some(match self.active_field? {
            SchedulerField::Search => &mut self.search_field,
            SchedulerField::Name => &mut self.name_field,
            SchedulerField::Description => &mut self.description_field,
            SchedulerField::ScheduleExpr => &mut self.schedule_expr_field,
            SchedulerField::Command => &mut self.command_field,
            SchedulerField::TargetValue => &mut self.target_value_field,
            SchedulerField::TimeoutSecs => &mut self.timeout_secs_field,
            SchedulerField::MaxRetries => &mut self.max_retries_field,
            SchedulerField::WebhookUrl => &mut self.webhook_url_field,
            SchedulerField::WebhookBearer => &mut self.webhook_bearer_field,
        })
    }

    /// Applies one of the built-in quick schedule presets to the builder.
    pub fn apply_preset(&mut self, preset: SchedulePreset) {
        self.schedule_kind = ScheduleKind::Preset;
        self.schedule_expr_field.set_value(preset.as_str());
        self.form_error = None;
    }

    /// Switches schedule mode and keeps the expression sensible when transitioning.
    pub fn set_schedule_kind(&mut self, kind: ScheduleKind) {
        if self.schedule_kind == kind {
            return;
        }
        self.schedule_kind = kind;
        match kind {
            ScheduleKind::Preset => {
                if SchedulePreset::parse(&self.schedule_expr_field.value).is_none() {
                    self.schedule_expr_field
                        .set_value(SchedulePreset::Daily0200.as_str());
                }
            }
            ScheduleKind::Cron => {
                if let Some(preset) = SchedulePreset::parse(&self.schedule_expr_field.value) {
                    self.schedule_expr_field.set_value(preset.cron_expr());
                } else if self.schedule_expr_field.value.trim().is_empty()
                    || self.schedule_expr_field.value.trim().starts_with('+')
                {
                    self.schedule_expr_field.set_value("0 2 * * *");
                }
            }
            ScheduleKind::Once => {
                if SchedulePreset::parse(&self.schedule_expr_field.value).is_some()
                    || self.schedule_expr_field.value.contains('*')
                    || self.schedule_expr_field.value.trim().is_empty()
                {
                    self.schedule_expr_field.set_value("+15m");
                }
            }
        }
        self.form_error = None;
    }

    /// Ordered list of currently visible text inputs for `Tab` / `Shift+Tab` focus cycling.
    pub fn visible_form_fields(&self) -> Vec<SchedulerField> {
        let mut fields = vec![SchedulerField::Name, SchedulerField::Description];
        if self.action_kind == ActionKind::Command {
            fields.push(SchedulerField::Command);
        }
        if matches!(self.target_kind, TargetKind::Tag | TargetKind::Group) {
            fields.push(SchedulerField::TargetValue);
        }
        if self.schedule_kind != ScheduleKind::Preset {
            fields.push(SchedulerField::ScheduleExpr);
        }
        if self.advanced_execution_open {
            fields.push(SchedulerField::TimeoutSecs);
            fields.push(SchedulerField::MaxRetries);
        }
        if self.notify_enabled {
            fields.push(SchedulerField::WebhookUrl);
            fields.push(SchedulerField::WebhookBearer);
        }
        fields
    }
}

/// Ensures `selected_run_id` and `selected_run_targets` are populated for the active scope.
pub fn sync_selected_run_targets(ws: &mut BsshWorkspace) {
    let run_id = {
        let snap = &ws.core.scheduler_snapshot;
        let runs = match ws
            .scheduler
            .selected_job_id
            .and_then(|id| snap.runs_by_job.get(&id))
        {
            Some(list) => list.as_slice(),
            None => snap.recent_runs.as_slice(),
        };
        ws.scheduler
            .selected_run_id
            .filter(|id| runs.iter().any(|r| r.id == *id))
            .or_else(|| runs.first().map(|r| r.id))
    };

    ws.scheduler.selected_run_id = run_id;
    if let Some(id) = run_id {
        match ws.core.load_run_targets(id) {
            Ok(targets) => ws.scheduler.selected_run_targets = targets,
            Err(_) => ws.scheduler.selected_run_targets.clear(),
        }
    } else {
        ws.scheduler.selected_run_targets.clear();
    }
}

/// Routes keyboard events to the focused Scheduler input field.
pub fn handle_scheduler_key(
    ws: &mut BsshWorkspace,
    ks: &Keystroke,
    cx: &mut Context<BsshWorkspace>,
) -> bool {
    let Some(active) = ws.scheduler.active_field else {
        return false;
    };
    match ks.key.as_str() {
        "escape" => {
            ws.scheduler.active_field = None;
            cx.notify();
            true
        }
        "tab" if active != SchedulerField::Search => {
            let order = ws.scheduler.visible_form_fields();
            if let Some(idx) = order.iter().position(|f| *f == active) {
                let next_idx = if ks.modifiers.shift {
                    (idx + order.len() - 1) % order.len()
                } else {
                    (idx + 1) % order.len()
                };
                ws.scheduler.active_field = Some(order[next_idx]);
            } else {
                ws.scheduler.active_field = order.first().copied();
            }
            cx.notify();
            true
        }
        _ => {
            let is_paste = (ks.modifiers.control || ks.modifiers.platform)
                && !ks.modifiers.alt
                && ks.key.eq_ignore_ascii_case("v");
            let clip = is_paste
                .then(|| cx.read_from_clipboard().and_then(|i| i.text()))
                .flatten();
            if let Some(field) = ws.scheduler.active_field_mut()
                && field.handle_key(ks, clip)
            {
                ws.scheduler.form_error = None;
                cx.notify();
                return true;
            }
            false
        }
    }
}

/// Pastes clipboard `text` into the currently focused Scheduler field.
pub fn paste_scheduler_field(ws: &mut BsshWorkspace, text: String) -> bool {
    let Some(field) = ws.scheduler.active_field_mut() else {
        return false;
    };
    let ks = Keystroke {
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
        key: "v".to_string(),
        key_char: None,
    };
    let _ = field.handle_key(&ks, Some(text));
    ws.scheduler.form_error = None;
    true
}

/// Clears focus from any active Scheduler input field.
pub fn dismiss_scheduler_focus(ws: &mut BsshWorkspace) -> bool {
    ws.scheduler.active_field.take().is_some()
}
