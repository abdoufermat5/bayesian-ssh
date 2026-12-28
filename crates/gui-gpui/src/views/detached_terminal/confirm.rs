//! Inline confirmation scrim (multi-line paste / OSC 52) and search bar callbacks.

use gpui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px};

use super::DetachedTerminalWindow;
use crate::components::badges::{
    ghost_button, icon_button, key_cap, section_eyebrow, tinted_button,
};
use crate::components::overlays::PendingConfirmAction;
use crate::components::terminal_search_bar::SearchBarCallbacks;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

impl DetachedTerminalWindow {
    pub(super) fn render_inline_confirm_scrim(
        &self,
        tokens: &PaletteTokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (eyebrow, title, description, confirm_label, preview_text, is_osc52) =
            if let Some(ref action) = self.pending_confirm {
                match action {
                    PendingConfirmAction::MultilinePaste {
                        text, line_count, ..
                    } => (
                        "CONFIRM MULTI-LINE PASTE",
                        format!("Paste {line_count} lines into terminal?"),
                        "Multi-line text may immediately execute commands in the active shell."
                            .to_string(),
                        "Paste Anyway",
                        Some(text.clone()),
                        false,
                    ),
                    _ => return None,
                }
            } else if self.pending_osc52_read {
                (
                    "CLIPBOARD READ REQUEST",
                    "Allow terminal program to read clipboard?".to_string(),
                    "A program running inside this terminal requested OSC 52 clipboard read access."
                        .to_string(),
                    "Allow Read",
                    None,
                    true,
                )
            } else {
                return None;
            };

        let accent = tokens.ai_amber;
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
            let mut preview = div()
                .id("detached-confirm-paste-preview")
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
            for line in snippet.lines().take(40) {
                preview = preview.child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_secondary)
                        .truncate()
                        .child(if line.is_empty() {
                            " ".to_string()
                        } else {
                            line.to_string()
                        }),
                );
            }
            body = body.child(preview);
        }

        let card = div()
            .id("detached-confirm-card")
            .occlude()
            .w(px(440.0))
            .max_w(px(440.0))
            .flex()
            .flex_col()
            .rounded(px(14.0))
            .bg(tokens.dock_bg())
            .border_1()
            .border_color(tokens.dock_border())
            .shadow(shadow_island())
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_ev, _w, cx| {
                cx.stop_propagation();
            })
            .on_click(|_ev, _w, cx| {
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
                        icon_button("detached-confirm-close", "x", tokens.text_secondary, tokens)
                            .on_click(cx.listener(move |this, _ev, window, cx| {
                                if is_osc52 {
                                    this.pending_osc52_read = false;
                                } else {
                                    this.pending_confirm = None;
                                }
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
                                    "detached-confirm-cancel",
                                    "Cancel",
                                    tokens.text_secondary,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, window, cx| {
                                        if is_osc52 {
                                            this.pending_osc52_read = false;
                                        } else {
                                            this.pending_confirm = None;
                                        }
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                tinted_button(
                                    "detached-confirm-accept",
                                    confirm_label,
                                    accent,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    move |this, _ev, window, cx| {
                                        if is_osc52 {
                                            this.pending_osc52_read = false;
                                            this.execute_osc52_read(cx);
                                        } else {
                                            this.execute_pending_confirm(cx);
                                        }
                                        window.focus(&this.focus_handle, cx);
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            );

        Some(
            div()
                .id("detached-confirm-scrim")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(tokens.scrim())
                .on_click(cx.listener(move |this, _ev, window, cx| {
                    if is_osc52 {
                        this.pending_osc52_read = false;
                    } else {
                        this.pending_confirm = None;
                    }
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(card)
                .into_any_element(),
        )
    }

    pub(super) fn search_bar_callbacks(&self, cx: &mut Context<Self>) -> SearchBarCallbacks {
        let entity = cx.entity();
        let on_focus_ent = entity.clone();
        let on_case_ent = entity.clone();
        let on_regex_ent = entity.clone();
        let on_prev_ent = entity.clone();
        let on_next_ent = entity.clone();
        let on_close_ent = entity;

        SearchBarCallbacks {
            on_focus: Box::new(move |window, cx| {
                on_focus_ent.update(cx, |this, cx| {
                    this.term_search.open_and_focus();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
            on_toggle_case: Box::new(move |window, cx| {
                on_case_ent.update(cx, |this, cx| {
                    this.term_search.case_sensitive = !this.term_search.case_sensitive;
                    this.refresh_search();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
            on_toggle_regex: Box::new(move |window, cx| {
                on_regex_ent.update(cx, |this, cx| {
                    this.term_search.use_regex = !this.term_search.use_regex;
                    this.refresh_search();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
            on_prev: Box::new(move |window, cx| {
                on_prev_ent.update(cx, |this, cx| {
                    this.step_search(false);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
            on_next: Box::new(move |window, cx| {
                on_next_ent.update(cx, |this, cx| {
                    this.step_search(true);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
            on_close: Box::new(move |window, cx| {
                on_close_ent.update(cx, |this, cx| {
                    this.term_search.close();
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                });
            }),
        }
    }
}
