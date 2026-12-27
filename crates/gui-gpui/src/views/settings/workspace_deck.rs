//! Workspace & Deck settings: presets, floating dock builder, and component toggles.

use bssh_gui_core::settings_store::{DockItemId, EnabledModules, WorkspacePreset};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::render_switch_row;
use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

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

fn dock_item_meta(item: DockItemId) -> (&'static str, &'static str) {
    match item {
        DockItemId::Canvas => ("Canvas", "terminal"),
        DockItemId::Focus => ("Focus", "columns"),
        DockItemId::Fleet => ("Fleet", "globe"),
        DockItemId::Files => ("Files", "folder"),
        DockItemId::Tunnels => ("Tunnels", "network"),
        DockItemId::Snippets => ("Snippets", "zap"),
        DockItemId::PairOps => ("Pair Ops", "users"),
        DockItemId::AiJail => ("AI Jail", "sparkles"),
        DockItemId::Trust => ("Trust", "shield"),
        DockItemId::Replay => ("Replay", "play"),
        DockItemId::Settings => ("Settings", "settings"),
    }
}

fn is_dock_item_module_enabled(item: DockItemId, modules: &EnabledModules) -> bool {
    match item {
        DockItemId::Canvas | DockItemId::Focus | DockItemId::Fleet | DockItemId::Settings => true,
        DockItemId::Files => modules.files,
        DockItemId::Tunnels => modules.tunnels,
        DockItemId::Snippets => modules.snippets,
        DockItemId::PairOps => modules.pair_ops,
        DockItemId::AiJail => modules.ai_jail,
        DockItemId::Trust => modules.trust,
        DockItemId::Replay => modules.replay,
    }
}

pub(super) fn render_presets_card(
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

pub(super) fn render_dock_builder_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let effective = ws.core.settings.effective_dock_items();
    let effective_len = effective.len();
    let modules = &ws.core.settings.modules;

    let mut list = div().flex().flex_col().gap(px(6.0)).w_full();
    for (idx, item) in DockItemId::ALL.into_iter().enumerate() {
        if !is_dock_item_module_enabled(item, modules) {
            continue;
        }
        let (label, icon_name) = dock_item_meta(item);
        let pinned = ws.core.settings.is_pinned_in_dock(item);
        let pos = effective.iter().position(|x| *x == item);
        let can_left = pos.is_some_and(|p| p > 0);
        let can_right = pos.is_some_and(|p| p + 1 < effective_len);
        let order_label = pos.map_or_else(|| "—".to_string(), |p| format!("#{}", p + 1));

        list = list.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(12.0))
                .py(px(8.0))
                .gap(px(10.0))
                .rounded(px(9.0))
                .bg(tokens.tint(tokens.bg_base, 0.50))
                .border_1()
                .border_color(if pinned {
                    tokens.tint(tokens.accent_sage, 0.30)
                } else {
                    tokens.border_subtle
                })
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(9.0))
                        .min_w_0()
                        .child(icon(
                            icon_name,
                            14.0,
                            if pinned {
                                tokens.accent_sage
                            } else {
                                tokens.text_muted
                            },
                        ))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if pinned {
                                    tokens.text_primary
                                } else {
                                    tokens.text_secondary
                                })
                                .child(label),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.0))
                                .text_color(tokens.text_muted)
                                .child(order_label),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(
                            ghost_button(
                                ("dock-move-left", idx),
                                "←",
                                if can_left {
                                    tokens.text_primary
                                } else {
                                    tokens.text_muted
                                },
                                tokens,
                            )
                            .when(can_left, |el| {
                                el.on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.core.settings.move_dock_item(item, -1);
                                    this.persist_settings();
                                    cx.notify();
                                }))
                            }),
                        )
                        .child(
                            ghost_button(
                                ("dock-move-right", idx),
                                "→",
                                if can_right {
                                    tokens.text_primary
                                } else {
                                    tokens.text_muted
                                },
                                tokens,
                            )
                            .when(can_right, |el| {
                                el.on_click(cx.listener(move |this, _ev, _window, cx| {
                                    this.core.settings.move_dock_item(item, 1);
                                    this.persist_settings();
                                    cx.notify();
                                }))
                            }),
                        )
                        .child(
                            ghost_button(
                                ("dock-pin-item", idx),
                                if pinned { "Pinned" } else { "Pin" },
                                if pinned {
                                    tokens.accent_sage
                                } else {
                                    tokens.text_secondary
                                },
                                tokens,
                            )
                            .on_click(cx.listener(
                                move |this, _ev, _window, cx| {
                                    this.core.settings.toggle_dock_item(item);
                                    this.persist_settings();
                                    cx.notify();
                                },
                            )),
                        ),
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
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("dock-in", 14.0, tokens.accent_steel))
                        .child(section_eyebrow("FLOATING DOCK (DECK) BUILDER", tokens)),
                )
                .child(pill_chip(
                    format!("{effective_len} pinned"),
                    tokens.accent_sage,
                    tokens,
                )),
        )
        .child(render_switch_row(
            "dock-always-expanded-toggle",
            "Keep Dock Pinned Open",
            "Stay expanded above the stage instead of collapsing to the bottom pill on idle.",
            ws.core.settings.dock_always_expanded,
            tokens,
            cx,
            |this| {
                let next = !this.core.settings.dock_always_expanded;
                this.core.settings.dock_always_expanded = next;
                this.dock_hovered = next;
                this.motion
                    .dock_expand
                    .set_target(if next { 1.0 } else { 0.0 });
                this.persist_settings();
                this.wake_animations();
            },
        ))
        .child(list)
        .into_any_element()
}

pub(super) fn render_components_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let m = &ws.core.settings.modules;
    let enabled_count = [
        m.files,
        m.tunnels,
        m.snippets,
        m.pair_ops,
        m.ai_jail,
        m.trust,
        m.teams,
        m.replay,
        m.credentials_vault,
        m.kerberos,
        m.cloud_sources,
    ]
    .into_iter()
    .filter(|v| *v)
    .count();

    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(18.0))
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .pb(px(4.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("server", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("COMPONENTS & MODULES", tokens)),
                )
                .child(pill_chip(
                    format!("{enabled_count}/11 enabled"),
                    tokens.text_secondary,
                    tokens,
                )),
        )
        .child(render_switch_row(
            "mod-files",
            "SFTP Files",
            "Dual-pane local and remote file browser with transfer queue.",
            m.files,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.files = !t.core.settings.modules.files;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .child(render_switch_row(
            "mod-tunnels",
            "SSH Tunnels",
            "Supervised local (-L), remote (-R), and SOCKS (-D) port forwards.",
            m.tunnels,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.tunnels = !t.core.settings.modules.tunnels;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .child(render_switch_row(
            "mod-snippets",
            "Command Snippets",
            "Reusable command palette with risk labels and quick insertion.",
            m.snippets,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.snippets = !t.core.settings.modules.snippets;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .child(render_switch_row(
            "mod-pair-ops",
            "Pair Ops",
            "E2E-encrypted collaborative sessions with revocable CoPilot input.",
            m.pair_ops,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.pair_ops = !t.core.settings.modules.pair_ops;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .child(render_switch_row(
            "mod-ai-jail",
            "AI Jail & Synthesis",
            "Sandboxed command approval queue, error diagnosis, and NL synthesis.",
            m.ai_jail,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.ai_jail = !t.core.settings.modules.ai_jail;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .child(render_switch_row(
            "mod-trust",
            "Trust & PQC Workbench",
            "Post-quantum readiness telemetry, host trust, and SSH key audit.",
            m.trust,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.trust = !t.core.settings.modules.trust;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .child(render_switch_row(
            "mod-teams",
            "Teams & RBAC",
            "Shared team inventory synchronization and role-based access policies.",
            m.teams,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.teams = !t.core.settings.modules.teams;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .child(render_switch_row(
            "mod-replay",
            "Session Replay",
            "Signed asciicast playback with timeline scrubbing and audit preview.",
            m.replay,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.replay = !t.core.settings.modules.replay;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .child(render_switch_row(
            "mod-vault",
            "Credentials Vault",
            "Encrypted passphrase-locked store for target and bastion passwords.",
            m.credentials_vault,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.credentials_vault =
                    !t.core.settings.modules.credentials_vault;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .child(render_switch_row(
            "mod-kerberos",
            "Kerberos Auth",
            "GSSAPI / Kerberos ticket forwarding and principal controls.",
            m.kerberos,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.kerberos = !t.core.settings.modules.kerberos;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .child(render_switch_row(
            "mod-cloud-sources",
            "Cloud & Inventory Sources",
            "Proxmox, vSphere, Kubernetes, Docker, and AWS SSM host sync.",
            m.cloud_sources,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.cloud_sources = !t.core.settings.modules.cloud_sources;
                t.ensure_active_mode_enabled();
                t.persist_settings();
            },
        ))
        .into_any_element()
}
