//! Tab 1 (`MCP Clients`): real client detection, policy profile switcher, and 1-click installer.

use bayesian_ssh::services::ai::types::Profile;
use bssh_gui_core::events::ToastLevel;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, sculpted_card, section_eyebrow, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_mcp_clients_tab(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let selected_policy = ws.core.ai_control.selected_policy.clone();
    let guard_enabled = ws.ai_install_guard;
    let hover_wash = tokens.hover_wash();

    let mut policy_pills = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));

    for (idx, pol) in ws.core.ai_control.policies.iter().enumerate() {
        let is_selected = pol.name == selected_policy;
        let pol_name = pol.name.clone();
        policy_pills = policy_pills.child(
            div()
                .id(("ai-mcp-policy-pill", idx))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(7.0))
                .bg(if is_selected {
                    tokens.tint(tokens.ai_amber, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.55)
                })
                .border_1()
                .border_color(if is_selected {
                    tokens.tint(tokens.ai_amber, 0.48)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.5))
                .text_color(if is_selected {
                    tokens.ai_amber
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(move |s| if is_selected { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.core.ai_control.selected_policy = pol_name.clone();
                    cx.notify();
                }))
                .child(format!(
                    "{} ({} · {}/m)",
                    pol.name, pol.profile, pol.calls_per_min
                )),
        );
    }

    let active_pol_summary = ws
        .core
        .ai_control
        .policies
        .iter()
        .find(|p| p.name == selected_policy)
        .cloned();
    let current_profile_str = active_pol_summary
        .as_ref()
        .map(|p| p.profile.as_str())
        .unwrap_or("observe");
    let current_tunnels = active_pol_summary.as_ref().is_some_and(|p| p.allow_tunnels);

    let mut profile_switcher = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.0));
    for (p_idx, (profile_enum, profile_id, label)) in [
        (Profile::Observe, "observe", "Observe (Read-only)"),
        (Profile::Operate, "operate", "Operate (Approve Writes)"),
        (Profile::Oncall, "oncall", "Oncall (Fast Triage)"),
    ]
    .into_iter()
    .enumerate()
    {
        let active = current_profile_str == profile_id;
        let target_pol = selected_policy.clone();
        profile_switcher = profile_switcher.child(
            div()
                .id(("ai-profile-switch", p_idx))
                .flex()
                .items_center()
                .h(px(24.0))
                .px(px(9.0))
                .rounded(px(6.0))
                .bg(if active {
                    tokens.tint(tokens.accent_sage, 0.16)
                } else {
                    tokens.tint(tokens.bg_base, 0.55)
                })
                .border_1()
                .border_color(if active {
                    tokens.tint(tokens.accent_sage, 0.44)
                } else {
                    tokens.border_subtle
                })
                .font_family(FONT_MONO)
                .text_size(px(10.0))
                .text_color(if active {
                    tokens.accent_sage
                } else {
                    tokens.text_secondary
                })
                .cursor_pointer()
                .hover(move |s| if active { s } else { s.bg(hover_wash) })
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    let ws_name = this.core.active_workspace.clone();
                    match this.core.ai_control.set_policy_profile(
                        &ws_name,
                        &target_pol,
                        profile_enum.clone(),
                        None,
                    ) {
                        Ok(()) => this.push_toast_with_level(
                            ToastLevel::Success,
                            format!("Saved policy '{target_pol}' profile → {profile_id}"),
                        ),
                        Err(err) => this.push_toast_with_level(
                            ToastLevel::Error,
                            format!("Failed to save policy: {err}"),
                        ),
                    }
                    cx.notify();
                }))
                .child(label),
        );
    }

    let tunnels_target_pol = selected_policy.clone();
    let tunnels_current_profile = match current_profile_str {
        "operate" => Profile::Operate,
        "oncall" => Profile::Oncall,
        "yolo" => Profile::Yolo,
        _ => Profile::Observe,
    };
    profile_switcher = profile_switcher.child(
        div()
            .id("ai-policy-tunnels-toggle")
            .flex()
            .items_center()
            .h(px(24.0))
            .px(px(9.0))
            .rounded(px(6.0))
            .bg(if current_tunnels {
                tokens.tint(tokens.ai_amber, 0.14)
            } else {
                tokens.tint(tokens.bg_base, 0.55)
            })
            .border_1()
            .border_color(if current_tunnels {
                tokens.tint(tokens.ai_amber, 0.42)
            } else {
                tokens.border_subtle
            })
            .font_family(FONT_MONO)
            .text_size(px(10.0))
            .text_color(if current_tunnels {
                tokens.ai_amber
            } else {
                tokens.text_muted
            })
            .cursor_pointer()
            .hover(move |s| s.bg(hover_wash))
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                let ws_name = this.core.active_workspace.clone();
                let next_tunnels = !current_tunnels;
                match this.core.ai_control.set_policy_profile(
                    &ws_name,
                    &tunnels_target_pol,
                    tunnels_current_profile.clone(),
                    Some(next_tunnels),
                ) {
                    Ok(()) => this.push_toast_with_level(
                        ToastLevel::Info,
                        format!(
                            "Policy '{tunnels_target_pol}' ephemeral tunnels: {}",
                            if next_tunnels { "ENABLED" } else { "DISABLED" }
                        ),
                    ),
                    Err(err) => this.push_toast_with_level(
                        ToastLevel::Error,
                        format!("Failed to update tunnel setting: {err}"),
                    ),
                }
                cx.notify();
            }))
            .child(if current_tunnels {
                "Tunnels: ON"
            } else {
                "Tunnels: OFF"
            }),
    );

    let config_bar = sculpted_card(tokens)
        .flex()
        .flex_col()
        .gap(px(10.0))
        .px(px(14.0))
        .py(px(10.0))
        .flex_shrink_0()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(section_eyebrow("INSTALL TARGET POLICY", tokens))
                        .child(policy_pills),
                )
                .child(
                    div()
                        .id("ai-guard-hook-toggle")
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .h(px(28.0))
                        .px(px(10.0))
                        .rounded(px(7.0))
                        .bg(if guard_enabled {
                            tokens.tint(tokens.status_ok, 0.12)
                        } else {
                            tokens.tint(tokens.bg_base, 0.55)
                        })
                        .border_1()
                        .border_color(if guard_enabled {
                            tokens.tint(tokens.status_ok, 0.36)
                        } else {
                            tokens.border_subtle
                        })
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if guard_enabled {
                            tokens.status_ok
                        } else {
                            tokens.text_secondary
                        })
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_wash))
                        .on_click(cx.listener(|this, _ev, _window, cx| {
                            this.ai_install_guard = !this.ai_install_guard;
                            cx.notify();
                        }))
                        .child(icon(
                            if guard_enabled { "shield" } else { "alert" },
                            12.5,
                            if guard_enabled {
                                tokens.status_ok
                            } else {
                                tokens.text_muted
                            },
                        ))
                        .child(if guard_enabled {
                            "Claude Guard Hook: ON"
                        } else {
                            "Claude Guard Hook: OFF"
                        }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(tokens.border_subtle)
                .child(section_eyebrow(
                    "PERSISTED PROFILE FOR SELECTED POLICY",
                    tokens,
                ))
                .child(profile_switcher),
        );

    let mut clients_list = div()
        .id("ai-mcp-clients-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(8.0))
        .overflow_y_scroll();

    for (idx, client) in ws.core.ai_control.mcp_clients.iter().enumerate() {
        let client_id = client.id;
        let client_label = client.label;
        let is_configured = client.configured;
        let status_label = if client.configured {
            "Configured"
        } else if client.present {
            "Detected"
        } else {
            "Not detected"
        };
        let status_color = if client.configured {
            tokens.status_ok
        } else if client.present {
            tokens.accent_steel
        } else {
            tokens.text_muted
        };

        let mut actions = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .flex_shrink_0();

        if is_configured {
            actions = actions.child(
                tinted_button(
                    ("ai-mcp-uninstall", idx),
                    "Uninstall",
                    tokens.status_err,
                    tokens,
                )
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    let ws_name = this.core.active_workspace.clone();
                    let pol = this.core.ai_control.selected_policy.clone();
                    let guard = this.ai_install_guard;
                    let known_hosts: Vec<String> =
                        this.core.fleet.iter().map(|h| h.name.clone()).collect();
                    match this.core.ai_control.install_mcp_client(
                        &ws_name,
                        client_id,
                        &pol,
                        guard,
                        true,
                        &known_hosts,
                    ) {
                        Ok(_) => this.push_toast_with_level(
                            ToastLevel::Info,
                            format!("Removed bssh MCP server from {client_label}"),
                        ),
                        Err(err) => this.push_toast_with_level(
                            ToastLevel::Error,
                            format!("Uninstall failed ({client_label}): {err}"),
                        ),
                    }
                    cx.notify();
                })),
            );
        }

        actions = actions.child(
            if is_configured {
                ghost_button(
                    ("ai-mcp-install", idx),
                    "Reinstall",
                    tokens.text_primary,
                    tokens,
                )
            } else {
                primary_cta_button(("ai-mcp-install", idx), "Install MCP", tokens)
            }
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                let ws_name = this.core.active_workspace.clone();
                let pol = this.core.ai_control.selected_policy.clone();
                let guard = this.ai_install_guard;
                let known_hosts: Vec<String> =
                    this.core.fleet.iter().map(|h| h.name.clone()).collect();
                match this.core.ai_control.install_mcp_client(
                    &ws_name,
                    client_id,
                    &pol,
                    guard,
                    false,
                    &known_hosts,
                ) {
                    Ok(_) => this.push_toast_with_level(
                        ToastLevel::Success,
                        format!(
                            "Installed bssh MCP server in {client_label} (env: {ws_name}, policy: {pol})"
                        ),
                    ),
                    Err(err) => this.push_toast_with_level(
                        ToastLevel::Error,
                        format!("Install failed ({client_label}): {err}"),
                    ),
                }
                cx.notify();
            })),
        );

        clients_list = clients_list.child(
            sculpted_card(tokens)
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .px(px(14.0))
                .py(px(11.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon("server", 14.0, status_color))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child(client.label),
                                )
                                .child(pill_chip(status_label, status_color, tokens)),
                        )
                        .child(
                            div()
                                .font_family(FONT_MONO)
                                .text_size(px(10.5))
                                .text_color(tokens.text_muted)
                                .truncate()
                                .child(client.config_path.clone()),
                        ),
                )
                .child(actions),
        );
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .gap(px(10.0))
        .child(config_bar)
        .child(clients_list)
        .into_any_element()
}

// =========================================================================
// TAB 2: Live AST + Policy + Redaction Sandbox Tester
// =========================================================================
