//! Command Palette (`^K`) overlay for host search, actions, and workspace switching.

use bssh_gui_core::events::{OverlayKind, WorkspaceMode};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::overlay_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    key_cap, pqc_badge, primary_cta_button, section_eyebrow, source_badge,
};
use crate::components::text_input::render_text_field;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

#[derive(Clone, Copy)]
enum SpotlightAction {
    AddHost,
    NewLocalShell,
    OpenTunnels,
    OpenSnippets,
    OpenPairOps,
    ImportSshConfig,
    UnlockVault,
    RunSecurityAudit,
    KeyboardShortcuts,
    CustomizeWorkspace,
}

pub(super) fn render_spotlight_modal(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let raw_query = &ws.spotlight_field.value;
    let query_lc = raw_query.trim().to_ascii_lowercase();
    let items = ws.core.spotlight_filter(raw_query, ws.spotlight_pq_only);
    let pq_only = ws.spotlight_pq_only;
    let hover_wash = tokens.hover_wash();
    let modules = &ws.core.settings.modules;

    let mut list = div()
        .id("spotlight-list-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(10.0))
        .gap(px(4.0))
        .overflow_y_scroll();

    // ── SAVED HOSTS ───────────────────────────────────────────────────────
    list = list.child(
        div()
            .px(px(6.0))
            .pb(px(4.0))
            .child(section_eyebrow("SAVED HOSTS", tokens)),
    );

    if items.is_empty() {
        let mut empty = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(px(12.0))
            .py(px(12.0))
            .rounded(px(8.0))
            .bg(tokens.bg_surface)
            .border_1()
            .border_color(tokens.border_subtle)
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(tokens.text_muted)
                    .child(if ws.core.fleet.is_empty() {
                        "No saved SSH connections yet."
                    } else {
                        "No matching hosts for the current query."
                    }),
            );
        if ws.core.fleet.is_empty() {
            empty = empty.child(
                primary_cta_button("spotlight-add-first-host", "Add Host", tokens).on_click(
                    cx.listener(|this, _ev, window, cx| {
                        this.open_add_host_modal();
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }),
                ),
            );
        }
        list = list.child(empty);
    } else {
        for (idx, item) in items.iter().enumerate() {
            let host_name = item.name.clone();
            let host_id = item.id;
            let latency_label = item
                .latency_ms
                .map(|ms| format!("{ms} ms"))
                .unwrap_or_else(|| "--".to_string());
            list = list.child(
                div()
                    .id(("spotlight-item", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(7.5))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        this.core.set_overlay(OverlayKind::None);
                        this.spotlight_field.clear();
                        match this.core.connect_fleet_item(host_id) {
                            Ok(_) => {
                                window.focus(&this.focus_handle, cx);
                                this.push_toast(format!("Connected to {host_name}"));
                            }
                            Err(err) => {
                                this.push_toast(format!("Connect failed ({host_name}): {err}"));
                            }
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(icon("server", 13.0, tokens.accent_sage))
                            .child(source_badge(&item.source_kind, tokens))
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tokens.text_primary)
                                    .whitespace_nowrap()
                                    .child(item.name.clone()),
                            )
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(11.0))
                                    .text_color(tokens.text_muted)
                                    .truncate()
                                    .child(item.host_uri.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .flex_shrink_0()
                            .child(
                                div()
                                    .font_family(FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(tokens.text_muted)
                                    .child(latency_label),
                            )
                            .child(pqc_badge(&item.pqc, tokens)),
                    ),
            );
        }
    }

    // ── ACTIONS ───────────────────────────────────────────────────────────
    let actions = [
        (
            "plus",
            "Add New SSH Host",
            "Modal",
            SpotlightAction::AddHost,
            true,
        ),
        (
            "terminal",
            "New Local Shell",
            "^T",
            SpotlightAction::NewLocalShell,
            true,
        ),
        (
            "network",
            "Open Tunnels Drawer",
            "Drawer",
            SpotlightAction::OpenTunnels,
            modules.tunnels,
        ),
        (
            "zap",
            "Open Snippets Drawer",
            "Drawer",
            SpotlightAction::OpenSnippets,
            modules.snippets,
        ),
        (
            "users",
            "Open Pair Ops Live Room",
            "E2E",
            SpotlightAction::OpenPairOps,
            modules.pair_ops,
        ),
        (
            "download",
            "Import ~/.ssh/config",
            "Import",
            SpotlightAction::ImportSshConfig,
            true,
        ),
        (
            "lock",
            "Unlock Password Vault",
            "Vault",
            SpotlightAction::UnlockVault,
            modules.credentials_vault,
        ),
        (
            "shield",
            "Run Security Audit",
            "Audit",
            SpotlightAction::RunSecurityAudit,
            modules.trust,
        ),
        (
            "sliders",
            "Keyboard Shortcuts",
            "Help",
            SpotlightAction::KeyboardShortcuts,
            true,
        ),
        (
            "settings",
            "Customize Workspace & Deck (Settings)",
            "^,",
            SpotlightAction::CustomizeWorkspace,
            true,
        ),
    ];

    let visible_actions: Vec<_> = actions
        .into_iter()
        .filter(|(_ic, label, hint, _act, enabled)| {
            *enabled
                && (query_lc.is_empty()
                    || label.to_ascii_lowercase().contains(&query_lc)
                    || hint.to_ascii_lowercase().contains(&query_lc))
        })
        .collect();

    if !visible_actions.is_empty() {
        list = list.child(
            div()
                .px(px(6.0))
                .pt(px(10.0))
                .pb(px(4.0))
                .child(section_eyebrow("ACTIONS", tokens)),
        );
        for (idx, (icon_name, label, hint, act, _enabled)) in
            visible_actions.into_iter().enumerate()
        {
            list = list.child(
                div()
                    .id(("spotlight-action", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        this.spotlight_field.clear();
                        dispatch_spotlight_action(this, act);
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon(icon_name, 13.0, tokens.accent_sage))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(tokens.text_primary)
                                    .child(label),
                            ),
                    )
                    .child(key_cap(hint, tokens)),
            );
        }
    }

    // ── WORKSPACES ────────────────────────────────────────────────────────
    let jumps: [(&'static str, &'static str, WorkspaceMode, &'static str); 8] = [
        ("terminal", "Terminal Workspace", WorkspaceMode::Focus, "^1"),
        ("network", "Topology Canvas", WorkspaceMode::Canvas, "^2"),
        ("server", "Fleet Inventory", WorkspaceMode::Fleet, "^3"),
        ("folder", "Local & SFTP Files", WorkspaceMode::Files, "^4"),
        ("shield", "Trust & PQC Posture", WorkspaceMode::Trust, "^5"),
        ("sparkles", "AI Jail Gate", WorkspaceMode::AiJail, "^6"),
        ("play", "Signed Session Replay", WorkspaceMode::Replay, "^7"),
        (
            "settings",
            "Preferences & Themes",
            WorkspaceMode::Settings,
            "^,",
        ),
    ];

    let visible_jumps: Vec<_> = jumps
        .into_iter()
        .filter(|(_icon, label, mode, _sc)| {
            modules.is_mode_enabled(*mode)
                && (query_lc.is_empty() || label.to_ascii_lowercase().contains(&query_lc))
        })
        .collect();

    if !visible_jumps.is_empty() {
        list = list.child(
            div()
                .px(px(6.0))
                .pt(px(10.0))
                .pb(px(4.0))
                .child(section_eyebrow("WORKSPACES", tokens)),
        );
        for (idx, (icon_name, label, mode, shortcut)) in visible_jumps.into_iter().enumerate() {
            list = list.child(
                div()
                    .id(("spotlight-jump", idx))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_wash))
                    .on_click(cx.listener(move |this, _ev, window, cx| {
                        this.core.set_mode(mode);
                        this.core.set_overlay(OverlayKind::None);
                        window.focus(&this.focus_handle, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(icon(icon_name, 13.0, tokens.text_muted))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(tokens.text_secondary)
                                    .child(label),
                            ),
                    )
                    .child(key_cap(shortcut, tokens)),
            );
        }
    }

    overlay_card(tokens, 620.0)
        .id("spotlight-modal-card")
        .on_click(|_ev, _window, _cx| {})
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(12.0))
                .py(px(10.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(render_text_field(
                    "spotlight-search-input",
                    &ws.spotlight_field,
                    true,
                    Some("search"),
                    tokens,
                )))
                .child(
                    div()
                        .id("spotlight-pq-filter")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(if pq_only {
                            tokens.tint(tokens.status_ok, 0.20)
                        } else {
                            tokens.tint(tokens.text_primary, 0.05)
                        })
                        .border_1()
                        .border_color(if pq_only {
                            tokens.tint(tokens.status_ok, 0.50)
                        } else {
                            tokens.border_subtle
                        })
                        .cursor_pointer()
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.spotlight_pq_only = !this.spotlight_pq_only;
                            cx.notify();
                        }))
                        .child(icon(
                            "shield",
                            11.5,
                            if pq_only {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
                        ))
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if pq_only {
                                    tokens.status_ok
                                } else {
                                    tokens.text_secondary
                                })
                                .child("PQ Only"),
                        ),
                )
                .child(key_cap("Esc", tokens)),
        )
        .child(list)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .bg(tokens.bg_surface)
                .text_size(px(10.5))
                .text_color(tokens.text_muted)
                .child("Press Enter to connect to top host")
                .child("Actions & workspaces follow enabled modules"),
        )
        .into_any_element()
}

fn dispatch_spotlight_action(ws: &mut BsshWorkspace, action: SpotlightAction) {
    match action {
        SpotlightAction::AddHost => {
            ws.core.set_overlay(OverlayKind::None);
            ws.open_add_host_modal();
        }
        SpotlightAction::NewLocalShell => {
            ws.core.set_overlay(OverlayKind::None);
            if let Err(err) = ws.core.spawn_local_shell("shell") {
                ws.push_toast(format!("Failed to open local shell: {err}"));
            }
        }
        SpotlightAction::OpenTunnels => ws.toggle_overlay(OverlayKind::Tunnels),
        SpotlightAction::OpenSnippets => ws.toggle_overlay(OverlayKind::Snippets),
        SpotlightAction::OpenPairOps => ws.toggle_overlay(OverlayKind::PairOps),
        SpotlightAction::ImportSshConfig => {
            ws.core.set_overlay(OverlayKind::None);
            match ws.core.import_ssh_config() {
                Ok(count) => ws.push_toast(format!("Imported {count} host(s) from ~/.ssh/config")),
                Err(err) => ws.push_toast(format!("SSH config import failed: {err}")),
            }
        }
        SpotlightAction::UnlockVault => {
            ws.core.set_overlay(OverlayKind::None);
            ws.settings_tab = 3;
            ws.core.set_mode(WorkspaceMode::Settings);
        }
        SpotlightAction::RunSecurityAudit => {
            ws.core.set_overlay(OverlayKind::None);
            ws.trust_tab = 2;
            ws.core.set_mode(WorkspaceMode::Trust);
            ws.core.run_security_audit();
            ws.push_toast("Started security posture audit");
        }
        SpotlightAction::KeyboardShortcuts => ws.toggle_overlay(OverlayKind::Shortcuts),
        SpotlightAction::CustomizeWorkspace => {
            ws.core.set_overlay(OverlayKind::None);
            ws.settings_tab = 0;
            ws.core.set_mode(WorkspaceMode::Settings);
        }
    }
}
