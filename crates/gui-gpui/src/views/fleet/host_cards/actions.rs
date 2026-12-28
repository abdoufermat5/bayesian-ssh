//! Source filtering predicates, SSH command formatting, and empty state views.

use bssh_gui_core::app_core::FleetItem;
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use crate::app::BsshWorkspace;
use crate::components::badges::{ghost_button, primary_cta_button, sculpted_card};
use crate::theme_bridge::{PaletteTokens, icon};

pub(in crate::views::fleet) fn matches_source_filter(item: &FleetItem, filter: &str) -> bool {
    let src = item.source_kind.to_ascii_lowercase();
    let provider = item
        .provider_meta
        .as_ref()
        .and_then(|m| m.provider.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();
    let uri = item.host_uri.to_ascii_lowercase();
    let console = item
        .console_uri
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let f = filter.to_ascii_lowercase();
    match f.as_str() {
        "ssh" => {
            src.contains("ssh")
                || src.contains("saved")
                || provider.contains("ssh")
                || (item.source_id.is_none() && uri.starts_with("ssh://"))
        }
        "pve" => {
            src.contains("pve")
                || src.contains("proxmox")
                || provider.contains("pve")
                || provider.contains("proxmox")
                || uri.starts_with("pve://")
                || console.starts_with("pve://")
        }
        "vsphere" => {
            src.contains("vsphere")
                || src.contains("vmware")
                || provider.contains("vsphere")
                || provider.contains("vmware")
                || provider.contains("vcenter")
                || provider.contains("esxi")
                || uri.starts_with("vsphere://")
                || console.starts_with("vsphere://")
        }
        "cloud" => is_cloud_provider(&src, &provider, &uri, &console),
        "k8s" => {
            src.contains("k8s")
                || src.contains("kubernetes")
                || provider.contains("k8s")
                || provider.contains("kubernetes")
                || uri.starts_with("k8s://")
                || console.starts_with("k8s://")
        }
        "docker" => {
            src.contains("docker")
                || provider.contains("docker")
                || provider.contains("podman")
                || uri.starts_with("docker://")
                || console.starts_with("docker://")
        }
        "tailscale" => src.contains("tailscale") || provider.contains("tailscale"),
        "ssm" => {
            src.contains("ssm")
                || src.contains("aws")
                || provider.contains("aws")
                || provider.contains("ec2")
                || uri.starts_with("ssm://")
                || console.starts_with("ssm://")
        }
        _ => src.contains(&f) || provider.contains(&f) || uri.contains(&f),
    }
}

fn is_cloud_provider(src: &str, provider: &str, uri: &str, console: &str) -> bool {
    let matches = |s: &str| {
        s.contains("aws")
            || s.contains("ssm")
            || s.contains("ec2")
            || s.contains("gcp")
            || s.contains("gce")
            || s.contains("azure")
            || s.contains("hetzner")
            || s.contains("hcloud")
            || s.contains("digitalocean")
            || s == "do"
    };
    matches(src)
        || matches(provider)
        || uri.starts_with("ssm://")
        || uri.starts_with("gcp://")
        || uri.starts_with("iap://")
        || uri.starts_with("azure://")
        || uri.starts_with("az://")
        || console.starts_with("ssm://")
}

pub(super) fn format_copy_ssh_cmd(item: &FleetItem) -> String {
    let target = item
        .host_uri
        .strip_prefix("ssh://")
        .unwrap_or(&item.host_uri);
    match target.rsplit_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() && port != "22" => {
            format!("ssh -p {port} {host}")
        }
        Some((host, port)) if port.parse::<u16>().is_ok() => format!("ssh {host}"),
        _ => format!("ssh {target}"),
    }
}

pub(super) fn render_empty_fleet(
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(32.0))
        .gap(px(14.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .w(px(48.0))
                .h(px(48.0))
                .rounded(px(14.0))
                .bg(tokens.tint(tokens.accent_sage, 0.12))
                .border_1()
                .border_color(tokens.tint(tokens.accent_sage, 0.30))
                .child(icon("server", 22.0, tokens.accent_sage)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(tokens.text_primary)
                        .child("No saved hosts yet"),
                )
                .child(
                    div()
                        .max_w(px(440.0))
                        .text_size(px(12.0))
                        .text_color(tokens.text_secondary)
                        .child(
                            "Add your first SSH server, jump bastion, or hypervisor target to connect with one click, track topology routes, and run PQC audits.",
                        ),
                ),
        )
        .child(
            primary_cta_button("fleet-add-first-btn", "+ Add First Connection", tokens).on_click(
                cx.listener(|this, _ev, _window, cx| {
                    this.fleet_search_focused = false;
                    this.open_add_host_modal();
                    cx.notify();
                }),
            ),
        )
        .into_any_element()
}

pub(super) fn render_no_matches(
    tokens: &PaletteTokens,
    cx: &mut Context<BsshWorkspace>,
) -> AnyElement {
    sculpted_card(tokens)
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(28.0))
        .gap(px(12.0))
        .child(icon("search", 20.0, tokens.text_muted))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(tokens.text_primary)
                .child("No hosts match your current filter"),
        )
        .child(
            ghost_button(
                "fleet-clear-filters",
                "Clear Filters",
                tokens.text_secondary,
                tokens,
            )
            .on_click(cx.listener(|this, _ev, _window, cx| {
                this.fleet_search_field.clear();
                this.fleet_source_filter = "All";
                this.fleet_tag_filter = None;
                this.fleet_pq_only = false;
                cx.notify();
            })),
        )
        .into_any_element()
}
