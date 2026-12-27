//! Penpot Top 3-Island Pill Bar (`02.A` & `02.B`) — Brand, Sessions + Spotlight, and Telemetry.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{
    AnyElement, Context, Div, FontWeight, MouseButton, MouseDownEvent, Rgba, Stateful,
    WindowControlArea, div, img, prelude::*, px,
};

use crate::app::BsshWorkspace;
use crate::components::badges::{icon_button, key_cap, status_dot};
use crate::components::window_chrome::render_window_controls;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon, shadow_island};

/// Maximum number of active session tabs displayed inline inside `Island-Sessions`.
const MAX_VISIBLE_SESSION_TABS: usize = 4;

/// Renders the Penpot 3-Island floating top bar (`h: 42px`, `rounded_full`).
pub fn render_top_bar(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let sessions = ws.core.sessions.list_sessions();
    let active_session_id = ws.core.active_session_id();
    let host_count = ws.core.fleet.len();
    let live_count = sessions.len();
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
    let spotlight_open = matches!(ws.core.overlay, OverlayKind::Spotlight);
    let settings_active = matches!(ws.core.mode, WorkspaceMode::Settings);
    let hover_wash = tokens.hover_wash();

    // Left — Island-Brand
    let island_brand = island_shell(tokens)
        .gap(px(10.0))
        .flex_shrink_0()
        .child(
            div()
                .id("topbar-brand-home")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _ev, window, cx| {
                    reset_to_mode(this, WorkspaceMode::Canvas);
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                }))
                .child(img("brand/logo.svg").size(px(26.0)).flex_shrink_0())
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .whitespace_nowrap()
                        .child("bssh"),
                ),
        )
        .child(island_divider(tokens))
        .child(render_env_switcher(ws, tokens, cx));

    // Center — Island-Sessions (inline active session tabs + recessed Spotlight trigger)
    let mut session_strip = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_1()
        .min_w_0()
        .overflow_hidden();

    if sessions.is_empty() {
        session_strip = session_strip.child(
            div()
                .id("topbar-empty-shell")
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded_full()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash))
                .on_click(cx.listener(|this, _ev, window, cx| {
                    match this.core.spawn_local_shell("shell") {
                        Ok(_) => {
                            this.core.set_mode(WorkspaceMode::Canvas);
                            this.core.set_overlay(OverlayKind::None);
                            this.add_host_open = false;
                            window.focus(&this.focus_handle, cx);
                        }
                        Err(err) => this.push_toast(format!("Failed to open shell: {err}")),
                    }
                    cx.notify();
                }))
                .child(status_dot(tokens.text_muted, 5.5))
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(11.0))
                        .text_color(tokens.text_muted)
                        .whitespace_nowrap()
                        .child("Open local shell"),
                ),
        );
    } else {
        for (idx, session) in sessions.iter().take(MAX_VISIBLE_SESSION_TABS).enumerate() {
            let sid = session.id;
            let is_detached = ws.is_session_detached(sid);
            let is_foreign = session.workspace != ws.core.active_workspace;
            let foreign_env = is_foreign.then(|| session.workspace.clone());
            let is_active = active_session_id == Some(sid);
            let dot_color = if is_foreign {
                tokens.ai_amber
            } else if is_detached {
                tokens.accent_steel
            } else if is_active {
                tokens.status_ok
            } else {
                tokens.accent_sage
            };
            let pqc_tag = session.pqc.short_tag();
            let badge_fg = if session.pqc.is_pq() {
                tokens.status_ok
            } else if pqc_tag == "CL" {
                tokens.ai_amber
            } else {
                tokens.text_muted
            };

            session_strip = session_strip.child(
                div()
                    .id(("topbar-session-tab", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .px(px(10.0))
                    .min_w_0()
                    .rounded_full()
                    .bg(if is_active {
                        tokens.dock_active_bg()
                    } else {
                        tokens.tint(tokens.text_primary, 0.0)
                    })
                    .border_1()
                    .border_color(if is_active {
                        tokens.island_border()
                    } else {
                        tokens.tint(tokens.text_primary, 0.0)
                    })
                    .cursor_pointer()
                    .hover(move |s| if is_active { s } else { s.bg(hover_wash) })
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        if this.is_session_detached(sid) {
                            this.reattach_session(sid, window, cx);
                        } else {
                            this.core.set_active_session(sid);
                            if !matches!(
                                this.core.mode,
                                WorkspaceMode::Canvas | WorkspaceMode::Focus
                            ) {
                                this.core.set_mode(WorkspaceMode::Canvas);
                            }
                            window.focus(&this.focus_handle, cx);
                        }
                        this.core.set_overlay(OverlayKind::None);
                        this.add_host_open = false;
                        this.fleet_search_focused = false;
                        cx.notify();
                    }))
                    .child(status_dot(dot_color, 5.5))
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(11.0))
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
                            .max_w(px(116.0))
                            .truncate()
                            .child(session.title.clone()),
                    )
                    .when(is_detached, |el| {
                        el.child(icon("external-link", 10.5, tokens.accent_steel))
                    })
                    .when_some(foreign_env, |el, env_name| {
                        el.child(mini_tag(env_name, tokens.ai_amber, true, tokens))
                    })
                    .child(mini_tag(pqc_tag, badge_fg, false, tokens)),
            );
        }

        if live_count > MAX_VISIBLE_SESSION_TABS {
            session_strip = session_strip.child(
                div()
                    .px(px(5.0))
                    .font_family(FONT_MONO)
                    .text_size(px(10.0))
                    .text_color(tokens.text_muted)
                    .flex_shrink_0()
                    .child(format!("+{}", live_count - MAX_VISIBLE_SESSION_TABS)),
            );
        }
    }

    let search_trigger = div()
        .id("spotlight-trigger")
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded_full()
        .bg(tokens.bg_base)
        .border_1()
        .border_color(if spotlight_open {
            tokens.accent_sage
        } else {
            tokens.border_subtle
        })
        .flex_shrink_0()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(|this, _ev, window, cx| {
            this.add_host_open = false;
            this.fleet_search_focused = false;
            this.toggle_overlay(OverlayKind::Spotlight);
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(icon("search", 12.5, tokens.text_muted))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_muted)
                        .whitespace_nowrap()
                        .child("Jump or run..."),
                ),
        )
        .child(key_cap("^K", tokens));

    let island_sessions = island_shell(tokens)
        .justify_between()
        .flex_1()
        .min_w_0()
        .max_w(px(660.0))
        .gap(px(10.0))
        .child(session_strip)
        .child(search_trigger);

    // Right — Island-Telemetry
    let island_telemetry = island_shell(tokens)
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
            .on_click(cx.listener(|this, _ev, window, cx| {
                reset_to_mode(this, WorkspaceMode::Settings);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .child(island_divider(tokens))
        .child(render_window_controls("main-win-ctrl", tokens));

    div()
        .id("topbar-csd-drag")
        .window_control_area(WindowControlArea::Drag)
        .w_full()
        .px(px(20.0))
        .pt(px(14.0))
        .pb(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(14.0))
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _cx| {
            if ev.click_count >= 2 {
                window.zoom_window();
            } else {
                window.start_window_move();
            }
        })
        .child(island_brand)
        .child(island_sessions)
        .child(island_telemetry)
        .into_any_element()
}

fn reset_to_mode(this: &mut BsshWorkspace, mode: WorkspaceMode) {
    this.core.set_mode(mode);
    this.core.set_overlay(OverlayKind::None);
    this.add_host_open = false;
    this.fleet_search_focused = false;
    this.dock_hovered = false;
}

fn render_env_switcher(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Stateful<Div> {
    let open = ws.workspace_switcher_open;
    let hover_wash = tokens.hover_wash();
    div()
        .id("topbar-env-switcher")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(26.0))
        .px(px(8.0))
        .rounded_full()
        .bg(if open {
            tokens.dock_active_bg()
        } else {
            tokens.tint(tokens.text_primary, 0.0)
        })
        .border_1()
        .border_color(if open {
            tokens.tint(tokens.accent_sage, 0.36)
        } else {
            tokens.tint(tokens.text_primary, 0.0)
        })
        .cursor_pointer()
        .hover(move |s| s.bg(hover_wash))
        .on_click(cx.listener(|this, _ev, window, cx| {
            this.toggle_workspace_switcher();
            window.focus(&this.focus_handle, cx);
            cx.notify();
        }))
        .child(status_dot(tokens.accent_sage, 6.0))
        .child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if open {
                    tokens.text_primary
                } else {
                    tokens.text_secondary
                })
                .max_w(px(124.0))
                .truncate()
                .child(ws.core.active_workspace.clone()),
        )
        .child(icon(
            if open { "chevron-up" } else { "chevron-down" },
            12.0,
            if open {
                tokens.accent_sage
            } else {
                tokens.text_muted
            },
        ))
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

fn mini_tag(label: impl Into<String>, fg: Rgba, bordered: bool, tokens: &PaletteTokens) -> Div {
    div()
        .px(px(4.5))
        .py(px(1.0))
        .rounded(px(4.0))
        .bg(tokens.tint(fg, if bordered { 0.16 } else { 0.14 }))
        .when(bordered, |el| {
            el.border_1().border_color(tokens.tint(fg, 0.36))
        })
        .font_family(FONT_MONO)
        .text_size(px(if bordered { 8.5 } else { 9.0 }))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .flex_shrink_0()
        .child(label.into())
}

fn island_shell(tokens: &PaletteTokens) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .h(px(42.0))
        .px(px(14.0))
        .rounded_full()
        .bg(tokens.island_bg())
        .border_1()
        .border_color(tokens.island_border())
        .shadow(shadow_island())
        .on_mouse_down(MouseButton::Left, |_ev, _window, cx| {
            cx.stop_propagation();
        })
}

fn island_divider(tokens: &PaletteTokens) -> Div {
    div()
        .w(px(1.0))
        .h(px(18.0))
        .bg(tokens.island_border())
        .flex_shrink_0()
}
