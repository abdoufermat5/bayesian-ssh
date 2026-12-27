//! Status body panels and formatting helpers for the About & Updates settings tab.

use bayesian_ssh::services::update::{CosignStatus, VerificationReport};
use bssh_gui_core::events::ToastLevel;
use bssh_gui_core::{ReleaseInfo, UpdateUiStatus, spawn_restarted_app};
use gpui::{AnyElement, Context, Div, FontWeight, Rgba, div, prelude::*, px, relative};

use super::{col, copy_toast, link_btn, row, sub_row, t};
use crate::app::BsshWorkspace;
use crate::components::badges::{
    ghost_button, pill_chip, primary_cta_button, status_dot, tinted_button,
};
use crate::theme_bridge::{FONT_MONO, PaletteTokens, icon};

const MAX_NOTE_LINES: usize = 6;
const MAX_NOTE_CHARS: usize = 420;
const MAX_ERROR_CHARS: usize = 360;

/// Renders the update status body adapting to every [`UpdateUiStatus`] variant.
pub(super) fn render_status_body(
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let state = &ws.core.update_state;
    let sage = tokens.accent_sage;
    let sage_b = tokens.tint(sage, 0.30);
    match &state.status {
        UpdateUiStatus::Idle => status_line(
            None,
            "Click Check for Updates to query GitHub Releases.",
            tokens.text_muted,
            tokens.border_subtle,
            tokens,
        ),
        UpdateUiStatus::Checking => status_line(
            Some(sage),
            "Checking GitHub Releases for updates…",
            tokens.text_secondary,
            tokens.border_subtle,
            tokens,
        ),
        UpdateUiStatus::UpToDate => sub_row(tokens)
            .border_color(tokens.tint(tokens.status_ok, 0.30))
            .child(icon("check", 14.0, tokens.status_ok))
            .child(
                t(
                    format!("Bayesian SSH v{} is up to date.", state.current_version),
                    12.0,
                    tokens.text_primary,
                )
                .font_weight(FontWeight::MEDIUM),
            )
            .into_any_element(),
        UpdateUiStatus::Available(r) => render_available_panel(r, ws, tokens, cx),
        UpdateUiStatus::Downloading {
            asset,
            bytes_done,
            bytes_total,
        } => render_downloading(asset, *bytes_done, *bytes_total, tokens),
        UpdateUiStatus::Verifying => status_line(
            Some(sage),
            "Verifying SHA-256 checksum & Sigstore signature…",
            tokens.text_secondary,
            sage_b,
            tokens,
        ),
        UpdateUiStatus::Installing => status_line(
            Some(sage),
            "Installing update (follow system authentication prompt if requested)…",
            tokens.text_secondary,
            sage_b,
            tokens,
        ),
        UpdateUiStatus::ReadyToRestart {
            version,
            verification,
        } => {
            let restart = primary_cta_button("updates-restart-btn", "Restart Bayesian SSH", tokens)
                .child(icon("refresh", 12.5, tokens.cta_fg))
                .on_click(
                    cx.listener(|this, _ev, _w, cx| match spawn_restarted_app() {
                        Ok(()) => cx.quit(),
                        Err(err) => {
                            this.push_toast_with_level(
                                ToastLevel::Error,
                                format!("Failed to restart: {err}"),
                            );
                            cx.notify();
                        }
                    }),
                );
            banner(
                tokens.status_ok,
                "check",
                format!("Updated to v{version}"),
                format_verification(verification),
                None,
                restart.into_any_element(),
                tokens,
            )
        }
        UpdateUiStatus::ManualRequired {
            version,
            command,
            downloaded_path,
            reason,
        } => {
            let cmd = command.clone();
            let extra = div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .w_full()
                .when_some(downloaded_path.as_deref(), |el, p| {
                    el.child(
                        t(
                            format!("Verified file: {}", p.display()),
                            10.5,
                            tokens.text_muted,
                        )
                        .font_family(FONT_MONO),
                    )
                })
                .child(cmd_box(command.clone(), tokens));
            let copy = tinted_button(
                "updates-copy-manual-cmd",
                "Copy Command",
                tokens.ai_amber,
                tokens,
            )
            .child(icon("copy", 12.5, tokens.ai_amber))
            .on_click(cx.listener(move |this, _ev, _w, cx| {
                copy_toast(this, cmd.clone(), "Copied command to clipboard", cx);
            }));
            banner(
                tokens.ai_amber,
                "alert",
                format!("Manual step required for v{version}"),
                reason.to_string(),
                Some(extra.into_any_element()),
                copy.into_any_element(),
                tokens,
            )
        }
        UpdateUiStatus::Error(msg) => {
            let retry = tinted_button(
                "updates-retry-btn",
                "Retry Check",
                tokens.status_err,
                tokens,
            )
            .child(icon("refresh", 12.5, tokens.status_err))
            .on_click(cx.listener(|this, _ev, _w, cx| {
                this.core.check_for_updates_async();
                cx.notify();
            }));
            banner(
                tokens.status_err,
                "alert",
                "Update check failed".into(),
                truncate_chars(msg, MAX_ERROR_CHARS),
                None,
                retry.into_any_element(),
                tokens,
            )
        }
    }
}

fn render_available_panel(
    rel: &ReleaseInfo,
    ws: &BsshWorkspace,
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    let method = &ws.core.update_state.install_method;
    let cmd = method
        .native_upgrade_command(&rel.tag_name)
        .unwrap_or_else(|| format!("bssh update --version {}", rel.tag_name));
    let notes = preview_notes(&rel.body);
    let date = rel
        .published_at
        .as_deref()
        .map(|s| s.split('T').next().unwrap_or(s).to_string());
    let dismiss_ver = rel.version.clone();

    let head = row(8.0)
        .flex_wrap()
        .child(
            t(
                format!(
                    "v{} → v{}",
                    ws.core.update_state.current_version, rel.version
                ),
                13.0,
                tokens.text_primary,
            )
            .font_family(FONT_MONO)
            .font_weight(FontWeight::SEMIBOLD),
        )
        .when(rel.prerelease, |el| {
            el.child(pill_chip("Pre-release", tokens.ai_amber, tokens))
        })
        .when_some(date, |el, d| {
            el.child(t(d, 10.5, tokens.text_muted).font_family(FONT_MONO))
        });

    let mut panel = col(10.0)
        .w_full()
        .p(px(14.0))
        .rounded(px(10.0))
        .bg(tokens.tint(tokens.accent_sage, 0.08))
        .border_1()
        .border_color(tokens.tint(tokens.accent_sage, 0.34))
        .child(head)
        .when(!notes.is_empty(), |el| {
            el.child(t(notes, 11.5, tokens.text_secondary))
        })
        .child(div().flex().child(link_btn(
            "updates-release-notes",
            "View Release Notes",
            "external-link",
            rel.html_url.clone(),
            tokens,
            cx,
        )));

    let primary: AnyElement = if method.supports_in_app_install() {
        primary_cta_button("updates-install-btn", "Install Update", tokens)
            .child(icon("download", 12.5, tokens.cta_fg))
            .on_click(cx.listener(|this, _ev, _w, cx| {
                this.core.install_available_update_async();
                cx.notify();
            }))
            .into_any_element()
    } else {
        let c = cmd.clone();
        panel = panel.child(cmd_box(cmd, tokens));
        primary_cta_button("updates-copy-upgrade-cmd", "Copy Upgrade Command", tokens)
            .child(icon("copy", 12.5, tokens.cta_fg))
            .on_click(cx.listener(move |this, _ev, _w, cx| {
                copy_toast(this, c.clone(), "Copied upgrade command to clipboard", cx);
            }))
            .into_any_element()
    };

    let dismiss = ghost_button(
        "updates-dismiss-btn",
        "Dismiss Badge",
        tokens.text_secondary,
        tokens,
    )
    .on_click(cx.listener(move |this, _ev, _w, cx| {
        this.core.dismiss_update_badge(dismiss_ver.clone());
        this.push_toast("Update badge dismissed for this release");
        cx.notify();
    }));

    panel
        .child(row(8.0).flex_wrap().child(primary).child(dismiss))
        .into_any_element()
}

fn render_downloading(
    asset: &str,
    done: u64,
    total: Option<u64>,
    tokens: &PaletteTokens,
) -> AnyElement {
    let (label, ratio) = match total.filter(|&n| n > 0) {
        Some(n) => (
            format!("{} / {}", mib(done), mib(n)),
            (done as f32 / n as f32).clamp(0.0, 1.0),
        ),
        None => (mib(done), 0.15),
    };
    sub_row(tokens)
        .flex_col()
        .items_start()
        .border_color(tokens.tint(tokens.accent_sage, 0.30))
        .child(
            row(8.0)
                .w_full()
                .justify_between()
                .child(
                    t(asset, 11.5, tokens.text_primary)
                        .font_family(FONT_MONO)
                        .truncate(),
                )
                .child(
                    t(label, 11.0, tokens.accent_sage)
                        .font_family(FONT_MONO)
                        .whitespace_nowrap(),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(6.0))
                .rounded_full()
                .bg(tokens.border_subtle)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(ratio))
                        .rounded_full()
                        .bg(tokens.accent_sage),
                ),
        )
        .into_any_element()
}

fn banner(
    accent: Rgba,
    ic: &'static str,
    title: String,
    body: String,
    extra: Option<AnyElement>,
    action: AnyElement,
    tokens: &PaletteTokens,
) -> AnyElement {
    col(10.0)
        .w_full()
        .p(px(14.0))
        .rounded(px(10.0))
        .bg(tokens.tint(accent, 0.08))
        .border_1()
        .border_color(tokens.tint(accent, 0.34))
        .child(
            row(8.0)
                .child(icon(ic, 14.0, accent))
                .child(t(title, 12.5, tokens.text_primary).font_weight(FontWeight::SEMIBOLD)),
        )
        .child(t(body, 11.5, tokens.text_secondary))
        .when_some(extra, |el, x| el.child(x))
        .child(div().flex().child(action))
        .into_any_element()
}

fn status_line(
    dot: Option<Rgba>,
    msg: &'static str,
    fg: Rgba,
    border: Rgba,
    tokens: &PaletteTokens,
) -> AnyElement {
    sub_row(tokens)
        .border_color(border)
        .when_some(dot, |el, c| el.child(status_dot(c, 7.0)))
        .child(t(msg, 12.0, fg))
        .into_any_element()
}

fn cmd_box(cmd: String, tokens: &PaletteTokens) -> Div {
    t(cmd, 11.0, tokens.text_primary)
        .w_full()
        .px(px(11.0))
        .py(px(8.0))
        .rounded(px(7.0))
        .bg(tokens.tint(tokens.bg_base, 0.80))
        .border_1()
        .border_color(tokens.border_subtle)
        .font_family(FONT_MONO)
}

/// Maps an [`UpdateUiStatus`] to its concise badge label and semantic accent color.
pub(super) fn status_badge(
    status: &UpdateUiStatus,
    tokens: &PaletteTokens,
) -> (&'static str, Rgba) {
    match status {
        UpdateUiStatus::Idle => ("Idle", tokens.text_muted),
        UpdateUiStatus::Checking => ("Checking", tokens.accent_sage),
        UpdateUiStatus::UpToDate => ("Up to Date", tokens.status_ok),
        UpdateUiStatus::Available(_) => ("Available", tokens.accent_sage),
        UpdateUiStatus::Downloading { .. } => ("Downloading", tokens.accent_sage),
        UpdateUiStatus::Verifying => ("Verifying", tokens.accent_sage),
        UpdateUiStatus::Installing => ("Installing", tokens.accent_sage),
        UpdateUiStatus::ReadyToRestart { .. } => ("Restart Ready", tokens.status_ok),
        UpdateUiStatus::ManualRequired { .. } => ("Manual Step", tokens.ai_amber),
        UpdateUiStatus::Error(_) => ("Error", tokens.status_err),
    }
}

fn format_verification(report: &VerificationReport) -> String {
    let sha = if report.sha256_verified {
        "SHA-256 verified"
    } else {
        "SHA-256 not verified"
    };
    let cosign = match &report.cosign_status {
        CosignStatus::Verified => "Sigstore Cosign verified".into(),
        CosignStatus::SkippedNoCosign => "Cosign skipped (binary not installed)".into(),
        CosignStatus::Failed(reason) => format!("Cosign failed: {reason}"),
    };
    format!("{sha} · {cosign}")
}

fn mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
}

fn preview_notes(body: &str) -> String {
    let joined = body
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(MAX_NOTE_LINES)
        .collect::<Vec<_>>()
        .join("\n");
    truncate_chars(&joined, MAX_NOTE_CHARS)
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.into();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}
