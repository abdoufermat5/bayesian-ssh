//! Warp-style inline command approval card with edit, insert-only, and reframe controls.

use bssh_gui_core::ai_control::PendingCommandApproval;
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};
use uuid::Uuid;

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, risk_badge, status_dot, tinted_button};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens};

pub(super) fn render_approval_card(
    ws: &BsshWorkspace,
    sid: Uuid,
    pending: &PendingCommandApproval,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let destructive = pending.is_destructive_or_denied;
    let border_accent = if destructive {
        tokens.status_err
    } else {
        tokens.ai_amber
    };
    let display_cmd = if ws.ai_assistant.approval_edit_open
        && ws.ai_assistant.approval_edit_id == Some(pending.id)
    {
        ws.ai_assistant.approval_edit_field.value.clone()
    } else {
        pending.editable_command.clone()
    };
    let prefill_cmd = display_cmd.clone();
    let initial_edit_cmd = pending.editable_command.clone();
    let pending_id = pending.id;
    let edit_active =
        ws.ai_assistant.approval_edit_open && ws.ai_assistant.approval_edit_id == Some(pending.id);

    let mut card = div()
        .id("ai-approval-card")
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .gap(px(7.0))
        .p(px(11.0))
        .rounded(px(10.0))
        .bg(tokens.bg_elevated)
        .border_1()
        .border_color(tokens.tint(border_accent, 0.45))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .w_full()
                .min_w_0()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .flex_1()
                        .child(status_dot(border_accent, 6.0))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(border_accent)
                                .child(if destructive {
                                    "ACTION BLOQUÉE / DESTRUCTIVE"
                                } else {
                                    "APPROBATION REQUISE"
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .child(risk_badge(&pending.risk_level, tokens)),
                ),
        );

    if edit_active && !destructive {
        card = card.child(
            render_text_field(
                "ai-approval-edit-input",
                &ws.ai_assistant.approval_edit_field,
                ws.ai_assistant.approval_edit_focused,
                Some("terminal"),
                tokens,
            )
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.ai_assistant.approval_edit_focused = true;
                this.ai_assistant.approval_reframe_focused = false;
                this.ai_assistant.composer_focused = false;
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        );
    } else {
        card = card.child(
            div()
                .id("ai-approval-cmd-scroll")
                .w_full()
                .min_w_0()
                .max_h(px(150.0))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(7.0))
                .bg(tokens.bg_base)
                .border_1()
                .border_color(tokens.border_subtle)
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .line_height(px(15.0))
                .text_color(tokens.text_primary)
                .child(pending.command.clone()),
        );
    }

    card = card
        .when(!pending.explanation.trim().is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(11.0))
                    .line_height(px(15.5))
                    .text_color(tokens.text_secondary)
                    .child(pending.explanation.clone()),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(2.5))
                .text_size(px(10.5))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_color(tokens.text_secondary)
                        .child(format!("Impact: {}", pending.impact)),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_color(tokens.text_muted)
                        .child(format!("Rollback: {}", pending.rollback)),
                ),
        )
        .when(!pending.risk_tags.is_empty(), |el| {
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.0))
                    .children(
                        pending
                            .risk_tags
                            .iter()
                            .map(|tag| pill_chip(tag.clone(), border_accent, tokens)),
                    ),
            )
        })
        .when(!pending.reason.trim().is_empty(), |el| {
            el.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(10.0))
                    .line_height(px(14.0))
                    .text_color(tokens.text_muted)
                    .child(pending.reason.clone()),
            )
        });

    if ws.ai_assistant.approval_reframe_open && !destructive {
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div().flex_1().min_w_0().child(
                        render_text_field(
                            "ai-approval-reframe-input",
                            &ws.ai_assistant.approval_reframe_field,
                            ws.ai_assistant.approval_reframe_focused,
                            Some("refresh"),
                            tokens,
                        )
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.ai_assistant.approval_reframe_focused = true;
                            this.ai_assistant.approval_edit_focused = false;
                            this.ai_assistant.composer_focused = false;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                    ),
                )
                .child(
                    ghost_button(
                        "ai-approval-reframe-send",
                        "Envoyer",
                        tokens.accent_sage,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        let fb = this
                            .ai_assistant
                            .approval_reframe_field
                            .value
                            .trim()
                            .to_string();
                        if !fb.is_empty() {
                            this.core.ai_control.reframe_pending_command(sid, fb);
                            this.ai_assistant.approval_reframe_field.clear();
                            this.ai_assistant.approval_reframe_open = false;
                            this.ai_assistant.approval_reframe_focused = false;
                            this.wake_animations();
                        }
                        cx.notify();
                    })),
                ),
        );
    }

    // Action row:
    // SECURITY INVARIANT: destructive/denied commands MUST NOT expose an `Exécuter` button.
    let actions =
        if destructive {
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    tinted_button(
                        "ai-approval-insert-only",
                        "Insérer seulement",
                        tokens.ai_amber,
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        let safe =
                            bssh_gui_core::app_core::AppCore::sanitize_shell_prefill(&prefill_cmd);
                        if !safe.is_empty() && this.core.prefill_command_to_session(sid, &safe) {
                            this.core.ai_control.reject_pending_command(sid);
                            this.push_toast("Inserted command into prompt (not executed)");
                            window.focus(&this.focus_handle, cx);
                        } else {
                            this.push_toast_with_level(
                                ToastLevel::Warning,
                                "Unable to pre-fill command into active session",
                            );
                        }
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button("ai-approval-dismiss", "Ignorer", tokens.text_muted, tokens)
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.core.ai_control.reject_pending_command(sid);
                            cx.notify();
                        })),
                )
        } else {
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(5.0))
                .child(
                    tinted_button("ai-approval-run", "Exécuter", tokens.status_ok, tokens)
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            let edited = if this.ai_assistant.approval_edit_open
                                && this.ai_assistant.approval_edit_id == Some(pending_id)
                            {
                                let val = this
                                    .ai_assistant
                                    .approval_edit_field
                                    .value
                                    .trim()
                                    .to_string();
                                (!val.is_empty()).then_some(val)
                            } else {
                                None
                            };
                            if let Err(err) = this
                                .core
                                .ai_control
                                .approve_pending_command(sid, edited, true)
                            {
                                this.push_toast_with_level(
                                    ToastLevel::Warning,
                                    format!("Command blocked: {err}"),
                                );
                            }
                            this.ai_assistant.approval_edit_open = false;
                            this.ai_assistant.approval_edit_focused = false;
                            this.wake_animations();
                            cx.notify();
                        })),
                )
                .child(
                    ghost_button("ai-approval-edit", "Éditer", tokens.text_secondary, tokens)
                        .on_click(cx.listener(move |this, _ev, window, cx| {
                            let opening = !(this.ai_assistant.approval_edit_open
                                && this.ai_assistant.approval_edit_id == Some(pending_id));
                            this.ai_assistant.approval_edit_open = opening;
                            this.ai_assistant.approval_edit_id = Some(pending_id);
                            if opening {
                                this.ai_assistant
                                    .approval_edit_field
                                    .set_value(initial_edit_cmd.clone());
                                this.ai_assistant.approval_edit_focused = true;
                                this.ai_assistant.approval_reframe_focused = false;
                                this.ai_assistant.composer_focused = false;
                            } else {
                                this.ai_assistant.approval_edit_focused = false;
                            }
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                )
                .child(
                    ghost_button("ai-approval-insert", "Insérer", tokens.ai_amber, tokens)
                        .on_click(cx.listener(move |this, _ev, window, cx| {
                            let safe = bssh_gui_core::app_core::AppCore::sanitize_shell_prefill(
                                &prefill_cmd,
                            );
                            if !safe.is_empty() && this.core.prefill_command_to_session(sid, &safe)
                            {
                                this.core.ai_control.reject_pending_command(sid);
                                this.push_toast("Inserted command into prompt (not executed)");
                                window.focus(&this.focus_handle, cx);
                            }
                            cx.notify();
                        })),
                )
                .child(
                    ghost_button(
                        "ai-approval-reframe",
                        "Recadrer",
                        tokens.accent_steel,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        this.ai_assistant.approval_reframe_open =
                            !this.ai_assistant.approval_reframe_open;
                        this.ai_assistant.approval_reframe_focused =
                            this.ai_assistant.approval_reframe_open;
                        if this.ai_assistant.approval_reframe_focused {
                            this.ai_assistant.approval_edit_focused = false;
                            this.ai_assistant.composer_focused = false;
                        }
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    })),
                )
                .child(
                    ghost_button("ai-approval-dismiss", "Ignorer", tokens.text_muted, tokens)
                        .on_click(cx.listener(move |this, _ev, _window, cx| {
                            this.core.ai_control.reject_pending_command(sid);
                            this.ai_assistant.approval_edit_open = false;
                            this.ai_assistant.approval_reframe_open = false;
                            cx.notify();
                        })),
                )
        };

    div()
        .flex_shrink_0()
        .w_full()
        .min_w_0()
        .child(card.child(actions))
        .into_any_element()
}
