//! Reusable confirmation modal for destructive actions and multi-line terminal pastes.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};
use uuid::Uuid;

use super::overlay_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, key_cap, section_eyebrow, tinted_button,
};
use crate::components::motion::{ease_out_cubic, lerp};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Pending destructive or sensitive action awaiting explicit user confirmation.
#[derive(Debug, Clone)]
pub enum PendingConfirmAction {
    DeleteHost {
        id: Uuid,
        name: String,
    },
    DeleteRemotePath {
        path: String,
        name: String,
    },
    DeleteSnippet {
        id: Uuid,
        name: String,
    },
    DeleteTunnel {
        id: Uuid,
        name: String,
    },
    DeleteScheduledJob {
        id: Uuid,
        name: String,
    },
    MultilinePaste {
        session_id: Uuid,
        text: String,
        line_count: usize,
    },
    Osc52ClipboardRead {
        session_id: Uuid,
        session_title: String,
    },
}

impl PendingConfirmAction {
    fn metadata(&self) -> (&'static str, String, String, &'static str, bool) {
        match self {
            Self::DeleteHost { name, .. } => (
                "DELETE SSH HOST",
                format!("Remove '{name}' from your workspace?"),
                "This deletes the saved connection profile from local SQLite storage. Active terminal sessions remain open.".to_string(),
                "Delete Host",
                true,
            ),
            Self::DeleteRemotePath { path, name } => (
                "DELETE REMOTE PATH",
                format!("Delete '{name}' over SFTP?"),
                format!("Target: {path}\nThis action permanently removes the remote file or directory."),
                "Delete Remote",
                true,
            ),
            Self::DeleteSnippet { name, .. } => (
                "DELETE SNIPPET",
                format!("Delete snippet '{name}'?"),
                "This permanently removes the saved snippet/runbook from your local workspace.".to_string(),
                "Delete Snippet",
                true,
            ),
            Self::DeleteTunnel { name, .. } => (
                "DELETE TUNNEL",
                format!("Delete tunnel '{name}'?"),
                "If this tunnel is currently active, it will be stopped and removed from storage.".to_string(),
                "Delete Tunnel",
                true,
            ),
            Self::DeleteScheduledJob { name, .. } => (
                "DELETE SCHEDULED JOB",
                format!("Delete scheduled job '{name}'?"),
                "This permanently removes the job schedule and its saved webhook credentials from this workspace.".to_string(),
                "Delete Job",
                true,
            ),
            Self::MultilinePaste { line_count, .. } => (
                "CONFIRM MULTI-LINE PASTE",
                format!("Paste {line_count} lines into terminal?"),
                "Multi-line text may immediately execute commands in the active shell.".to_string(),
                "Paste Anyway",
                false,
            ),
            Self::Osc52ClipboardRead { session_title, .. } => (
                "CLIPBOARD READ REQUEST (OSC 52)",
                format!("Allow '{session_title}' to read your system clipboard?"),
                "A terminal program requested your current clipboard contents via OSC 52. Only approve if you trust this session.".to_string(),
                "Allow Read",
                false,
            ),
        }
    }
}

/// Renders the active confirmation modal, or an empty element when no confirmation is pending.
pub fn render_confirm_modal(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let Some(action) = ws.pending_confirm.as_ref() else {
        return div().into_any_element();
    };

    let (eyebrow, title, description, confirm_label, is_destructive) = action.metadata();
    let accent = if is_destructive {
        tokens.status_err
    } else {
        tokens.ai_amber
    };
    let preview_text = match action {
        PendingConfirmAction::MultilinePaste { text, .. } => Some(text.clone()),
        _ => None,
    };

    let mut body = div()
        .flex()
        .flex_col()
        .p(px(16.0))
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_primary)
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(tokens.text_secondary)
                .child(description),
        );

    if let Some(snippet) = preview_text {
        let preview_lines: Vec<String> = snippet
            .lines()
            .take(40)
            .map(|line| line.to_string())
            .collect();
        let mut preview = div()
            .id("confirm-paste-preview-scroll")
            .flex()
            .flex_col()
            .max_h(px(180.0))
            .p(px(10.0))
            .gap(px(2.0))
            .rounded(px(8.0))
            .bg(tokens.bg_base)
            .border_1()
            .border_color(tokens.border_subtle)
            .overflow_y_scroll();
        for line in preview_lines {
            preview = preview.child(
                div()
                    .font_family(FONT_MONO)
                    .text_size(px(11.0))
                    .text_color(tokens.text_secondary)
                    .truncate()
                    .child(if line.is_empty() {
                        " ".to_string()
                    } else {
                        line
                    }),
            );
        }
        body = body.child(preview);
    }

    let card = overlay_card(tokens, 460.0)
        .id("confirm-modal-card")
        .on_click(|_ev, _window, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("alert", 14.0, accent))
                        .child(section_eyebrow(eyebrow, tokens)),
                )
                .child(
                    icon_button("confirm-modal-close", "x", tokens.text_secondary, tokens)
                        .on_click(cx.listener(|this, _ev, window, cx| {
                            this.pending_confirm = None;
                            window.focus(&this.focus_handle, cx);
                            cx.notify();
                        })),
                ),
        )
        .child(body)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(12.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .bg(tokens.bg_surface)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(key_cap("Esc", tokens))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("cancel"),
                        )
                        .child(key_cap("Enter", tokens))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .child("confirm"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            ghost_button(
                                "confirm-modal-cancel",
                                "Cancel",
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, window, cx| {
                                    this.pending_confirm = None;
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            tinted_button("confirm-modal-accept", confirm_label, accent, tokens)
                                .on_click(cx.listener(|this, _ev, window, cx| {
                                    this.execute_pending_confirm(cx);
                                    window.focus(&this.focus_handle, cx);
                                    cx.notify();
                                })),
                        ),
                ),
        );

    let t = ease_out_cubic(ws.motion.overlay_reveal.value);
    let slide_y = lerp(10.0, 0.0, t);

    div()
        .id("confirm-modal-scrim")
        .occlude()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .pt(px(slide_y))
        .opacity(t)
        .bg(tokens.scrim())
        .on_click(cx.listener(|this, _ev, window, cx| {
            this.pending_confirm = None;
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(card)
        .into_any_element()
}
