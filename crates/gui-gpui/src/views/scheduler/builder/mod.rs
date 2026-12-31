//! Job Builder & Editor pane with visual action cards, interactive target pickers,
//! mode-aware scheduling, progressive disclosure, and a sticky save footer.

pub(crate) mod helpers;
mod notify_section;
mod safety_section;
mod schedule_section;
mod target_picker;

use bayesian_ssh::models::ActionKind;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::state::{SchedulerField, TargetKind};
use crate::app::BsshWorkspace;
use crate::theme_bridge::{PaletteTokens, icon};

use helpers::{
    field_row, ghost_icon_button, primary_icon_button, save_builder_job, section_box,
    segment_button, segment_track, switch_row, toggle_switch,
};
use notify_section::render_notify_section;
use safety_section::render_safety_section;
use schedule_section::render_schedule_section;
use target_picker::{render_snippet_picker, render_target_detail};

const ACTION_CARDS: [(ActionKind, &str, &str, &str); 7] = [
    (
        ActionKind::Command,
        "terminal",
        "Shell Command",
        "Run a remote command",
    ),
    (
        ActionKind::Snippet,
        "file",
        "Saved Snippet",
        "Execute a workspace runbook",
    ),
    (
        ActionKind::PqcAudit,
        "shield",
        "PQC Audit",
        "Check ML-KEM handshakes",
    ),
    (
        ActionKind::InventorySync,
        "refresh",
        "Inventory Sync",
        "Refresh cloud & SSH sources",
    ),
    (
        ActionKind::VaultBackup,
        "lock",
        "Vault Backup",
        "Export encrypted snapshot",
    ),
    (
        ActionKind::TunnelHealth,
        "network",
        "Tunnel Health",
        "Verify & heal port forwards",
    ),
    (
        ActionKind::AiSummary,
        "cpu",
        "AI Digest",
        "Summarize fleet status",
    ),
];

const TARGET_KINDS: [(TargetKind, &str); 5] = [
    (TargetKind::WorkspaceLocal, "Workspace Local"),
    (TargetKind::AllHosts, "All Hosts"),
    (TargetKind::Tag, "By Tag"),
    (TargetKind::Group, "By Group"),
    (TargetKind::Host, "Specific Hosts"),
];

/// Renders the Job Builder / Editor form with a pinned bottom action bar.
pub(super) fn render_job_builder(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let existing_id = st.editing_job_id.filter(|_| !st.creating_new);
    let is_editing = existing_id.is_some();

    let mut form = div()
        .id("sched-builder-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(16.0))
        .gap(px(12.0))
        .overflow_y_scroll();

    if let Some(err) = st.form_error.as_ref() {
        form = form.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .px(px(12.0))
                .py(px(9.0))
                .rounded(px(8.0))
                .bg(tokens.tint(tokens.status_err, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.status_err, 0.36))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tokens.status_err)
                .child(icon("alert", 14.0, tokens.status_err))
                .child(err.clone()),
        );
    }

    // 1. Identity section
    form = form.child(
        section_box("IDENTITY", "Name & purpose", "file", tokens).child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
                .child(div().flex_1().min_w(px(210.0)).child(field_row(
                    "sched-name",
                    "Job Name",
                    &st.name_field,
                    st.active_field == Some(SchedulerField::Name),
                    SchedulerField::Name,
                    None,
                    tokens,
                    cx,
                )))
                .child(div().flex_1().min_w(px(230.0)).child(field_row(
                    "sched-desc",
                    "Description (optional)",
                    &st.description_field,
                    st.active_field == Some(SchedulerField::Description),
                    SchedulerField::Description,
                    None,
                    tokens,
                    cx,
                ))),
        ),
    );

    // 2. Action section
    form = form.child(render_action_section(ws, tokens, cx));

    // 3. Target section
    form = form.child(render_target_section(ws, tokens, cx));

    // 4. Schedule + live preview section
    form = form.child(render_schedule_section(ws, tokens, cx));

    // 5. Safety & execution policy section
    form = form.child(render_safety_section(ws, tokens, cx));

    // 6. AI & notifications section
    form = form.child(render_notify_section(ws, existing_id, tokens, cx));

    // Sticky bottom save/cancel bar
    let footer = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .px(px(16.0))
        .py(px(10.0))
        .border_t_1()
        .border_color(tokens.border_subtle)
        .bg(tokens.bg_surface)
        .flex_shrink_0()
        .child(
            div()
                .id("sched-footer-enabled")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, _window, cx| {
                    this.scheduler.enabled = !this.scheduler.enabled;
                    cx.notify();
                }))
                .child(toggle_switch(
                    "sched-footer-toggle",
                    st.enabled,
                    tokens.status_ok,
                    tokens,
                ))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if st.enabled {
                            tokens.text_primary
                        } else {
                            tokens.text_muted
                        })
                        .child(if st.enabled {
                            "Schedule enabled"
                        } else {
                            "Schedule paused"
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .when(st.creating_new, |el| {
                    el.child(
                        ghost_icon_button(
                            "sched-cancel-draft",
                            "x",
                            "Cancel",
                            tokens.text_secondary,
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.scheduler.reset_to_idle();
                            cx.notify();
                        })),
                    )
                })
                .child(
                    primary_icon_button(
                        "sched-save-btn",
                        "check",
                        if is_editing {
                            "Save Changes"
                        } else {
                            "Create Job"
                        },
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        save_builder_job(this, existing_id);
                        cx.notify();
                    })),
                ),
        );

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(form)
        .child(footer)
        .into_any_element()
}

fn render_action_section(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;
    let hover_wash = tokens.hover_wash();

    let mut action_grid = div().flex().flex_row().flex_wrap().gap(px(6.0)).w_full();

    for (idx, (kind, icon_name, title, subtitle)) in ACTION_CARDS.into_iter().enumerate() {
        let active = st.action_kind == kind;
        action_grid = action_grid.child(
            div()
                .id(("sched-action-card", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .min_w(px(154.0))
                .flex_1()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(7.5))
                .bg(if active {
                    tokens.tint(tokens.accent_sage, 0.13)
                } else {
                    tokens.tint(tokens.text_primary, 0.025)
                })
                .border_1()
                .border_color(if active {
                    tokens.tint(tokens.accent_sage, 0.45)
                } else {
                    tokens.border_subtle
                })
                .cursor_pointer()
                .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.action_kind = kind;
                    if kind == ActionKind::Snippet
                        && this.scheduler.selected_snippet_id.is_none()
                        && let Some(first) = this.core.snippets.first()
                    {
                        this.scheduler.snippet_index = 0;
                        this.scheduler.selected_snippet_id = Some(first.id);
                    }
                    if is_workspace_local_action(kind) {
                        this.scheduler.target_kind = TargetKind::WorkspaceLocal;
                    } else if this.scheduler.target_kind == TargetKind::WorkspaceLocal {
                        this.scheduler.target_kind = TargetKind::AllHosts;
                    }
                    this.scheduler.form_error = None;
                    cx.notify();
                }))
                .child(icon(
                    icon_name,
                    14.0,
                    if active {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if active {
                                    tokens.text_primary
                                } else {
                                    tokens.text_secondary
                                })
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .truncate()
                                .child(subtitle),
                        ),
                ),
        );
    }

    let action_detail: AnyElement = match st.action_kind {
        ActionKind::Snippet => render_snippet_picker(ws, tokens, cx),
        ActionKind::Command => field_row(
            "sched-cmd",
            "Remote Shell Command",
            &st.command_field,
            st.active_field == Some(SchedulerField::Command),
            SchedulerField::Command,
            Some("terminal"),
            tokens,
            cx,
        )
        .into_any_element(),
        ActionKind::PqcAudit => switch_row(
            "sched-pqc-fail",
            "Fail on classical key exchange",
            "Mark the run as failed if any host falls back to non-PQC KEX.",
            st.fail_on_classical,
            tokens.ai_amber,
            tokens,
            cx,
            |s, v| s.fail_on_classical = v,
        )
        .into_any_element(),
        ActionKind::VaultBackup => switch_row(
            "sched-backup-enc",
            "Encrypt backup archive",
            "Protect exported workspace vault snapshots with encryption at rest.",
            st.encrypt_export,
            tokens.status_ok,
            tokens,
            cx,
            |s, v| s.encrypt_export = v,
        )
        .into_any_element(),
        ActionKind::TunnelHealth => switch_row(
            "sched-tunnel-restart",
            "Auto-restart unhealthy tunnels",
            "Automatically reconnect degraded or dropped SSH port forwards.",
            st.auto_restart_tunnels,
            tokens.accent_sage,
            tokens,
            cx,
            |s, v| s.auto_restart_tunnels = v,
        )
        .into_any_element(),
        ActionKind::AiSummary => switch_row(
            "sched-ai-llm",
            "Use configured LLM for synthesis",
            "Generate a natural-language digest using your active AI provider.",
            st.ai_use_llm,
            tokens.ai_amber,
            tokens,
            cx,
            |s, v| s.ai_use_llm = v,
        )
        .into_any_element(),
        ActionKind::InventorySync => div()
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(7.0))
            .bg(tokens.tint(tokens.text_primary, 0.025))
            .border_1()
            .border_color(tokens.border_subtle)
            .text_size(px(11.0))
            .text_color(tokens.text_secondary)
            .child("Syncs all enabled cloud, SSH config, and infrastructure inventory sources in this workspace.")
            .into_any_element(),
    };

    section_box("ACTION", "What should run?", "terminal", tokens)
        .child(action_grid)
        .child(action_detail)
        .into_any_element()
}

fn render_target_section(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let st = &ws.scheduler;

    let mut track = segment_track(tokens).flex_wrap();
    for (idx, (kind, label)) in TARGET_KINDS.into_iter().enumerate() {
        let active = st.target_kind == kind;
        track = track.child(
            segment_button(("sched-target", idx), label, active, tokens).on_click(cx.listener(
                move |this, _ev, _window, cx| {
                    this.scheduler.target_kind = kind;
                    this.scheduler.form_error = None;
                    cx.notify();
                },
            )),
        );
    }

    section_box("TARGET SCOPE", "Where should it run?", "server", tokens)
        .child(track)
        .child(render_target_detail(ws, tokens, cx))
        .into_any_element()
}

fn is_workspace_local_action(kind: ActionKind) -> bool {
    matches!(
        kind,
        ActionKind::InventorySync
            | ActionKind::VaultBackup
            | ActionKind::TunnelHealth
            | ActionKind::AiSummary
    )
}
