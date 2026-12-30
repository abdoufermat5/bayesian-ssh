//! Tab 3 (`Signed Audit`): Ed25519 + SHA-256 hash-chain verification and entry viewer.

use std::sync::Arc;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px, uniform_list};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, sculpted_card};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_signed_audit_tab(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let audit_snap = ws.core.ai_control.audit_snapshot();
    let audit = &audit_snap.summary;
    let chain_color = if audit_snap.verifying {
        tokens.ai_amber
    } else if audit.ok {
        tokens.status_ok
    } else {
        tokens.status_err
    };

    let chain_title = if audit_snap.verifying {
        "Verifying Ed25519 + SHA-256 Hash Chain in background...".to_string()
    } else if audit.ok {
        format!(
            "Ed25519 + SHA-256 Hash Chain Verified · {} entry(ies)",
            audit.entries
        )
    } else if let Some(seq) = audit.first_bad {
        format!("Tamper Alert — Hash/Signature Failure at Entry #{seq}")
    } else {
        "Audit Chain Verification Failed".to_string()
    };

    let chain_sub = audit.error.clone().unwrap_or_else(|| {
        "Every tool call, approval decision, circuit-breaker event, and kill switch is chained and signed locally."
            .to_string()
    });

    let verify_card = div()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(11.0))
        .bg(tokens.tint(chain_color, 0.10))
        .border_1()
        .border_color(tokens.tint(chain_color, 0.38))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .min_w_0()
                .child(icon(
                    if audit.ok { "lock" } else { "alert" },
                    18.0,
                    chain_color,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(chain_color)
                                .child(chain_title),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_secondary)
                                .truncate()
                                .child(chain_sub),
                        ),
                ),
        )
        .child(
            ghost_button(
                "ai-audit-reverify",
                "Re-verify Chain",
                tokens.text_primary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                let ws_name = this.core.active_workspace.clone();
                this.core.ai_control.reverify_audit_async(&ws_name);
                cx.notify();
            })),
        );

    let body = if audit_snap.entries.is_empty() {
        sculpted_card(tokens)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .p(px(28.0))
            .gap(px(8.0))
            .child(icon("lock", 22.0, tokens.text_muted))
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(tokens.text_primary)
                    .child("No Signed AI Audit Entries Yet"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(tokens.text_secondary)
                    .child(
                        "Events appear here automatically once an MCP client runs commands in this workspace.",
                    ),
            )
            .into_any_element()
    } else {
        let entries = Arc::new(audit_snap.entries);
        let entry_count = entries.len();
        let tokens_copy = *tokens;
        let list = uniform_list(
            "ai-audit-entries-scroll",
            entry_count,
            cx.processor(move |_ws, range: std::ops::Range<usize>, _window, _cx| {
                let mut out = Vec::with_capacity(range.len());
                for idx in range {
                    let Some(line) = entries.get(idx) else {
                        continue;
                    };
                    let accent = match line.severity {
                        "ok" => tokens_copy.status_ok,
                        "warn" => tokens_copy.ai_amber,
                        "err" => tokens_copy.status_err,
                        _ => tokens_copy.accent_steel,
                    };
                    out.push(
                        div().h(px(40.0)).pb(px(6.0)).w_full().child(
                            div()
                                .id(("ai-audit-row", idx))
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .h_full()
                                .w_full()
                                .gap(px(10.0))
                                .px(px(12.0))
                                .rounded(px(8.0))
                                .bg(tokens_copy.tint(tokens_copy.bg_base, 0.52))
                                .border_1()
                                .border_color(tokens_copy.border_subtle)
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(8.0))
                                        .min_w_0()
                                        .flex_1()
                                        .child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(px(10.0))
                                                .text_color(tokens_copy.text_muted)
                                                .whitespace_nowrap()
                                                .child(format!("#{} · {}", line.seq, line.ts)),
                                        )
                                        .child(pill_chip(line.kind.clone(), accent, &tokens_copy))
                                        .child(
                                            div()
                                                .font_family(FONT_MONO)
                                                .text_size(px(11.0))
                                                .text_color(tokens_copy.text_primary)
                                                .truncate()
                                                .child(line.summary.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(10.0))
                                        .text_color(tokens_copy.text_muted)
                                        .whitespace_nowrap()
                                        .flex_shrink_0()
                                        .child(format!("sha256:{}", line.hash_prefix)),
                                ),
                        ),
                    );
                }
                out
            }),
        )
        .flex_1()
        .min_h_0()
        .w_full();

        sculpted_card(tokens)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p(px(10.0))
            .overflow_hidden()
            .child(list)
            .into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(10.0))
        .child(verify_card)
        .child(body)
        .into_any_element()
}
