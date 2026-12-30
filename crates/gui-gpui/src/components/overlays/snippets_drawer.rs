//! Snippets CRUD drawer with `Run`, `Edit`, `Delete`, `{{var}}` substitution,
//! and collapsible `+ New Snippet` / Edit form.

use bayesian_ssh::models::SnippetRisk;
use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::{PendingConfirmAction, overlay_card};
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, primary_cta_button, risk_badge, section_eyebrow,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const RISK_LEVELS: [(SnippetRisk, &str); 3] = [
    (SnippetRisk::Readonly, "Low"),
    (SnippetRisk::Mutating, "Medium"),
    (SnippetRisk::Destructive, "High"),
];

pub(super) fn render_snippets_drawer(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let any_has_vars = ws.core.snippets.iter().any(|s| s.command.contains("{{"));

    let mut rows = div()
        .id("snippets-drawer-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(12.0))
        .gap(px(8.0))
        .overflow_y_scroll();

    if ws.snippet_form_open {
        rows = rows.child(render_snippet_form(ws, tokens, cx));
    }

    if any_has_vars {
        rows = rows.child(
            div()
                .flex()
                .flex_col()
                .p(px(10.0))
                .gap(px(5.0))
                .rounded(px(9.0))
                .bg(tokens.tint(tokens.accent_steel, 0.08))
                .border_1()
                .border_color(tokens.tint(tokens.accent_steel, 0.28))
                .child(section_eyebrow("TEMPLATE VARIABLES (key=val, ...)", tokens))
                .child(
                    render_text_field(
                        "snippet-var-input",
                        &ws.snippet_var_field,
                        ws.snippet_var_focused,
                        Some("sliders"),
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, window, cx| {
                        this.snippet_var_focused = true;
                        this.snippet_active_field = None;
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    })),
                ),
        );
    }

    if ws.core.snippets.is_empty() {
        rows = rows.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .py(px(28.0))
                .px(px(20.0))
                .gap(px(8.0))
                .rounded(px(10.0))
                .bg(tokens.bg_surface)
                .border_1()
                .border_color(tokens.border_subtle)
                .child(icon("terminal", 20.0, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tokens.text_secondary)
                        .child("No saved snippets or runbooks"),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .text_center()
                        .child("Click + New Snippet to store reusable commands and run them in one click."),
                ),
        );
    } else {
        for (idx, snippet) in ws.core.snippets.iter().enumerate() {
            let snippet_id = snippet.id;
            let title = snippet.name.clone();
            let title_del = snippet.name.clone();
            let command = snippet.command.clone();
            let has_vars = command.contains("{{");
            rows = rows.child(
                div()
                    .flex()
                    .flex_col()
                    .p(px(12.0))
                    .gap(px(8.0))
                    .rounded(px(10.0))
                    .bg(tokens.bg_surface)
                    .border_1()
                    .border_color(if ws.editing_snippet_id == Some(snippet_id) {
                        tokens.accent_sage
                    } else {
                        tokens.border_subtle
                    })
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .min_w_0()
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(tokens.text_primary)
                                            .truncate()
                                            .child(snippet.name.clone()),
                                    )
                                    .child(risk_badge(&snippet.risk, tokens))
                                    .when(has_vars, |el| {
                                        el.child(pill_chip("{{vars}}", tokens.accent_steel, tokens))
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_shrink_0()
                                    .child(
                                        primary_cta_button(("snippet-run", idx), "Run", tokens)
                                            .on_click(cx.listener(move |this, _ev, window, cx| {
                                                let resolved = apply_snippet_vars(
                                                    &command,
                                                    &this.snippet_var_field.value,
                                                );
                                                this.core.set_overlay(OverlayKind::None);
                                                this.core.set_mode(WorkspaceMode::Focus);
                                                let payload = format!("{resolved}\n");
                                                let sent =
                                                    this.core.send_input_active(payload.as_bytes());
                                                window.focus(&this.focus_handle, cx);
                                                if sent > 0 {
                                                    this.push_toast(format!(
                                                        "Executed snippet \"{title}\""
                                                    ));
                                                } else {
                                                    this.push_toast(
                                                        "No active terminal session for snippet",
                                                    );
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        icon_button(
                                            ("snippet-edit", idx),
                                            "edit",
                                            tokens.text_secondary,
                                            tokens,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _ev, window, cx| {
                                                this.snippet_var_focused = false;
                                                this.open_edit_snippet(snippet_id);
                                                window.focus(&this.focus_handle, cx);
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        icon_button(
                                            ("snippet-delete", idx),
                                            "trash",
                                            tokens.status_err,
                                            tokens,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _ev, _window, cx| {
                                                this.request_confirm(
                                                    PendingConfirmAction::DeleteSnippet {
                                                        id: snippet_id,
                                                        name: title_del.clone(),
                                                    },
                                                );
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(7.0))
                            .bg(tokens.bg_base)
                            .border_1()
                            .border_color(tokens.border_subtle)
                            .font_family(FONT_MONO)
                            .text_size(px(11.0))
                            .text_color(tokens.text_secondary)
                            .child(snippet.command.clone()),
                    ),
            );
        }
    }

    overlay_card(tokens, 580.0)
        .id("snippets-drawer-card")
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
                        .child(icon("terminal", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("SNIPPETS & RUNBOOKS", tokens)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            ghost_button(
                                "snippets-new-toggle",
                                if ws.snippet_form_open {
                                    "Hide Form"
                                } else {
                                    "+ New Snippet"
                                },
                                tokens.accent_sage,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.snippet_form_open = !this.snippet_form_open;
                                    this.snippet_var_focused = false;
                                    if !this.snippet_form_open {
                                        this.editing_snippet_id = None;
                                    }
                                    this.snippet_active_field = this.snippet_form_open.then_some(0);
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            icon_button("snippets-close", "x", tokens.text_secondary, tokens)
                                .on_click(cx.listener(|this, _ev, _window, cx| {
                                    this.core.set_overlay(OverlayKind::None);
                                    cx.notify();
                                })),
                        ),
                ),
        )
        .child(rows)
        .into_any_element()
}

fn render_snippet_form(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let is_editing = ws.editing_snippet_id.is_some();
    let risk_idx = ws.snippet_risk_index.min(RISK_LEVELS.len() - 1);
    let (selected_risk, _) = RISK_LEVELS[risk_idx];
    let hover_wash = tokens.hover_wash();

    let mut risk_chips = div().flex().flex_row().items_center().gap(px(6.0));
    for (idx, (_risk, label)) in RISK_LEVELS.into_iter().enumerate() {
        let active = idx == risk_idx;
        let color = match idx {
            0 => tokens.status_ok,
            1 => tokens.ai_amber,
            _ => tokens.status_err,
        };
        risk_chips = risk_chips.child(
            div()
                .id(("snippet-risk-chip", idx))
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .bg(if active {
                    tokens.tint(color, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.60)
                })
                .border_1()
                .border_color(if active {
                    tokens.tint(color, 0.44)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active { color } else { tokens.text_secondary })
                .cursor_pointer()
                .when(!active, |el| el.hover(move |s| s.bg(hover_wash)))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.snippet_risk_index = idx;
                    cx.notify();
                }))
                .child(label),
        );
    }

    div()
        .flex()
        .flex_col()
        .p(px(12.0))
        .gap(px(9.0))
        .rounded(px(10.0))
        .bg(tokens.tint(tokens.bg_base, 0.62))
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.30))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow(
                    if is_editing {
                        "EDIT SNIPPET"
                    } else {
                        "NEW SNIPPET"
                    },
                    tokens,
                ))
                .child(risk_chips),
        )
        .child(snippet_field(0, Some("terminal"), ws, tokens, cx))
        .child(snippet_field(1, Some("zap"), ws, tokens, cx))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(snippet_field(
                    2,
                    Some("sliders"),
                    ws,
                    tokens,
                    cx,
                )))
                .child(
                    primary_cta_button(
                        "snippet-save-btn",
                        if is_editing {
                            "Update Snippet"
                        } else {
                            "Save Snippet"
                        },
                        tokens,
                    )
                    .on_click(cx.listener(move |this, _ev, _window, cx| {
                        let name = this.snippet_fields[0].value.trim().to_string();
                        let command = this.snippet_fields[1].value.trim().to_string();
                        let tags: Vec<String> = this.snippet_fields[2]
                            .value
                            .split(',')
                            .map(|t| t.trim().to_string())
                            .filter(|t| !t.is_empty())
                            .collect();
                        let result = if let Some(edit_id) = this.editing_snippet_id {
                            this.core.delete_snippet(edit_id).and_then(|()| {
                                this.core
                                    .create_snippet(name.clone(), command, tags, selected_risk)
                            })
                        } else {
                            this.core
                                .create_snippet(name.clone(), command, tags, selected_risk)
                        };
                        match result {
                            Ok(()) => {
                                for field in &mut this.snippet_fields {
                                    field.clear();
                                }
                                let verb = if this.editing_snippet_id.is_some() {
                                    "Updated"
                                } else {
                                    "Saved"
                                };
                                this.editing_snippet_id = None;
                                this.snippet_form_open = false;
                                this.snippet_active_field = None;
                                this.push_toast(format!("{verb} snippet \"{name}\""));
                            }
                            Err(err) => {
                                this.push_toast(format!("Save snippet failed: {err}"));
                            }
                        }
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}

fn snippet_field(
    idx: usize,
    icon_name: Option<&'static str>,
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    render_text_field(
        ("snippet-field", idx),
        &ws.snippet_fields[idx],
        ws.snippet_active_field == Some(idx),
        icon_name,
        tokens,
    )
    .on_click(cx.listener(move |this, _ev, window, cx| {
        this.snippet_var_focused = false;
        this.snippet_active_field = Some(idx);
        window.focus(&this.focus_handle, cx);
        cx.notify();
    }))
    .into_any_element()
}

fn apply_snippet_vars(template: &str, vars_input: &str) -> String {
    let mut output = template.to_string();
    for pair in vars_input.split(',') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if key.is_empty() {
            continue;
        }
        output = output.replace(&format!("{{{{{key}}}}}"), val);
        output = output.replace(&format!("{{{{ {key} }}}}"), val);
    }
    output
}
