//! Pair Ops Zero-Knowledge E2E room modal wired to `pair_client` and `pair_ops`.

use bssh_gui_core::events::{OverlayKind, PqcBadge};
use bssh_gui_core::pair_client::PairConnectionStatus;
use bssh_gui_core::pair_ops::PeerRole;
use gpui::{AnyElement, ClipboardItem, Context, FontWeight, div, prelude::*, px};

use super::overlay_card;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, icon_button, pill_chip, pqc_badge, primary_cta_button, section_eyebrow,
    status_dot, tinted_button,
};
use crate::components::text_input::{TextFieldState, render_text_field};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_pair_ops_modal(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let conn_status = ws.core.pair_client.status();
    let pair = ws.core.pair_ops.state();
    let (status_label, status_color, is_connected, connected_room) = match &conn_status {
        PairConnectionStatus::Disconnected => {
            ("DISCONNECTED".to_string(), tokens.text_muted, false, None)
        }
        PairConnectionStatus::Connecting => {
            ("CONNECTING…".to_string(), tokens.ai_amber, false, None)
        }
        PairConnectionStatus::Connected { room_id, is_host } => {
            let role = if *is_host { "HOST" } else { "PEER" };
            (
                format!("CONNECTED · {role}"),
                tokens.status_ok,
                true,
                Some(room_id.clone()),
            )
        }
        PairConnectionStatus::Error(msg) => {
            (format!("ERROR: {msg}"), tokens.status_err, false, None)
        }
    };

    let room_id = connected_room
        .or_else(|| pair.room_id.clone())
        .unwrap_or_else(|| "Not started".to_string());
    let copy_room = room_id.clone();
    let can_copy = room_id != "Not started";
    let team_for_invite = ws.pair_fields[1].value.trim().to_string();
    let room_for_invite = if can_copy {
        room_id.clone()
    } else {
        ws.pair_fields[2].value.trim().to_string()
    };
    let can_copy_invite = !team_for_invite.is_empty() && !room_for_invite.is_empty();
    let invite_code = format!("bssh-pair://{team_for_invite}/{room_for_invite}");

    let input_granted = pair
        .peers
        .iter()
        .any(|p| matches!(p.role, PeerRole::CoPilot { .. }));
    let pq_badge = PqcBadge::PostQuantum {
        algorithm: "mlkem768x25519-sha256".to_string(),
    };

    let mut peers_col = div()
        .id("pair-peers-scroll")
        .flex()
        .flex_col()
        .max_h(px(140.0))
        .gap(px(6.0))
        .overflow_y_scroll();

    if pair.peers.is_empty() {
        peers_col = peers_col.child(
            div()
                .px(px(12.0))
                .py(px(10.0))
                .rounded(px(8.0))
                .bg(tokens.bg_surface)
                .border_1()
                .border_color(tokens.border_subtle)
                .text_size(px(11.5))
                .text_color(tokens.text_muted)
                .child("No peers connected yet. Host a room and share the invite link."),
        );
    } else {
        for (idx, peer) in pair.peers.iter().enumerate() {
            let peer_id = peer.device_id;
            let peer_name = peer.display_name.clone();
            let (role_label, role_color) = match peer.role {
                PeerRole::ReadOnly => ("READ-ONLY", tokens.accent_steel),
                PeerRole::CoPilot { .. } => ("WRITE (TIMED)", tokens.ai_amber),
            };
            peers_col = peers_col.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .px(px(10.0))
                    .py(px(8.0))
                    .gap(px(8.0))
                    .rounded(px(8.0))
                    .bg(tokens.bg_surface)
                    .border_1()
                    .border_color(tokens.border_subtle)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(status_dot(role_color, 6.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(tokens.text_primary)
                                    .truncate()
                                    .child(peer.display_name.clone()),
                            )
                            .child(pill_chip(role_label, role_color, tokens)),
                    )
                    .child(
                        tinted_button(
                            ("pair-peer-grant", idx),
                            "Grant 5m Input",
                            tokens.ai_amber,
                            tokens,
                        )
                        .on_click(cx.listener(
                            move |this, _ev, _window, cx| {
                                let dur = chrono::Duration::minutes(5);
                                this.core.pair_client.grant_input(peer_id, dur);
                                this.core.pair_ops.grant_input(peer_id, dur);
                                this.push_toast(format!(
                                    "Granted 5m timed input lease to {peer_name}"
                                ));
                                cx.notify();
                            },
                        )),
                    ),
            );
        }
    }

    let form_fields = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(section_eyebrow("RELAY & ROOM CREDENTIALS", tokens))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            ghost_button(
                                "pair-autofill-teams",
                                "Auto-fill from Teams",
                                tokens.accent_sage,
                                tokens,
                            )
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                this.pair_autofill_from_teams();
                                cx.notify();
                            })),
                        )
                        .child(
                            ghost_button(
                                "pair-paste-invite",
                                "Paste Invite",
                                tokens.text_secondary,
                                tokens,
                            )
                            .on_click(cx.listener(|this, _ev, _window, cx| {
                                let Some(raw) = cx.read_from_clipboard().and_then(|c| c.text()) else {
                                    this.push_toast("Clipboard is empty");
                                    cx.notify();
                                    return;
                                };
                                match parse_pair_invite(&raw) {
                                    Some((team_id, room_id)) => {
                                        this.pair_fields[1].set_value(team_id);
                                        this.pair_fields[2].set_value(room_id);
                                        this.push_toast("Filled Team ID & Room ID from invite");
                                    }
                                    None => {
                                        this.push_toast(
                                            "Expected invite format: bssh-pair://<team_id>/<room_id>",
                                        );
                                    }
                                }
                                cx.notify();
                            })),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(pair_field(0, "RELAY URL", Some("globe"), false, ws, tokens, cx)))
                .child(div().w(px(170.0)).flex_shrink_0().child(pair_field(1, "TEAM ID", Some("users"), false, ws, tokens, cx))),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(div().flex_1().min_w_0().child(pair_field(2, "ROOM ID", Some("radio"), false, ws, tokens, cx)))
                .child(div().flex_1().min_w_0().child(pair_field(3, "BEARER TOKEN", Some("key"), true, ws, tokens, cx))),
        );

    overlay_card(tokens, 580.0)
        .id("pair-ops-modal-card")
        .on_click(|_ev, _window, cx| {
            cx.stop_propagation();
        })
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .px(px(16.0))
                .py(px(12.0))
                .border_b_1()
                .border_color(tokens.border_subtle)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(icon("users", 14.0, tokens.accent_sage))
                        .child(section_eyebrow("PAIR OPS · ZERO-KNOWLEDGE E2E", tokens))
                        .child(pqc_badge(&pq_badge, tokens)),
                )
                .child(
                    icon_button("pair-close", "x", tokens.text_secondary, tokens).on_click(
                        cx.listener(|this, _ev, _window, cx| {
                            this.core.set_overlay(OverlayKind::None);
                            cx.notify();
                        }),
                    ),
                ),
        )
        .child(
            div()
                .id("pair-modal-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .p(px(16.0))
                .gap(px(12.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .p(px(12.0))
                        .gap(px(10.0))
                        .rounded(px(10.0))
                        .bg(tokens.bg_surface)
                        .border_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(3.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(status_dot(status_color, 6.0))
                                        .child(section_eyebrow("LIVE ROOM STATUS", tokens)),
                                )
                                .child(
                                    div()
                                        .font_family(FONT_MONO)
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .truncate()
                                        .child(room_id),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .flex_shrink_0()
                                .child(pill_chip(status_label, status_color, tokens))
                                .when(can_copy, |el| {
                                    el.child(
                                        ghost_button(
                                            "pair-copy-code",
                                            "Copy Room",
                                            tokens.text_primary,
                                            tokens,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _ev, _window, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    copy_room.clone(),
                                                ));
                                                this.push_toast(format!(
                                                    "Copied room code: {copy_room}"
                                                ));
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                })
                                .when(can_copy_invite, |el| {
                                    el.child(
                                        tinted_button(
                                            "pair-copy-invite",
                                            "Copy Invite",
                                            tokens.accent_sage,
                                            tokens,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _ev, _window, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    invite_code.clone(),
                                                ));
                                                this.push_toast(format!(
                                                    "Copied invite: {invite_code}"
                                                ));
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                }),
                        ),
                )
                .child(form_fields)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            primary_cta_button("pair-host-room", "Host Room", tokens).on_click(
                                cx.listener(|this, _ev, _window, cx| {
                                    this.pair_host_room();
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(
                            tinted_button(
                                "pair-join-room",
                                "Join Room",
                                tokens.accent_steel,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.pair_join_room();
                                    cx.notify();
                                },
                            )),
                        )
                        .when(is_connected || pair.active, |el| {
                            el.child(
                                ghost_button(
                                    "pair-disconnect",
                                    "Disconnect",
                                    tokens.text_secondary,
                                    tokens,
                                )
                                .on_click(cx.listener(
                                    |this, _ev, _window, cx| {
                                        this.core.pair_client.disconnect();
                                        this.push_toast("Pair Ops: disconnected from relay room");
                                        cx.notify();
                                    },
                                )),
                            )
                        }),
                )
                .child(section_eyebrow("CONNECTED PEERS", tokens))
                .child(peers_col)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .pt(px(8.0))
                        .border_t_1()
                        .border_color(tokens.border_subtle)
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(tokens.text_muted)
                                .child(if input_granted {
                                    "Timed write lease active · revoke anytime"
                                } else {
                                    "Default Read-Only safety lock enabled"
                                }),
                        )
                        .child(
                            tinted_button(
                                "pair-revoke-all",
                                "Revoke All Input",
                                tokens.status_err,
                                tokens,
                            )
                            .on_click(cx.listener(
                                |this, _ev, _window, cx| {
                                    this.core.pair_client.revoke_all_input();
                                    this.core.pair_ops.revoke_all_input();
                                    this.push_toast(
                                        "Pair Ops: revoked all remote input immediately",
                                    );
                                    cx.notify();
                                },
                            )),
                        ),
                ),
        )
        .into_any_element()
}

fn pair_field(
    idx: usize,
    label: &'static str,
    icon_name: Option<&'static str>,
    masked: bool,
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let field = &ws.pair_fields[idx];
    let display_state = if masked && !field.value.is_empty() {
        let masked_val: String = std::iter::repeat_n('•', field.value.chars().count()).collect();
        let mut s = TextFieldState::with_value(field.placeholder.clone(), masked_val);
        s.cursor = field.cursor.min(s.value.chars().count());
        Some(s)
    } else {
        None
    };
    let state_ref = display_state.as_ref().unwrap_or(field);

    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(section_eyebrow(label, tokens))
        .child(
            render_text_field(
                ("pair-field", idx),
                state_ref,
                ws.pair_active_field == Some(idx),
                icon_name,
                tokens,
            )
            .on_click(cx.listener(move |this, _ev, window, cx| {
                this.pair_active_field = Some(idx);
                window.focus(&this.focus_handle, cx);
                cx.notify();
            })),
        )
        .into_any_element()
}

fn parse_pair_invite(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("bssh-pair://")?;
    let (team, room) = rest.split_once('/')?;
    let team = team.trim();
    let room = room.trim_end_matches('/').trim();
    if team.is_empty() || room.is_empty() {
        return None;
    }
    Some((team.to_string(), room.to_string()))
}
