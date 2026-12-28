//! Optional components and module toggle switches card.

use gpui::{AnyElement, Context, div, prelude::*, px};

use super::super::render_switch_row;
use crate::app::BsshWorkspace;
use crate::components::badges::{pill_chip, sculpted_card, section_eyebrow};
use crate::theme_bridge::{PaletteTokens, icon};

pub(in crate::views::settings) fn render_components_card(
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
        m.scheduler,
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
                    format!("{enabled_count}/12 enabled"),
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
            "mod-scheduler",
            "Job Scheduler",
            "Recurring cron jobs, backups, audits, and webhooks.",
            m.scheduler,
            tokens,
            cx,
            |t| {
                t.core.settings.modules.scheduler = !t.core.settings.modules.scheduler;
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
