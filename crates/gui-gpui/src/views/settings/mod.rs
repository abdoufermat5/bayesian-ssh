//! Settings view (`WorkspaceMode::Settings`).
//!
//! Two-column Linear/Zed-inspired settings workspace:
//! - Left navigation rail (210px) with 7 modular sections
//! - Right scrollable content pane (`id("settings-scroll")`)

mod appearance;
mod backup_profiles;
mod credentials_security;
mod llm;
mod terminal_prefs;
pub(crate) mod timezone;
mod updates;
mod workspace_deck;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, section_eyebrow};
use crate::theme_bridge::{PaletteTokens, icon};

const SETTINGS_TABS: [(&str, &str); 7] = [
    ("Workspace & Deck", "sliders"),
    ("Appearance", "columns"),
    ("Terminal & Logs", "terminal"),
    ("Credentials & Security", "shield"),
    ("Connections & Backup", "server"),
    ("AI & LLM", "cpu"),
    ("About & Updates", "download"),
];

/// Renders the 2-column Settings workspace with left navigation rail and scrollable right pane.
pub fn render_settings(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_tab = ws.settings_tab.min(SETTINGS_TABS.len() - 1);
    let hover_wash = tokens.hover_wash();

    let mut rail = div()
        .id("settings-nav-rail")
        .flex()
        .flex_col()
        .w(px(210.0))
        .flex_shrink_0()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(12.0))
        .py(px(14.0))
        .gap(px(4.0))
        .border_r_1()
        .border_color(tokens.border_subtle)
        .bg(tokens.tint(tokens.bg_surface, 0.45))
        .child(
            div()
                .px(px(10.0))
                .pb(px(8.0))
                .child(section_eyebrow("SETTINGS", tokens)),
        );

    for (idx, (label, icon_name)) in SETTINGS_TABS.into_iter().enumerate() {
        let is_active = active_tab == idx;
        rail = rail.child(
            div()
                .id(("settings-nav-tab", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(9.0))
                .h(px(34.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .bg(if is_active {
                    tokens.dock_active_bg()
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .border_1()
                .border_color(if is_active {
                    tokens.border_strong
                } else {
                    tokens.tint(tokens.text_primary, 0.0)
                })
                .cursor_pointer()
                .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.settings_tab = idx;
                    this.vault_passphrase_focused = false;
                    this.vault_secret_focused = false;
                    this.llm_active_field = None;
                    this.terminal_font_focused = false;
                    this.timezone_custom_focused = false;
                    cx.notify();
                }))
                .child(icon(
                    icon_name,
                    14.0,
                    if is_active {
                        tokens.accent_sage
                    } else {
                        tokens.text_muted
                    },
                ))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(if is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_active {
                            tokens.text_primary
                        } else {
                            tokens.text_secondary
                        })
                        .whitespace_nowrap()
                        .child(label),
                ),
        );
    }

    let mut content = div()
        .id("settings-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .px(px(20.0))
        .py(px(14.0))
        .gap(px(14.0))
        .overflow_y_scroll();

    content = match active_tab {
        0 => content
            .child(workspace_deck::render_presets_card(ws, tokens, cx))
            .child(workspace_deck::render_dock_builder_card(ws, tokens, cx))
            .child(workspace_deck::render_components_card(ws, tokens, cx)),
        1 => content
            .child(appearance::render_theme_card(ws, tokens, cx))
            .child(timezone::render_timezone_card(ws, tokens, cx))
            .child(appearance::render_gpu_effects_card(ws, tokens, cx)),
        2 => content
            .child(terminal_prefs::render_clipboard_mouse_card(ws, tokens, cx))
            .child(terminal_prefs::render_typography_cursor_card(
                ws, tokens, cx,
            ))
            .child(terminal_prefs::render_scrollback_safety_card(
                ws, tokens, cx,
            ))
            .child(terminal_prefs::render_mux_card(ws, tokens, cx)),
        3 => {
            let mut pane =
                content.child(credentials_security::render_pqc_policy_card(ws, tokens, cx));
            if ws.core.settings.modules.credentials_vault {
                pane = pane.child(credentials_security::render_vault_card(ws, tokens, cx));
            }
            pane
        }
        4 => content
            .child(backup_profiles::render_backup_card(ws, tokens, cx))
            .child(backup_profiles::render_environments_card(ws, tokens, cx))
            .child(backup_profiles::render_shortcuts_card(ws, tokens, cx)),
        5 => content.child(llm::render_llm_provider_card(ws, tokens, cx)),
        _ => content.child(updates::render_updates_tab(ws, tokens, cx)),
    };

    div()
        .flex()
        .flex_row()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .w_full()
        .child(rail)
        .child(content)
        .into_any_element()
}

/// Shared clean pill-switch toggle row used across Settings cards.
pub(super) fn render_switch_row(
    id: &'static str,
    title: &'static str,
    desc: &'static str,
    enabled: bool,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
    toggle: impl Fn(&mut BsshWorkspace) + 'static,
) -> AnyElement {
    let accent = if enabled {
        tokens.status_ok
    } else {
        tokens.text_muted
    };
    let hover_wash = tokens.hover_wash();

    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .w_full()
        .px(px(13.0))
        .py(px(10.0))
        .gap(px(12.0))
        .rounded(px(10.0))
        .bg(tokens.tint(tokens.bg_base, 0.50))
        .border_1()
        .border_color(if enabled {
            tokens.tint(tokens.status_ok, 0.34)
        } else {
            tokens.border_subtle
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(move |this, _ev, _window, cx| {
            toggle(this);
            cx.notify();
        }))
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
                        .text_color(tokens.text_primary)
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(tokens.text_muted)
                        .child(desc),
                ),
        )
        .child(pill_chip(
            if enabled { "ON" } else { "OFF" },
            accent,
            tokens,
        ))
        .into_any_element()
}
