use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, anyhow, bail};
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::cli::commands::forward::{print_exposure_warning, spawn_remote_forward};
use crate::cli::utils::resolve_connection;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Connection, Tunnel, TunnelKind};
use crate::services::SshService;
use crate::services::transport::{ForwardHandle, TransportKind, execute_with_fallback, pick_kind};
use crate::ui::{Glyph, Style, Tone};

use super::format::{build_json_items, format_tunnel_mapping, kind_tone, render_tunnel_table};
use super::{AddTunnelArgs, parse_tunnel_spec};

pub(super) async fn add_tunnel(args: AddTunnelArgs, config: AppConfig) -> Result<()> {
    let name = args.name.trim();
    if name.is_empty() {
        bail!("Tunnel name cannot be empty.");
    }

    let spec = parse_tunnel_spec(
        args.local.as_deref(),
        args.remote.as_deref(),
        args.dynamic.as_deref(),
    )?;

    let ssh_service = SshService::new(config.clone())?;
    let db = ssh_service.database();
    if db.tunnel(name)?.is_some() {
        bail!("A tunnel named '{name}' already exists.");
    }

    let connection =
        resolve_connection(&ssh_service, &args.host, "create tunnel for", true, &config).await?;

    let description = args
        .description
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty());

    let tunnel = Tunnel::new(
        name.to_string(),
        connection.id,
        spec.kind,
        spec.bind_host,
        spec.bind_port,
        spec.remote_host,
        spec.remote_port,
        args.auto_reconnect,
        description,
    );
    db.add_tunnel(&tunnel)?;

    let style = Style::terminal();
    println!(
        "{} Saved {} tunnel {} on {} ({})",
        style.mark(Glyph::Ok),
        style.paint(kind_tone(tunnel.kind), tunnel.kind.as_str()),
        style.paint(Tone::Strong, &tunnel.name),
        style.paint(Tone::Strong, &connection.name),
        format_tunnel_mapping(&tunnel, &style),
    );
    if tunnel.requires_exposure_warning() {
        println!(
            "  {} {}",
            style.mark(Glyph::Ask),
            style.paint(
                Tone::Warn,
                "Note: this tunnel binds beyond loopback or uses -R; an exposure warning will be shown on start."
            ),
        );
    }
    println!(
        "  {}",
        style.paint(
            Tone::Dim,
            &format!("Start with: bssh tunnel up {}", tunnel.name)
        )
    );
    Ok(())
}

pub(super) async fn list_tunnels(
    host: Option<String>,
    json: bool,
    config: AppConfig,
) -> Result<()> {
    let ssh_service = SshService::new(config.clone())?;
    let db = ssh_service.database();
    let (tunnels, filter_label) = if let Some(host_query) = host {
        let conn = resolve_host_filter(&ssh_service, &host_query, &config).await?;
        let rows = db.tunnels_for_connection(&conn.id)?;
        (rows, Some(conn.name))
    } else {
        (db.list_tunnels()?, None)
    };
    // Names of the listed tunnels' hosts only: no full scan with tags and aliases.
    let ids: Vec<String> = tunnels
        .iter()
        .map(|t| t.connection_id.to_string())
        .collect();
    let connections: HashMap<Uuid, Connection> = db
        .connections_by_ids(&ids)?
        .into_iter()
        .map(|c| (c.id, c))
        .collect();

    if json {
        let items = build_json_items(&tunnels, &connections);
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }

    let style = Style::terminal();
    let rendered = render_tunnel_table(&tunnels, &connections, filter_label.as_deref(), &style);
    println!("{rendered}");
    Ok(())
}

async fn resolve_host_filter(
    ssh_service: &SshService,
    host_query: &str,
    config: &AppConfig,
) -> Result<Connection> {
    // Exact name, then alias, then fuzzy pick (see `resolve_connection`).
    resolve_connection(ssh_service, host_query, "filter tunnels for", true, config).await
}

pub(super) fn select_tunnels_for_up(
    db: &Database,
    names: &[String],
    host_filter: Option<&Connection>,
) -> Result<Vec<Tunnel>> {
    if names.is_empty() {
        let conn = host_filter
            .ok_or_else(|| anyhow!("Specify one or more tunnel names, or pass --host <HOST>."))?;
        let tunnels = db.tunnels_for_connection(&conn.id)?;
        if tunnels.is_empty() {
            bail!("No saved tunnels found for host '{}'.", conn.name);
        }
        return Ok(tunnels);
    }

    let mut selected = Vec::with_capacity(names.len());
    let mut seen = HashSet::new();
    for raw_name in names {
        let tunnel = db
            .tunnel(raw_name)?
            .ok_or_else(|| anyhow!("Tunnel '{raw_name}' not found."))?;
        if let Some(conn) = host_filter
            && tunnel.connection_id != conn.id
        {
            bail!(
                "Tunnel '{}' does not belong to host '{}'.",
                tunnel.name,
                conn.name
            );
        }
        if seen.insert(tunnel.id) {
            selected.push(tunnel);
        }
    }
    Ok(selected)
}

struct ActiveTunnel {
    tunnel: Tunnel,
    conn: Connection,
    transport_label: &'static str,
    handle: ForwardHandle,
}

pub(super) async fn up_tunnels(
    names: Vec<String>,
    host: Option<String>,
    config: AppConfig,
) -> Result<()> {
    let ssh_service = SshService::new(config.clone())?;
    let db = ssh_service.database();

    let host_conn = match host {
        Some(ref host_query) => Some(resolve_host_filter(&ssh_service, host_query, &config).await?),
        None => None,
    };

    let tunnels = select_tunnels_for_up(db, &names, host_conn.as_ref())?;

    // Resolve connections and verify no unconfirmed team sync route changes before launching.
    let mut resolved: Vec<(Tunnel, Connection)> = Vec::with_capacity(tunnels.len());
    let mut confirmed_ids = HashSet::new();
    for tunnel in tunnels {
        let conn = db
            .connection(&tunnel.connection_id.to_string())?
            .ok_or_else(|| {
                anyhow!(
                    "Connection for tunnel '{}' (id {}) no longer exists.",
                    tunnel.name,
                    tunnel.connection_id
                )
            })?;
        if confirmed_ids.insert(conn.id) {
            ssh_service.confirm_pending_change(&conn)?;
        }
        resolved.push((tunnel, conn));
    }

    // Show exposure warnings up front for any remote or non-loopback tunnel.
    for (tunnel, conn) in &resolved {
        if tunnel.requires_exposure_warning() {
            let target = tunnel.remote_host.as_deref().zip(tunnel.remote_port);
            print_exposure_warning(
                tunnel.kind,
                &tunnel.bind_host,
                tunnel.bind_port,
                target,
                &conn.name,
            );
        }
    }

    // Start all tunnels concurrently. Collect every outcome so partial failures cleanly
    // cancel any handles that already came up.
    let mut starters: JoinSet<(String, Result<ActiveTunnel>)> = JoinSet::new();
    for (tunnel, conn) in resolved {
        let cfg = config.clone();
        let name = tunnel.name.clone();
        starters.spawn(async move {
            let res = start_single_tunnel(tunnel, conn, cfg).await;
            (name, res)
        });
    }

    let mut active: Vec<ActiveTunnel> = Vec::new();
    let mut errors: Vec<(String, anyhow::Error)> = Vec::new();
    while let Some(joined) = starters.join_next().await {
        match joined {
            Ok((_, Ok(started))) => active.push(started),
            Ok((name, Err(err))) => errors.push((name, err)),
            Err(join_err) => errors.push(("<task>".into(), anyhow!("task join error: {join_err}"))),
        }
    }

    if !errors.is_empty() {
        cancel_all(active.into_iter().map(|a| a.handle).collect()).await;
        let summary = errors
            .into_iter()
            .map(|(name, err)| format!("{name}: {err}"))
            .collect::<Vec<_>>()
            .join("; ");
        bail!("Failed to start tunnel(s): {summary}");
    }

    let style = Style::stderr();
    for item in &active {
        let reconnect_note = if item.tunnel.auto_reconnect {
            " · auto-reconnect"
        } else {
            ""
        };
        eprintln!(
            "{} {} [{}] {} via {} ({}{})",
            style.mark(Glyph::Running),
            style.paint(Tone::Strong, &item.tunnel.name),
            style.paint(kind_tone(item.tunnel.kind), item.tunnel.kind.as_str()),
            format_tunnel_mapping(&item.tunnel, &style),
            style.paint(Tone::Strong, &item.conn.name),
            item.transport_label,
            reconnect_note,
        );
    }
    eprintln!("   Press Ctrl+C to stop.\n");

    tokio::signal::ctrl_c()
        .await
        .context("Ctrl+C signal handler")?;

    let count = active.len();
    eprintln!("\nShutting down {count} tunnel(s)…");
    cancel_all(active.into_iter().map(|a| a.handle).collect()).await;
    eprintln!("Done.");
    Ok(())
}

async fn start_single_tunnel(
    tunnel: Tunnel,
    conn: Connection,
    config: AppConfig,
) -> Result<ActiveTunnel> {
    match tunnel.kind {
        TunnelKind::Local => {
            let remote_host = tunnel
                .remote_host
                .clone()
                .ok_or_else(|| anyhow!("local tunnel '{}' is missing remote_host", tunnel.name))?;
            let remote_port = tunnel
                .remote_port
                .ok_or_else(|| anyhow!("local tunnel '{}' is missing remote_port", tunnel.name))?;
            let kind = pick_kind(&conn, &config);
            let bind_host = tunnel.bind_host.clone();
            let bind_port = tunnel.bind_port;
            let handle = execute_with_fallback(&conn, &config, |transport| {
                let c = conn.clone();
                let bh = bind_host.clone();
                let rh = remote_host.clone();
                Box::pin(async move {
                    transport
                        .forward_local(&c, &bh, bind_port, &rh, remote_port)
                        .await
                })
            })
            .await
            .map_err(|e| anyhow!("{e}"))?;
            let transport_label = match kind {
                TransportKind::Native => "native",
                TransportKind::Subprocess => "subprocess",
            };
            Ok(ActiveTunnel {
                tunnel,
                conn,
                transport_label,
                handle,
            })
        }
        TunnelKind::Dynamic => {
            let kind = pick_kind(&conn, &config);
            let bind_host = tunnel.bind_host.clone();
            let bind_port = tunnel.bind_port;
            let handle = execute_with_fallback(&conn, &config, |transport| {
                let c = conn.clone();
                let bh = bind_host.clone();
                Box::pin(async move { transport.forward_dynamic(&c, &bh, bind_port).await })
            })
            .await
            .map_err(|e| anyhow!("{e}"))?;
            let transport_label = match kind {
                TransportKind::Native => "native",
                TransportKind::Subprocess => "subprocess",
            };
            Ok(ActiveTunnel {
                tunnel,
                conn,
                transport_label,
                handle,
            })
        }
        TunnelKind::Remote => {
            let local_host = tunnel.remote_host.clone().ok_or_else(|| {
                anyhow!(
                    "remote tunnel '{}' is missing local target host",
                    tunnel.name
                )
            })?;
            let local_port = tunnel.remote_port.ok_or_else(|| {
                anyhow!(
                    "remote tunnel '{}' is missing local target port",
                    tunnel.name
                )
            })?;
            let handle = spawn_remote_forward(
                &conn,
                &tunnel.bind_host,
                tunnel.bind_port,
                &local_host,
                local_port,
                &config,
            )
            .await?;
            Ok(ActiveTunnel {
                tunnel,
                conn,
                transport_label: "subprocess",
                handle,
            })
        }
    }
}

async fn cancel_all(handles: Vec<ForwardHandle>) {
    let mut set = JoinSet::new();
    for handle in handles {
        set.spawn(async move {
            handle.cancel().await;
        });
    }
    while set.join_next().await.is_some() {}
}
