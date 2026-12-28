//! Local SSH keys (detailed cards + inline keygen), SSH Agent identities,
//! Kerberos ticket management (module-gated), and OIDC Ephemeral SSH CA panel.

mod keys;
mod vault;

use bssh_gui_core::trust_live::AuthIdentitySnapshot;
use gpui::{AnyElement, Context, div, prelude::*, px};

use self::keys::render_ssh_keys_card;
use super::kerberos_oidc_panel::{render_kerberos_card, render_oidc_ca_card};
use crate::app::BsshWorkspace;
use crate::theme_bridge::PaletteTokens;

/// Renders the Auth & Identity tab (SSH keys + keygen + agent + optional Kerberos + OIDC CA).
pub(super) fn render_auth_panel(
    ws: &BsshWorkspace,
    auth: &AuthIdentitySnapshot,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let mut col = div()
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .gap(px(12.0))
        .child(render_ssh_keys_card(ws, auth, tokens, cx));
    if ws.core.settings.modules.kerberos {
        col = col.child(render_kerberos_card(ws, auth, tokens, cx));
    }
    col.child(render_oidc_ca_card(auth, tokens, cx))
        .into_any_element()
}
