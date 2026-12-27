//! About & Updates settings tab: identity, maintainer links, live updater, and preferences.

#[path = "updates_panels.rs"]
mod panels;

use bayesian_ssh::services::update::{NO_UPDATE_CHECK_ENV, update_check_disabled_by_env};
use bssh_gui_core::events::ToastLevel;
use bssh_gui_core::{APP_INFO, UpdateChannelSetting, open_external_url};
use gpui::{AnyElement, ClipboardItem, Context, Div, FontWeight, Rgba, div, img, prelude::*, px};

use super::render_switch_row;
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, sculpted_card, section_eyebrow, status_dot, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

/// Renders the About & Updates settings pane (about card, updater card, preferences card).
pub(super) fn render_updates_tab(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    col(14.0)
        .w_full()
        .child(render_about_card(ws, tokens, cx))
        .child(render_updates_card(ws, tokens, cx))
        .child(render_preferences_card(ws, tokens, cx))
        .into_any_element()
}

fn render_about_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let diag = ws
        .core
        .update_state
        .diagnostics_text(ws.core.settings.update_channel);
    let platform = format!("{}/{}", APP_INFO.os, APP_INFO.arch);

    let title = row(8.0)
        .flex_wrap()
        .child(t(APP_INFO.name, 16.0, tokens.text_primary).font_weight(FontWeight::SEMIBOLD))
        .child(pill_chip(
            format!("v{}", APP_INFO.version),
            tokens.accent_sage,
            tokens,
        ))
        .child(pill_chip(APP_INFO.license, tokens.text_secondary, tokens))
        .child(pill_chip(platform, tokens.text_muted, tokens).font_family(FONT_MONO));

    let header = row(12.0)
        .child(img("brand/logo.svg").size(px(36.0)).flex_shrink_0())
        .child(col(5.0).min_w_0().flex_1().child(title).child(t(
            APP_INFO.tagline,
            12.0,
            tokens.text_secondary,
        )));

    let maintainer_links = [
        (
            "about-link-website",
            "abdoufermat.dev",
            "globe",
            APP_INFO.website_url,
        ),
        (
            "about-link-github-profile",
            "GitHub Profile",
            "external-link",
            APP_INFO.maintainer_url,
        ),
    ];
    let maintainer = sub_row(tokens)
        .flex_wrap()
        .justify_between()
        .gap(px(10.0))
        .child(
            row(8.0)
                .child(icon("shield", 14.0, tokens.accent_sage))
                .child(t("Maintained by", 12.0, tokens.text_muted))
                .child(
                    t(APP_INFO.maintainer, 12.5, tokens.text_primary)
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .child(links(maintainer_links, tokens, cx));

    let action_links = [
        (
            "about-link-docs",
            "Documentation",
            "external-link",
            APP_INFO.docs_url,
        ),
        (
            "about-link-repo",
            "Repository",
            "external-link",
            APP_INFO.repository_url,
        ),
        (
            "about-link-issues",
            "Report Issue",
            "external-link",
            APP_INFO.issues_url,
        ),
    ];
    let actions = links(action_links, tokens, cx).child(
        ghost_button(
            "about-copy-diagnostics",
            "Copy Diagnostics",
            tokens.text_primary,
            tokens,
        )
        .child(icon("copy", 12.5, tokens.text_secondary))
        .on_click(cx.listener(move |this, _ev, _w, cx| {
            copy_toast(this, diag.clone(), "Copied diagnostics to clipboard", cx);
        })),
    );

    card(tokens)
        .child(header)
        .child(maintainer)
        .child(actions)
        .into_any_element()
}

fn render_updates_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let state = &ws.core.update_state;
    let (badge_label, badge_color) = panels::status_badge(&state.status, tokens);
    let last = state
        .last_checked_at
        .map(|dt| dt.format("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_else(|| "Never".into());

    let btn = if state.is_busy() {
        ghost_button("updates-check-btn", "Checking…", tokens.text_muted, tokens)
            .cursor_default()
            .child(icon("refresh", 12.5, tokens.text_muted))
            .into_any_element()
    } else {
        tinted_button(
            "updates-check-btn",
            "Check for Updates",
            tokens.accent_sage,
            tokens,
        )
        .child(icon("refresh", 12.5, tokens.accent_sage))
        .on_click(cx.listener(|this, _ev, _w, cx| {
            this.core.check_for_updates_async();
            cx.notify();
        }))
        .into_any_element()
    };

    let header = row(10.0)
        .flex_wrap()
        .justify_between()
        .child(
            row(8.0)
                .child(icon("download", 14.0, tokens.accent_sage))
                .child(section_eyebrow("SOFTWARE UPDATES", tokens))
                .child(
                    pill_chip(badge_label, badge_color, tokens).child(status_dot(badge_color, 5.0)),
                ),
        )
        .child(btn);

    let meta = row(10.0)
        .flex_wrap()
        .w_full()
        .child(meta_tile(
            "Install Method",
            state.install_method.display_label(),
            tokens,
        ))
        .child(meta_tile("Last Checked", last, tokens));

    card(tokens)
        .child(header)
        .child(meta)
        .child(panels::render_status_body(ws, tokens, cx))
        .into_any_element()
}

fn render_preferences_card(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let active = ws.core.settings.update_channel;
    let pills = UpdateChannelSetting::ALL
        .into_iter()
        .enumerate()
        .fold(row(6.0), |el, (i, ch)| {
            let on = ch == active;
            let accent = if on {
                tokens.accent_sage
            } else {
                tokens.text_secondary
            };
            let bg = tokens.tint(
                if on {
                    tokens.accent_sage
                } else {
                    tokens.text_primary
                },
                if on { 0.16 } else { 0.04 },
            );
            let border = if on {
                tokens.tint(tokens.accent_sage, 0.44)
            } else {
                tokens.border_subtle
            };
            let hover = tokens.hover_wash();
            el.child(
                div()
                    .id(("updates-channel", i))
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(28.0))
                    .px(px(11.0))
                    .rounded(px(6.0))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .text_size(px(11.5))
                    .text_color(accent)
                    .cursor_pointer()
                    .font_weight(if on {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .hover(move |s| if on { s } else { s.bg(hover) })
                    .on_click(cx.listener(move |this, _ev, _w, cx| {
                        this.core.set_update_channel(ch);
                        this.push_toast(format!("Switched update channel to {}", ch.label()));
                        cx.notify();
                    }))
                    .child(ch.label()),
            )
        });

    let ch_row = sub_row(tokens)
        .flex_wrap()
        .justify_between()
        .gap(px(12.0))
        .child(
            col(2.0)
                .min_w_0()
                .child(
                    t("Release Channel", 12.5, tokens.text_primary)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(t(
                    "Choose between stable releases or early pre-release builds.",
                    10.5,
                    tokens.text_muted,
                )),
        )
        .child(pills);

    card(tokens)
        .child(
            row(8.0)
                .child(icon("shield", 14.0, tokens.accent_sage))
                .child(section_eyebrow("UPDATE PREFERENCES", tokens)),
        )
        .child(render_switch_row(
            "updates-auto-check-toggle",
            "Automatic background checks (every 24h)",
            "Check GitHub Releases quietly on launch when the 24h cache expires.",
            ws.core.settings.auto_check_updates,
            tokens,
            cx,
            |this| this.core.set_auto_check_updates(!this.core.settings.auto_check_updates),
        ))
        .when(update_check_disabled_by_env(), |el| {
            let note = format!(
                "{NO_UPDATE_CHECK_ENV} is set — automatic background checks are paused for this session."
            );
            el.child(
                sub_row(tokens)
                    .bg(tokens.tint(tokens.ai_amber, 0.08))
                    .border_color(tokens.tint(tokens.ai_amber, 0.28))
                    .child(icon("terminal", 13.0, tokens.ai_amber))
                    .child(t(note, 11.0, tokens.text_secondary)),
            )
        })
        .child(ch_row)
        .into_any_element()
}

pub(super) fn copy_toast(
    this: &mut BsshWorkspace,
    text: String,
    msg: &'static str,
    cx: &mut Context<BsshWorkspace>,
) {
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    this.push_toast_with_level(ToastLevel::Success, msg);
    cx.notify();
}

fn links<const N: usize>(
    items: [(&'static str, &'static str, &'static str, &'static str); N],
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> Div {
    items
        .into_iter()
        .fold(row(8.0).flex_wrap(), |r, (id, lbl, ic, url)| {
            r.child(link_btn(id, lbl, ic, url.into(), tokens, cx))
        })
}

pub(super) fn link_btn(
    id: &'static str,
    label: &'static str,
    ic: &'static str,
    url: String,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    ghost_button(id, label, tokens.text_secondary, tokens)
        .child(icon(ic, 12.0, tokens.accent_sage))
        .on_click(cx.listener(move |this, _ev, _w, cx| {
            if let Err(err) = open_external_url(&url) {
                this.push_toast_with_level(
                    ToastLevel::Error,
                    format!("Could not open link: {err}"),
                );
                cx.notify();
            }
        }))
        .into_any_element()
}

fn card(tokens: &PaletteTokens) -> Div {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .p(px(18.0))
        .gap(px(12.0))
}

fn meta_tile(label: &'static str, value: String, tokens: &PaletteTokens) -> Div {
    col(2.0)
        .flex_1()
        .min_w(px(180.0))
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(8.0))
        .bg(tokens.tint(tokens.bg_base, 0.50))
        .border_1()
        .border_color(tokens.border_subtle)
        .child(t(label, 10.5, tokens.text_muted))
        .child(
            t(value, 11.5, tokens.text_primary)
                .font_family(FONT_MONO)
                .font_weight(FontWeight::MEDIUM)
                .truncate(),
        )
}

pub(super) fn sub_row(tokens: &PaletteTokens) -> Div {
    row(8.0)
        .w_full()
        .px(px(13.0))
        .py(px(10.0))
        .rounded(px(10.0))
        .bg(tokens.tint(tokens.bg_base, 0.50))
        .border_1()
        .border_color(tokens.border_subtle)
}

pub(super) fn row(gap: f32) -> Div {
    div().flex().items_center().gap(px(gap))
}

pub(super) fn col(gap: f32) -> Div {
    div().flex().flex_col().gap(px(gap))
}

pub(super) fn t(text: impl Into<String>, size: f32, color: Rgba) -> Div {
    div()
        .text_size(px(size))
        .text_color(color)
        .child(text.into())
}
