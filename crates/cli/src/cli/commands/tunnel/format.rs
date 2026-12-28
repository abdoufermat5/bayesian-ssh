use std::collections::HashMap;

use uuid::Uuid;

use crate::cli::commands::forward::format_endpoint;
use crate::models::{Connection, Tunnel, TunnelKind};
use crate::ui::{Glyph, Style, Table, Tone, heading};

use super::TunnelListItem;

pub(super) fn build_json_items(
    tunnels: &[Tunnel],
    connections: &HashMap<Uuid, Connection>,
) -> Vec<TunnelListItem> {
    tunnels
        .iter()
        .map(|t| TunnelListItem {
            host: connections.get(&t.connection_id).map(|c| c.name.clone()),
            exposure_warning: t.requires_exposure_warning(),
            tunnel: t.clone(),
        })
        .collect()
}

pub(super) fn render_tunnel_table(
    tunnels: &[Tunnel],
    connections: &HashMap<Uuid, Connection>,
    host_filter: Option<&str>,
    style: &Style,
) -> String {
    if tunnels.is_empty() {
        let msg = match host_filter {
            Some(host) => format!("{} No saved tunnels for '{host}'.", style.mark(Glyph::Dot)),
            None => format!("{} No saved tunnels.", style.mark(Glyph::Dot)),
        };
        let hint = style.paint(
            Tone::Dim,
            "Use 'bssh tunnel add <name> <host> (-L|-R|-D) <spec>' to create one.",
        );
        return format!("{msg}\n  {hint}");
    }

    let dot = style.glyph(Glyph::Dot);
    let meta = match host_filter {
        Some(host) => format!("{} {dot} host: {host}", tunnels.len()),
        None => format!("{}", tunnels.len()),
    };

    let mut out = String::new();
    out.push_str(&heading(style, "Tunnels", Some(&meta)));
    out.push('\n');

    let mut table = Table::new(&["NAME", "HOST", "KIND", "MAPPING", "INFO"]);
    for tunnel in tunnels {
        let host_name = connections
            .get(&tunnel.connection_id)
            .map(|c| c.name.as_str())
            .unwrap_or("<missing>");
        let mut info_parts = Vec::new();
        if tunnel.auto_reconnect {
            info_parts.push(style.paint(Tone::Info, "auto-reconnect"));
        }
        if tunnel.requires_exposure_warning() {
            info_parts.push(style.paint(Tone::Warn, "exposed"));
        }
        if let Some(desc) = tunnel.description.as_deref()
            && !desc.is_empty()
        {
            info_parts.push(style.paint(Tone::Dim, desc));
        }

        table.row(vec![
            style.paint(Tone::Strong, &tunnel.name),
            host_name.to_string(),
            style.paint(kind_tone(tunnel.kind), tunnel.kind.as_str()),
            format_tunnel_mapping(tunnel, style),
            info_parts.join(" "),
        ]);
    }

    out.push_str(table.render(style).trim_end_matches('\n'));
    out.push_str(&format!(
        "\n\n{}",
        style.paint(Tone::Dim, &format!("Total: {} tunnel(s)", tunnels.len()))
    ));
    out
}

pub(super) fn kind_tone(kind: TunnelKind) -> Tone {
    match kind {
        TunnelKind::Local => Tone::Info,
        TunnelKind::Remote => Tone::Warn,
        TunnelKind::Dynamic => Tone::Ok,
    }
}

pub(super) fn format_tunnel_mapping(tunnel: &Tunnel, style: &Style) -> String {
    let arrow = style.glyph(Glyph::Arrow);
    let bind = format_endpoint(&tunnel.bind_host, tunnel.bind_port);
    match tunnel.kind {
        TunnelKind::Dynamic => format!("socks5://{bind}"),
        TunnelKind::Local | TunnelKind::Remote => {
            let target = match (tunnel.remote_host.as_deref(), tunnel.remote_port) {
                (Some(h), Some(p)) => format_endpoint(h, p),
                _ => "<invalid>".to_string(),
            };
            format!("{bind} {arrow} {target}")
        }
    }
}
