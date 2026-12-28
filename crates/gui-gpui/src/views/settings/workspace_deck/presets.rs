//! Workspace preset selector card.

use bssh_gui_core::settings_store::WorkspacePreset;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{sculpted_card, section_eyebrow};
use crate::theme_bridge::{PaletteTokens, icon};

const PRESETS: [(WorkspacePreset, &str, &str); 3] = [
    (
        WorkspacePreset::MinimalSsh,
        "Minimal SSH",
        "Focused terminal, fleet, and settings with zero extra modules.",
    ),
    (
        WorkspacePreset::Operator,
        "Operator (Default)",
        "Balanced day-to-day setup with Files, Tunnels, Snippets, Trust, and AI Jail.",
    ),
    (
        WorkspacePreset::FullEnterprise,
        "Full Enterprise",
        "Enables every module including Teams, Pair Ops, Vault, Kerberos, and Cloud Sources.",
    ),
];

pub(in crate::views::settings) fn render_presets_card(
    _ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut row = div().flex().flex_row().flex_wrap().gap(px(10.0)).w_full();
    for (idx, (preset, label, summary)) in PRESETS.into_iter().enumerate() {
        let hover_wash = tokens.hover_wash();
        row = row.child(
            div()
                .id(("settings-workspace-preset", idx))
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(195.0))
                .p(px(13.0))
                .gap(px(5.0))
                .rounded(px(10.0))
                .bg(tokens.tint(tokens.bg_base, 0.52))
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash).border_color(tokens.accent_sage))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.apply_workspace_preset(preset);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tokens.text_primary)
                                .child(label),
                        )
                        .child(icon("sliders", 12.5, tokens.accent_sage)),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(summary),
                ),
        );
    }

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(18.0))
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(icon("sliders", 14.0, tokens.accent_sage))
                .child(section_eyebrow("WORKSPACE PRESETS", tokens)),
        )
        .child(row)
        .into_any_element()
}
