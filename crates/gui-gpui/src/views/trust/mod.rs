//! Live Trust Workbench (`WorkspaceMode::Trust`).
//!
//! Modular tabbed workbench backed by `ws.core.trust` (`TrustWorkbenchState`):
//! - Tab 0 (`pqc_panel`): Live PQC Readiness KPI, fleet handshake scanner, and remediation queue.
//! - Tab 1 (`auth_panel`): Local SSH keys, inline keygen, SSH Agent, Kerberos, and OIDC SSH CA.
//! - Tab 2 (`audit_panel`): Security audit score/grade KPI, permission fixer, and findings list.
//! - Tab 3 (`teams_panel`): Teams E2E Vault unlock/sync, device approvals, and audit chain check.

mod audit_panel;
mod auth_panel;
mod kerberos_oidc_panel;
mod pqc_panel;
mod teams_panel;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::pill_chip;
use crate::components::text_input::{TextFieldState, render_text_field};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders a masked single-line text field displaying bullet characters while preserving cursor position.
pub(super) fn render_masked_field(
    id: impl Into<gpui::ElementId>,
    state: &TextFieldState,
    focused: bool,
    icon_name: Option<&'static str>,
    tokens: &PaletteTokens,
) -> gpui::Stateful<gpui::Div> {
    let char_count = state.value.chars().count();
    let masked = TextFieldState {
        value: "•".repeat(char_count),
        cursor: state.cursor.min(char_count),
        placeholder: state.placeholder.clone(),
    };
    render_text_field(id, &masked, focused, icon_name, tokens)
}

/// Renders the Trust Workbench with a segmented tab bar and active trust sub-panel.
pub fn render_trust(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let snap = ws.core.trust.snapshot();
    let teams_enabled = ws.core.settings.modules.teams;
    let active_tab = match ws.trust_tab {
        3 if !teams_enabled => 0,
        t if t <= 3 => t,
        _ => 0,
    };

    let tab_bar = render_trust_tab_bar(active_tab, teams_enabled, snap.audit.critical, tokens, cx);

    let body = match active_tab {
        0 => div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .gap(px(12.0))
            .child(pqc_panel::render_pqc_readiness_card(
                ws, &snap.scan, tokens, cx,
            ))
            .child(pqc_panel::render_remediation_queue(
                ws, &snap.scan, tokens, cx,
            ))
            .into_any_element(),
        1 => auth_panel::render_auth_panel(ws, &snap.auth, tokens, cx),
        2 => audit_panel::render_audit_panel(&snap.audit, tokens, cx),
        3 => teams_panel::render_teams_panel(ws, &snap.teams, tokens, cx),
        _ => pqc_panel::render_pqc_readiness_card(ws, &snap.scan, tokens, cx),
    };

    let content = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w_full()
        .px(px(16.0))
        .pt(px(8.0))
        .pb(px(56.0))
        .gap(px(12.0))
        .child(tab_bar)
        .child(body);

    div()
        .id("trust-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scroll()
        .child(content)
        .into_any_element()
}

fn render_trust_tab_bar(
    active_tab: usize,
    teams_enabled: bool,
    critical_findings: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let mut tabs: Vec<(usize, &'static str, &'static str)> = vec![
        (0, "shield", "PQC Readiness"),
        (1, "key", "Keys, Agent & Kerberos"),
        (2, "alert", "Security Audit"),
    ];
    if teams_enabled {
        tabs.push((3, "lock", "Teams Vault"));
    }

    let mut bar = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .p(px(4.0))
        .rounded(px(10.0))
        .bg(tokens.bg_surface)
        .border_1()
        .border_color(tokens.border_subtle)
        .flex_shrink_0();

    for (tab_idx, icon_name, label) in tabs {
        let is_active = active_tab == tab_idx;
        let fg = if is_active {
            tokens.text_primary
        } else {
            tokens.text_secondary
        };
        let ic_color = if is_active {
            tokens.accent_sage
        } else {
            tokens.text_muted
        };

        let mut tab_btn = div()
            .id(("trust-tab", tab_idx))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(30.0))
            .px(px(12.0))
            .rounded(px(7.0))
            .bg(if is_active {
                tokens.bg_elevated
            } else {
                tokens.tint(tokens.text_primary, 0.0)
            })
            .border_1()
            .border_color(if is_active {
                tokens.border_strong
            } else {
                tokens.tint(tokens.border_subtle, 0.0)
            })
            .text_size(px(12.0))
            .font_weight(if is_active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(fg)
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |s| s.bg(hover_wash))
            .on_click(cx.listener(move |this, _ev, _window, cx| {
                this.trust_tab = tab_idx;
                this.keygen_focused = false;
                this.krb_active_field = None;
                this.teams_passphrase_focused = false;
                cx.notify();
            }))
            .child(icon(icon_name, 13.0, ic_color))
            .child(label);

        if tab_idx == 2 && critical_findings > 0 {
            tab_btn = tab_btn.child(div().font_family(FONT_MONO).child(pill_chip(
                format!("{critical_findings}"),
                tokens.status_err,
                tokens,
            )));
        }

        bar = bar.child(tab_btn);
    }

    bar.into_any_element()
}
