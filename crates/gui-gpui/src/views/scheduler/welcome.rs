//! Welcome Studio with one-click starter automation templates when no job is selected.

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::builder::helpers::ghost_icon_button;
use super::state::StarterTemplate;
use crate::app::BsshWorkspace;
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

pub(super) fn render_welcome_studio(
    existing_jobs: usize,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let hover_wash = tokens.hover_wash();
    let templates = [
        (
            StarterTemplate::NightlyPqcAudit,
            "shield",
            "Nightly PQC Audit",
            "Daily at 02:00 · All Hosts",
            "Scan fleet handshakes for classical fallback and flag weak key exchange.",
        ),
        (
            StarterTemplate::DailyVaultBackup,
            "lock",
            "Daily Vault Backup",
            "Daily at 02:00 · Workspace Local",
            "Export an encrypted snapshot of local workspace credentials and keys.",
        ),
        (
            StarterTemplate::FleetDiskHealth,
            "terminal",
            "Hourly Disk & Uptime",
            "Hourly · All Hosts",
            "Run df -hT && uptime across SSH hosts with AI failure diagnosis.",
        ),
        (
            StarterTemplate::TunnelWatchdog,
            "network",
            "Tunnel Watchdog",
            "Every 15 min · Workspace Local",
            "Monitor active SSH port forwards and auto-restart degraded tunnels.",
        ),
    ];

    let mut grid = div().flex().flex_row().flex_wrap().gap(px(10.0)).w_full();

    for (idx, (tpl, icon_name, title, cadence, desc)) in templates.into_iter().enumerate() {
        grid = grid.child(
            div()
                .id(("sched-starter-tpl", idx))
                .flex()
                .flex_col()
                .flex_1()
                .min_w(px(230.0))
                .p(px(13.0))
                .gap(px(6.0))
                .rounded(px(9.0))
                .bg(tokens.tint(tokens.bg_base, 0.55))
                .border_1()
                .border_color(tokens.border_subtle)
                .cursor_pointer()
                .hover(move |s| s.bg(hover_wash).border_color(tokens.border_strong))
                .on_click(cx.listener(move |this, _ev, _window, cx| {
                    this.scheduler.apply_template(tpl);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(7.0))
                                .child(icon(icon_name, 14.0, tokens.accent_sage))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tokens.text_primary)
                                        .child(title),
                                ),
                        )
                        .child(icon("chevron-right", 13.0, tokens.text_muted)),
                )
                .child(
                    div()
                        .font_family(FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(tokens.accent_sage)
                        .child(cadence),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(tokens.text_secondary)
                        .child(desc),
                ),
        );
    }

    div()
        .id("sched-welcome-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .p(px(24.0))
        .gap(px(18.0))
        .overflow_y_scroll()
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("Automate fleet maintenance & security checks"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(tokens.text_secondary)
                        .child(if existing_jobs > 0 {
                            "Select a job on the left to edit or inspect logs, or start from a template below."
                        } else {
                            "Start with a one-click template below or build a custom scheduled job."
                        }),
                ),
        )
        .child(grid)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(
                    ghost_icon_button(
                        "sched-welcome-custom",
                        "plus",
                        "Create Blank Custom Job",
                        tokens.text_primary,
                        tokens,
                    )
                    .on_click(cx.listener(|this, _ev, _window, cx| {
                        this.scheduler.reset_builder_for_new();
                        cx.notify();
                    })),
                ),
        )
        .into_any_element()
}
