//! Job Builder & Editor pane with live cron validation and next-5-runs preview.

mod helpers;
mod notify_section;
mod schedule_section;

use bayesian_ssh::models::ActionKind;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::state::{SchedulerField, TargetKind};
use crate::app::BsshWorkspace;
use crate::components::badges::{primary_cta_button, tinted_button};
use crate::theme_bridge::{PaletteTokens, icon};

use helpers::{field_row, save_builder_job, section_box, select_chip, toggle_chip};
use notify_section::render_notify_section;
use schedule_section::{render_safety_section, render_schedule_section};

const ACTION_KINDS: [(ActionKind, &str); 7] = [
    (ActionKind::Snippet, "Snippet"),
    (ActionKind::Command, "Command"),
    (ActionKind::InventorySync, "InventorySync"),
    (ActionKind::PqcAudit, "PqcAudit"),
    (ActionKind::VaultBackup, "VaultBackup"),
    (ActionKind::TunnelHealth, "TunnelHealth"),
    (ActionKind::AiSummary, "AiSummary"),
];

const TARGET_KINDS: [(TargetKind, &str); 5] = [
    (TargetKind::AllHosts, "AllHosts"),
    (TargetKind::Tag, "Tag"),
    (TargetKind::Group, "Group"),
    (TargetKind::Host, "Host"),
    (TargetKind::WorkspaceLocal, "WorkspaceLocal"),
];

/// Renders the Job Builder / Editor form inside the right workbench pane.
pub(super) fn render_job_builder(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let is_editing = st.editing_job_id.is_some() && !st.creating_new;
    let heading = if is_editing {
        "Edit Scheduled Job"
    } else {
        "Create Scheduled Job"
    };

    let mut form = div()
        .id("sched-builder-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(16.0))
        .gap(px(12.0))
        .overflow_y_scroll();

    // Header + save/delete bar
    let existing_id = st.editing_job_id.filter(|_| !st.creating_new);
    form = form.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon("sliders", 14.5, tokens.accent_sage))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(tokens.text_primary)
                            .child(heading),
                    )
                    .child(toggle_chip(
                        "sched-enabled",
                        "Enabled",
                        st.enabled,
                        tokens.status_ok,
                        tokens,
                        cx,
                        |s, v| s.enabled = v,
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .when_some(existing_id, |el, job_id| {
                        el.child(
                            tinted_button(
                                "sched-delete-btn",
                                "Delete Job",
                                tokens.status_err,
                                tokens,
                            )
                            .child(icon("trash", 12.0, tokens.status_err))
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    match this.core.delete_scheduled_job(job_id) {
                                        Ok(_) => {
                                            this.scheduler.reset_builder_for_new();
                                            this.scheduler.creating_new = false;
                                            this.scheduler.selected_job_id = None;
                                            this.push_toast("Scheduled job deleted");
                                        }
                                        Err(err) => {
                                            this.push_toast(format!("Delete failed: {err}"))
                                        }
                                    }
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        primary_cta_button(
                            "sched-save-btn",
                            if is_editing { "Save Job" } else { "Create Job" },
                            tokens,
                        )
                        .child(icon("check", 12.5, tokens.cta_fg))
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                save_builder_job(this, existing_id);
                                cx.notify();
                            },
                        )),
                    ),
            ),
    );

    if let Some(err) = st.form_error.as_ref() {
        form = form.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .py(px(7.0))
                .rounded(px(7.0))
                .bg(tokens.tint(tokens.status_err, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.status_err, 0.35))
                .text_size(px(11.5))
                .text_color(tokens.status_err)
                .child(icon("alert", 13.0, tokens.status_err))
                .child(err.clone()),
        );
    }

    // Identity section
    form = form.child(
        section_box("IDENTITY", "file", tokens)
            .child(field_row(
                "sched-name",
                "Name",
                &st.name_field,
                st.active_field == Some(SchedulerField::Name),
                SchedulerField::Name,
                None,
                tokens,
                cx,
            ))
            .child(field_row(
                "sched-desc",
                "Description",
                &st.description_field,
                st.active_field == Some(SchedulerField::Description),
                SchedulerField::Description,
                None,
                tokens,
                cx,
            )),
    );

    // Action & Target section
    form = form.child(render_action_target_section(ws, tokens, cx));

    // Schedule + live preview section
    form = form.child(render_schedule_section(ws, tokens, cx));

    // Safety & execution section
    form = form.child(render_safety_section(ws, tokens, cx));

    // AI & Webhook section
    form = form.child(render_notify_section(ws, existing_id, tokens, cx));

    form.into_any_element()
}

fn render_action_target_section(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let mut action_row = div().flex().flex_row().flex_wrap().gap(px(4.0));
    for (idx, (kind, label)) in ACTION_KINDS.into_iter().enumerate() {
        let active = st.action_kind == kind;
        action_row = action_row.child(
            select_chip(
                ("sched-action", idx),
                label,
                active,
                tokens.accent_sage,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.action_kind = kind;
                if kind == ActionKind::Snippet
                    && this.scheduler.selected_snippet_id.is_none()
                    && let Some(first) = this.core.snippets.first()
                {
                    this.scheduler.snippet_index = 0;
                    this.scheduler.selected_snippet_id = Some(first.id);
                }
                cx.notify();
            })),
        );
    }

    let action_detail: AnyElement = match st.action_kind {
        ActionKind::Snippet => render_snippet_picker(ws, tokens, cx),
        ActionKind::Command => field_row(
            "sched-cmd",
            "Command",
            &st.command_field,
            st.active_field == Some(SchedulerField::Command),
            SchedulerField::Command,
            Some("terminal"),
            tokens,
            cx,
        )
        .into_any_element(),
        ActionKind::PqcAudit => toggle_chip(
            "sched-pqc-fail",
            "Fail on classical KEX",
            st.fail_on_classical,
            tokens.ai_amber,
            tokens,
            cx,
            |s, v| s.fail_on_classical = v,
        )
        .into_any_element(),
        ActionKind::VaultBackup => toggle_chip(
            "sched-backup-enc",
            "Encrypt export",
            st.encrypt_export,
            tokens.status_ok,
            tokens,
            cx,
            |s, v| s.encrypt_export = v,
        )
        .into_any_element(),
        ActionKind::TunnelHealth => toggle_chip(
            "sched-tunnel-restart",
            "Auto-restart unhealthy tunnels",
            st.auto_restart_tunnels,
            tokens.accent_sage,
            tokens,
            cx,
            |s, v| s.auto_restart_tunnels = v,
        )
        .into_any_element(),
        ActionKind::AiSummary => toggle_chip(
            "sched-ai-llm",
            "Use configured LLM",
            st.ai_use_llm,
            tokens.ai_amber,
            tokens,
            cx,
            |s, v| s.ai_use_llm = v,
        )
        .into_any_element(),
        ActionKind::InventorySync => div()
            .text_size(px(11.0))
            .text_color(tokens.text_muted)
            .child("Syncs all enabled inventory sources in the active workspace.")
            .into_any_element(),
    };

    let mut target_row = div().flex().flex_row().flex_wrap().gap(px(4.0));
    for (idx, (kind, label)) in TARGET_KINDS.into_iter().enumerate() {
        let active = st.target_kind == kind;
        target_row = target_row.child(
            select_chip(
                ("sched-target", idx),
                label,
                active,
                tokens.accent_steel,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.target_kind = kind;
                cx.notify();
            })),
        );
    }
    let needs_target_value = matches!(
        st.target_kind,
        TargetKind::Tag | TargetKind::Group | TargetKind::Host
    );

    section_box("ACTION & TARGET", "terminal", tokens)
        .child(action_row)
        .child(action_detail)
        .child(div().h(px(2.0)))
        .child(target_row)
        .when(needs_target_value, |el| {
            el.child(field_row(
                "sched-target-val",
                "Target Value",
                &st.target_value_field,
                st.active_field == Some(SchedulerField::TargetValue),
                SchedulerField::TargetValue,
                Some("server"),
                tokens,
                cx,
            ))
        })
        .into_any_element()
}

fn render_snippet_picker(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    if ws.core.snippets.is_empty() {
        return div()
            .text_size(px(11.0))
            .text_color(tokens.ai_amber)
            .child("No saved snippets in this workspace yet.")
            .into_any_element();
    }
    let mut row = div().flex().flex_row().flex_wrap().gap(px(4.0));
    for (idx, snip) in ws.core.snippets.iter().enumerate() {
        let sid = snip.id;
        let active = ws.scheduler.selected_snippet_id == Some(sid);
        row = row.child(
            select_chip(
                ("sched-snip", idx),
                snip.name.clone(),
                active,
                tokens.accent_sage,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.scheduler.snippet_index = idx;
                this.scheduler.selected_snippet_id = Some(sid);
                cx.notify();
            })),
        );
    }
    row.into_any_element()
}
