//! Right-column `Card-LivingTerminal` housing the header, GPU terminal, banners, and SFTP strip.

mod body;
mod header;

use bssh_gui_core::osc::ProgressState;
use gpui::{AnyElement, Context, div, prelude::*, px, relative};

use self::body::{render_sftp_strip, render_terminal_body};
use self::header::render_terminal_header;
use super::terminal_banners::{
    render_ai_handoff_banner, render_live_approval_banner, render_local_proposal_banner,
};
use crate::app::BsshWorkspace;
use crate::theme_bridge::{PaletteTokens, shadow_island};

pub(super) fn render_living_terminal_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active_session = ws.active_session();
    let selection = active_session.as_ref().and_then(|session| {
        ws.term_selection
            .and_then(|(sid, start, end)| (sid == session.id).then_some((start, end)))
    });
    let active_detached = active_session
        .as_ref()
        .is_some_and(|s| ws.is_session_detached(s.id));

    let header = render_terminal_header(
        ws,
        active_session.as_ref(),
        selection,
        active_detached,
        tokens,
        cx,
    );

    let mut card = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .rounded(px(22.0))
        .bg(tokens.terminal_card_bg())
        .border_1()
        .border_color(tokens.card_border())
        .shadow(shadow_island())
        .overflow_hidden()
        .child(header);

    // Optional 2px OSC 9;4 progress bar immediately under Living Terminal header
    if let Some(ref session) = active_session
        && !matches!(session.progress.state, ProgressState::Hidden)
    {
        let prog_color = match session.progress.state {
            ProgressState::Error => tokens.status_err,
            ProgressState::Paused => tokens.ai_amber,
            ProgressState::Indeterminate => tokens.accent_steel,
            _ => tokens.accent_sage,
        };
        let frac = (session.progress.percent.unwrap_or(50).clamp(0, 100) as f32 / 100.0).max(0.06);
        card = card.child(
            div()
                .w_full()
                .h(px(2.0))
                .bg(tokens.tint(tokens.text_primary, 0.06))
                .flex_shrink_0()
                .child(div().h_full().w(relative(frac)).bg(prog_color)),
        );
    }

    let body = render_terminal_body(ws, active_session, selection, active_detached, tokens, cx);
    card = card.child(body);

    // Optional inline Cockpit-Amber AI Jail proposal gate (real MCP control-socket approvals first,
    // with fallback to any local queued proposal).
    let live_snapshot = ws.core.ai_control.snapshot();
    if let Some(approval) = live_snapshot.approvals.first().cloned() {
        card = card.child(render_live_approval_banner(approval, tokens, cx));
    } else if let Some((proposal_idx, proposal)) = ws
        .core
        .ai_proposals
        .iter()
        .enumerate()
        .find(|(_, p)| p.approved.is_none())
    {
        card = card.child(render_local_proposal_banner(
            proposal_idx,
            proposal,
            tokens,
            cx,
        ));
    }

    if let Some(handoff) = live_snapshot.handoffs.first().cloned() {
        card = card.child(render_ai_handoff_banner(handoff, tokens, cx));
    }

    card.child(render_sftp_strip(tokens, cx)).into_any_element()
}
