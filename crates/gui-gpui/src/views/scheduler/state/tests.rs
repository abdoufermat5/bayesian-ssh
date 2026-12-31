use bayesian_ssh::models::{ActionKind, ScheduleKind, SchedulePreset, TargetSelector};
use uuid::Uuid;

use super::{SchedulerField, SchedulerViewState, StarterTemplate, TargetKind};

#[test]
fn starter_templates_build_valid_jobs() {
    for tpl in [
        StarterTemplate::NightlyPqcAudit,
        StarterTemplate::DailyVaultBackup,
        StarterTemplate::FleetDiskHealth,
        StarterTemplate::TunnelWatchdog,
    ] {
        let mut st = SchedulerViewState::default();
        st.apply_template(tpl);
        assert!(st.creating_new);
        let built = st.build_job(None);
        assert!(
            built.is_ok(),
            "template {tpl:?} should build cleanly: {built:?}"
        );
    }
}

#[test]
fn interactive_host_picker_builds_target_selector_hosts() {
    let mut st = SchedulerViewState::default();
    st.name_field.set_value("Check web nodes");
    st.action_kind = ActionKind::Command;
    st.command_field.set_value("uptime");
    st.target_kind = TargetKind::Host;

    // Empty selection fails cleanly with an actionable message
    assert!(st.build_job(None).is_err());

    let h1 = Uuid::new_v4();
    let h2 = Uuid::new_v4();
    st.toggle_selected_host(h1);
    st.toggle_selected_host(h2);
    assert_eq!(st.selected_host_ids, vec![h1, h2]);

    // Toggling again removes the host
    st.toggle_selected_host(h1);
    assert_eq!(st.selected_host_ids, vec![h2]);

    let (job, _, _) = st.build_job(None).expect("selected host should validate");
    assert_eq!(job.target, TargetSelector::Hosts(vec![h2]));
}

#[test]
fn schedule_mode_transitions_keep_expressions_valid() {
    let mut st = SchedulerViewState::default();
    st.apply_preset(SchedulePreset::Hourly);
    assert_eq!(st.schedule_kind, ScheduleKind::Preset);
    assert_eq!(st.schedule_expr_field.value, "hourly");

    st.set_schedule_kind(ScheduleKind::Cron);
    assert_eq!(st.schedule_expr_field.value, "0 * * * *");

    st.set_schedule_kind(ScheduleKind::Once);
    assert_eq!(st.schedule_expr_field.value, "+15m");

    st.set_schedule_kind(ScheduleKind::Preset);
    assert_eq!(st.schedule_expr_field.value, "daily_0200");
}

#[test]
fn visible_form_fields_skips_hidden_sections() {
    let mut st = SchedulerViewState {
        action_kind: ActionKind::PqcAudit,
        target_kind: TargetKind::AllHosts,
        schedule_kind: ScheduleKind::Preset,
        advanced_execution_open: false,
        notify_enabled: false,
        ..SchedulerViewState::default()
    };

    assert_eq!(
        st.visible_form_fields(),
        vec![SchedulerField::Name, SchedulerField::Description]
    );

    st.action_kind = ActionKind::Command;
    st.target_kind = TargetKind::Tag;
    st.schedule_kind = ScheduleKind::Cron;
    st.advanced_execution_open = true;
    st.notify_enabled = true;

    assert_eq!(
        st.visible_form_fields(),
        vec![
            SchedulerField::Name,
            SchedulerField::Description,
            SchedulerField::Command,
            SchedulerField::TargetValue,
            SchedulerField::ScheduleExpr,
            SchedulerField::TimeoutSecs,
            SchedulerField::MaxRetries,
            SchedulerField::WebhookUrl,
            SchedulerField::WebhookBearer,
        ]
    );
}

#[test]
fn duplicate_current_creates_clean_draft_copy() {
    let orig_id = Uuid::new_v4();
    let mut st = SchedulerViewState {
        editing_job_id: Some(orig_id),
        selected_job_id: Some(orig_id),
        existing_secret_ref: Some("scheduler:webhook:old".to_string()),
        ..SchedulerViewState::default()
    };
    st.name_field.set_value("Nightly Backup");

    st.duplicate_current_as_draft();
    assert!(st.creating_new);
    assert_eq!(st.editing_job_id, None);
    assert_eq!(st.selected_job_id, None);
    assert_eq!(st.existing_secret_ref, None);
    assert_eq!(st.name_field.value, "Nightly Backup (Copy)");
}
