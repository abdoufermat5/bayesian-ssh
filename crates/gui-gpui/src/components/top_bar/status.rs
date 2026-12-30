//! Right telemetry island: vault lock indicator, PQC readiness pill, counts, add host, updates,
//! settings button, and window controls.

use bssh_gui_core::events::WorkspaceMode;
use gpui::{Context, Div, FontWeight, Rgba, Stateful, div, prelude::*, px};

use super::{island_divider, island_shell, reset_to_mode};
use crate::app::BsshWorkspace;
use crate::components::badges::icon_button;
use crate::components::tooltip::text_tooltip;
use crate::components::window_chrome::render_window_controls;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_island_telemetry(
    ws: &BsshWorkspace,
    live_count: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Div {
    let host_count = ws.core.fleet.len();
    let pqc_pct = ws.core.pqc_summary.readiness_percent;
    let pqc_color = if host_count == 0 {
        tokens.accent_sage
    } else if pqc_pct >= 90.0 {
        tokens.status_ok
    } else if pqc_pct >= 70.0 {
        tokens.ai_amber
    } else {
        tokens.status_err
    };
    let show_pqc = ws.core.settings.modules.trust;
    let show_vault_locked =
        ws.core.settings.modules.credentials_vault && ws.core.vault_status.locked_with_creds;
    let update_pill = ws
        .core
        .should_show_update_pill()
        .map(|(version, ready_to_restart)| (version.to_string(), ready_to_restart));
    let settings_active = matches!(ws.core.mode, WorkspaceMode::Settings);

    island_shell(tokens)
        .gap(px(8.0))
        .flex_shrink_0()
        .when(show_vault_locked, |el| {
            el.child(
                telemetry_pill(
                    "topbar-vault-locked",
                    "lock",
                    "Vault".to_string(),
                    tokens.ai_amber,
                    tokens,
                )
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.settings_tab = 3;
                    reset_to_mode(this, WorkspaceMode::Settings);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                })),
            )
        })
        .when(show_pqc, |el| {
            el.child(
                telemetry_pill(
                    "topbar-pqc-badge",
                    "shield",
                    format!("PQC {pqc_pct:.0}%"),
                    pqc_color,
                    tokens,
                )
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.core.refresh_local_ssh_keys();
                    reset_to_mode(this, WorkspaceMode::Trust);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                })),
            )
        })
        .when(show_pqc || show_vault_locked, |el| {
            el.child(island_divider(tokens))
        })
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .whitespace_nowrap()
                .child(format!("{host_count} hosts · {live_count} live")),
        )
        .child(
            icon_button(
                "topbar-add-host",
                "plus",
                if ws.add_host_open {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                },
                tokens,
            )
            .when(ws.add_host_open, |el| {
                el.bg(tokens.dock_active_bg())
                    .border_color(tokens.island_border())
            })
            .tooltip(text_tooltip("New SSH host", tokens))
            .on_click(cx.listener(|this, _ev, window, cx| {
                this.open_add_host_modal();
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .when_some(update_pill, |el, (version, ready_to_restart)| {
            el.child(
                telemetry_pill(
                    "topbar-update-pill",
                    if ready_to_restart {
                        "refresh"
                    } else {
                        "download"
                    },
                    if ready_to_restart {
                        "Restart".to_string()
                    } else {
                        format!("v{version}")
                    },
                    if ready_to_restart {
                        tokens.ai_amber
                    } else {
                        tokens.accent_sage
                    },
                    tokens,
                )
                .on_click(cx.listener(|this, _ev, window, cx| {
                    this.settings_tab = 6;
                    reset_to_mode(this, WorkspaceMode::Settings);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                })),
            )
        })
        .child(
            icon_button(
                "topbar-settings",
                "settings",
                if settings_active {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                },
                tokens,
            )
            .when(settings_active, |el| {
                el.bg(tokens.dock_active_bg())
                    .border_color(tokens.island_border())
            })
            .tooltip(text_tooltip("Settings (Ctrl+,)", tokens))
            .on_click(cx.listener(|this, _ev, window, cx| {
                reset_to_mode(this, WorkspaceMode::Settings);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .child(island_divider(tokens))
        .child(render_window_controls("main-win-ctrl", tokens))
}

fn telemetry_pill(
    id: &'static str,
    icon_name: &'static str,
    label: String,
    accent: Rgba,
    tokens: &PaletteTokens,
) -> Stateful<Div> {
    let hover_wash = tokens.hover_wash();
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .h(px(26.0))
        .px(px(8.5))
        .rounded_full()
        .bg(tokens.tint(accent, 0.12))
        .border_1()
        .border_color(tokens.tint(accent, 0.28))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .child(icon(icon_name, 12.0, accent))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(accent)
                .whitespace_nowrap()
                .child(label),
        )
}
