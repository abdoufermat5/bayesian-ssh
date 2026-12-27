//! Live Trust Workbench (`WorkspaceMode::Trust`).
//!
//! Modular panels backed by `ws.core.trust` (`TrustWorkbenchState`):
//! - `pqc_panel`: Live PQC Readiness KPI, fleet handshake scanner, and remediation queue.
//! - `auth_panel`: Local `~/.ssh/*.pub` keys, SSH Agent identities, Kerberos ticket, and OIDC SSH CA.
//! - `teams_panel`: Teams E2E Vault sync and Ed25519 + ML-DSA hash-chained audit verification.

mod auth_panel;
mod pqc_panel;
mod teams_panel;

use gpui::{AnyElement, Context, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::theme_bridge::PaletteTokens;

/// Renders the Trust Workbench with live PQC scanning, identity status, and Teams audit controls.
pub fn render_trust(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let snap = ws.core.trust.snapshot();

    div()
        .id("trust-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .w_full()
        .px(px(16.0))
        .py(px(8.0))
        .gap(px(12.0))
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_row()
                .w_full()
                .gap(px(12.0))
                .child(pqc_panel::render_pqc_readiness_card(
                    ws, &snap.scan, tokens, cx,
                ))
                .child(auth_panel::render_auth_panel(ws, &snap.auth, tokens, cx)),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .w_full()
                .gap(px(12.0))
                .child(pqc_panel::render_remediation_queue(
                    ws, &snap.scan, tokens, cx,
                ))
                .child(teams_panel::render_teams_panel(&snap.teams, tokens, cx)),
        )
        .into_any_element()
}
