//! State management, form serialization, and keyboard routing for the Scheduler workbench.

mod build;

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
    AllHosts,
    Tag,
    Group,
    Host,
    WorkspaceLocal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerField {
    Search,
    Name,
    Description,
    ScheduleExpr,
    Command,
    TargetValue,
    TimeoutSecs,
    MaxRetries,
    WebhookUrl,
    WebhookBearer,
}

impl SchedulerField {
    const FORM_ORDER: [Self; 9] = [
        Self::Name,
        Self::Description,
        Self::ScheduleExpr,
        Self::Command,
        Self::TargetValue,
        Self::TimeoutSecs,
        Self::MaxRetries,
        Self::WebhookUrl,
        Self::WebhookBearer,
    ];

    pub fn next_in_form(self) -> Self {
        Self::FORM_ORDER
            .iter()
            .position(|f| *f == self)
            .map_or(Self::Name, |i| {
                Self::FORM_ORDER[(i + 1) % Self::FORM_ORDER.len()]
            })
    }

    pub fn prev_in_form(self) -> Self {
        Self::FORM_ORDER
            .iter()
            .position(|f| *f == self)
            .map_or(Self::Name, |i| {
                Self::FORM_ORDER[(i + Self::FORM_ORDER.len() - 1) % Self::FORM_ORDER.len()]
            })
    }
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

            search_field: TextFieldState::new("Filter jobs by name, action, or schedule..."),
            name_field: TextFieldState::new("Job name (e.g. Nightly PQC Audit)"),
            description_field: TextFieldState::new("Optional summary of what this job automates"),
            schedule_expr_field: TextFieldState::with_value("0 2 * * *", "0 2 * * *"),
            command_field: TextFieldState::new("Remote shell command (e.g. df -hT)"),
            target_value_field: TextFieldState::new("tag, group, or comma-separated host UUIDs"),
            timeout_secs_field: TextFieldState::with_value("300", "300"),
            max_retries_field: TextFieldState::with_value("0", "0"),
            webhook_url_field: TextFieldState::new(
                "https://hooks.example.com/... (blank keeps saved)",
            ),
            webhook_bearer_field: TextFieldState::new("Optional bearer token (blank keeps saved)"),

            schedule_kind: ScheduleKind::Cron,
            timezone: ScheduleTimezone::Local,
            action_kind: ActionKind::Command,
            snippet_index: 0,
            selected_snippet_id: None,
            target_kind: TargetKind::WorkspaceLocal,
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
            ws.scheduler.active_field = Some(if ks.modifiers.shift {
                active.prev_in_form()
            } else {
                active.next_in_form()
            });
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
