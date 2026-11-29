//! `bssh tunnel` — manage and launch saved SSH tunnel profiles (`-L`, `-R`, `-D`).

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result, anyhow, bail};
use serde::Serialize;
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::cli::TunnelCommands;
use crate::cli::commands::forward::{
    format_endpoint, parse_dynamic_spec, parse_local_spec, parse_remote_spec,
    print_exposure_warning, spawn_remote_forward,
};
use crate::cli::utils::resolve_connection;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Connection, Tunnel, TunnelKind};
use crate::services::SshService;
use crate::services::transport::{ForwardHandle, TransportKind, execute_with_fallback, pick_kind};
use crate::ui::{Glyph, Style, Table, Tone, heading};

/// JSON row returned by `bssh tunnel list --json`.
#[derive(Debug, Serialize)]
struct TunnelListItem {
    #[serde(flatten)]
    tunnel: Tunnel,
    host: Option<String>,
    exposure_warning: bool,
}

/// Dispatch `bssh tunnel <subcommand>`.
pub async fn execute(command: TunnelCommands, config: AppConfig) -> Result<()> {
    match command {
        TunnelCommands::Add {
            name,
            host,
            local,
            remote,
            dynamic,
            auto_reconnect,
            description,
        } => {
            add_tunnel(
                AddTunnelArgs {
                    name,
                    host,
                    local,
                    remote,
                    dynamic,
                    auto_reconnect,
                    description,
                },
                config,
            )
            .await
        }
        TunnelCommands::List { host, json } => list_tunnels(host, json, config).await,
        TunnelCommands::Up { names, host } => up_tunnels(names, host, config).await,
        TunnelCommands::Remove { name } => remove_tunnel(&name, &config),
    }
}

struct AddTunnelArgs {
    name: String,
    host: String,
    local: Option<String>,
    remote: Option<String>,
    dynamic: Option<String>,
    auto_reconnect: bool,
    description: Option<String>,
}

struct ParsedTunnelSpec {
    kind: TunnelKind,
    bind_host: String,
    bind_port: u16,
    remote_host: Option<String>,
    remote_port: Option<u16>,
}

fn parse_tunnel_spec(
    local: Option<&str>,
    remote: Option<&str>,
    dynamic: Option<&str>,
) -> Result<ParsedTunnelSpec> {
    match (local, remote, dynamic) {
        (Some(spec), None, None) => {
            let (bind_host, bind_port, remote_host, remote_port) =
                parse_local_spec(spec).context("invalid -L spec")?;
            Ok(ParsedTunnelSpec {
                kind: TunnelKind::Local,
                bind_host,
                bind_port,
                remote_host: Some(remote_host),
                remote_port: Some(remote_port),
            })
        }
        (None, Some(spec), None) => {
            let (bind_host, bind_port, local_host, local_port) =
                parse_remote_spec(spec).context("invalid -R spec")?;
            Ok(ParsedTunnelSpec {
                kind: TunnelKind::Remote,
                bind_host,
                bind_port,
                remote_host: Some(local_host),
                remote_port: Some(local_port),
            })
        }
        (None, None, Some(spec)) => {
            let (bind_host, bind_port) = parse_dynamic_spec(spec).context("invalid -D spec")?;
            Ok(ParsedTunnelSpec {
                kind: TunnelKind::Dynamic,
                bind_host,
                bind_port,
                remote_host: None,
                remote_port: None,
            })
        }
        (None, None, None) => bail!("specify one of -L <SPEC>, -R <SPEC>, or -D <SPEC>"),
        _ => bail!("specify only one of -L, -R, or -D"),
    }
}

async fn add_tunnel(args: AddTunnelArgs, config: AppConfig) -> Result<()> {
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

async fn list_tunnels(host: Option<String>, json: bool, config: AppConfig) -> Result<()> {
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

fn build_json_items(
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

fn render_tunnel_table(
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

fn select_tunnels_for_up(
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

async fn up_tunnels(names: Vec<String>, host: Option<String>, config: AppConfig) -> Result<()> {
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

fn remove_tunnel(name: &str, config: &AppConfig) -> Result<()> {
    let db = Database::new(config)?;
    if !db.remove_tunnel(name)? {
        bail!("Tunnel '{name}' not found.");
    }
    let style = Style::terminal();
    println!(
        "{} Removed tunnel {}",
        style.mark(Glyph::Ok),
        style.paint(Tone::Strong, name)
    );
    Ok(())
}

fn kind_tone(kind: TunnelKind) -> Tone {
    match kind {
        TunnelKind::Local => Tone::Info,
        TunnelKind::Remote => Tone::Warn,
        TunnelKind::Dynamic => Tone::Ok,
    }
}

fn format_tunnel_mapping(tunnel: &Tunnel, style: &Style) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn test_db() -> (TempDir, AppConfig, Database) {
        let dir = TempDir::new().unwrap();
        let config = AppConfig {
            database_path: dir.path().join("tunnels.db"),
            ..Default::default()
        };
        let db = Database::new(&config).unwrap();
        (dir, config, db)
    }

    fn seed_connection(db: &Database, name: &str, host: &str) -> Connection {
        let conn = Connection::new(name.into(), host.into(), "deploy".into(), 22);
        db.add_connection(&conn).unwrap();
        conn
    }

    #[test]
    fn parse_tunnel_spec_handles_all_three_kinds() {
        let local = parse_tunnel_spec(Some("5432:localhost:5432"), None, None).unwrap();
        assert_eq!(local.kind, TunnelKind::Local);
        assert_eq!(local.bind_host, "127.0.0.1");
        assert_eq!(local.bind_port, 5432);
        assert_eq!(local.remote_host.as_deref(), Some("localhost"));
        assert_eq!(local.remote_port, Some(5432));

        let remote = parse_tunnel_spec(None, Some("[::]:8080:[::1]:3000"), None).unwrap();
        assert_eq!(remote.kind, TunnelKind::Remote);
        assert_eq!(remote.bind_host, "::");
        assert_eq!(remote.bind_port, 8080);
        assert_eq!(remote.remote_host.as_deref(), Some("::1"));
        assert_eq!(remote.remote_port, Some(3000));

        let dynamic = parse_tunnel_spec(None, None, Some("0.0.0.0:1080")).unwrap();
        assert_eq!(dynamic.kind, TunnelKind::Dynamic);
        assert_eq!(dynamic.bind_host, "0.0.0.0");
        assert_eq!(dynamic.bind_port, 1080);
        assert_eq!(dynamic.remote_host, None);
        assert_eq!(dynamic.remote_port, None);

        assert!(parse_tunnel_spec(None, None, None).is_err());
        assert!(parse_tunnel_spec(Some("1:h:2"), Some("1:h:2"), None).is_err());
    }

    #[test]
    fn select_tunnels_for_up_supports_names_host_and_dedup() {
        let (_dir, _cfg, db) = test_db();
        let db_conn = seed_connection(&db, "db01", "10.0.0.10");
        let app_conn = seed_connection(&db, "app01", "10.0.0.20");

        let t1 = Tunnel::new(
            "pg".into(),
            db_conn.id,
            TunnelKind::Local,
            "127.0.0.1".into(),
            5432,
            Some("localhost".into()),
            Some(5432),
            false,
            Some("Postgres".into()),
        );
        let t2 = Tunnel::new(
            "hook".into(),
            app_conn.id,
            TunnelKind::Remote,
            "127.0.0.1".into(),
            8080,
            Some("127.0.0.1".into()),
            Some(3000),
            true,
            None,
        );
        db.add_tunnel(&t1).unwrap();
        db.add_tunnel(&t2).unwrap();

        // Multi-name selection deduplicates repeated names.
        let picked =
            select_tunnels_for_up(&db, &["pg".into(), "hook".into(), "pg".into()], None).unwrap();
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].name, "pg");
        assert_eq!(picked[1].name, "hook");

        // Host-only selection fetches all tunnels for that host.
        let by_host = select_tunnels_for_up(&db, &[], Some(&db_conn)).unwrap();
        assert_eq!(by_host.len(), 1);
        assert_eq!(by_host[0].name, "pg");

        // Mismatched name + host fails cleanly.
        assert!(select_tunnels_for_up(&db, &["hook".into()], Some(&db_conn)).is_err());

        // Unknown name fails cleanly.
        assert!(select_tunnels_for_up(&db, &["missing".into()], None).is_err());
    }

    #[test]
    fn render_table_and_json_include_exposure_metadata() {
        let (_dir, _cfg, db) = test_db();
        let conn = seed_connection(&db, "bastion", "10.0.0.1");

        let local_safe = Tunnel::new(
            "pg".into(),
            conn.id,
            TunnelKind::Local,
            "127.0.0.1".into(),
            5432,
            Some("db.internal".into()),
            Some(5432),
            false,
            Some("DB".into()),
        );
        let remote_exposed = Tunnel::new(
            "hook".into(),
            conn.id,
            TunnelKind::Remote,
            "0.0.0.0".into(),
            8080,
            Some("127.0.0.1".into()),
            Some(3000),
            true,
            None,
        );
        let socks = Tunnel::new(
            "socks".into(),
            conn.id,
            TunnelKind::Dynamic,
            "::1".into(),
            1080,
            None,
            None,
            false,
            None,
        );

        let tunnels = vec![local_safe, remote_exposed, socks];
        let mut connections = HashMap::new();
        connections.insert(conn.id, conn);

        let plain = Style::plain();
        assert_eq!(
            format_tunnel_mapping(&tunnels[0], &plain),
            "127.0.0.1:5432 → db.internal:5432"
        );
        assert_eq!(
            format_tunnel_mapping(&tunnels[1], &plain),
            "0.0.0.0:8080 → 127.0.0.1:3000"
        );
        assert_eq!(
            format_tunnel_mapping(&tunnels[2], &plain),
            "socks5://[::1]:1080"
        );

        let rendered = render_tunnel_table(&tunnels, &connections, None, &plain);
        assert!(rendered.contains("Tunnels"));
        assert!(rendered.contains("pg"));
        assert!(rendered.contains("bastion"));
        assert!(rendered.contains("hook"));
        assert!(rendered.contains("auto-reconnect"));
        assert!(rendered.contains("exposed"));
        assert!(rendered.contains("socks5://[::1]:1080"));
        assert!(rendered.contains("Total: 3 tunnel(s)"));

        let items = build_json_items(&tunnels, &connections);
        let json_val = serde_json::to_value(&items).unwrap();
        let arr = json_val.as_array().unwrap();
        assert_eq!(arr.len(), 3);
        assert_eq!(arr[0]["name"], "pg");
        assert_eq!(arr[0]["host"], "bastion");
        assert_eq!(arr[0]["exposure_warning"], false);
        assert_eq!(arr[1]["name"], "hook");
        assert_eq!(arr[1]["kind"], "remote");
        assert_eq!(arr[1]["exposure_warning"], true);
        assert_eq!(arr[2]["name"], "socks");
        assert_eq!(arr[2]["kind"], "dynamic");
        assert_eq!(arr[2]["exposure_warning"], false);
    }

    #[test]
    fn remove_tunnel_deletes_and_reports_missing() {
        let (_dir, config, db) = test_db();
        let conn = seed_connection(&db, "db01", "10.0.0.10");
        let t = Tunnel::new(
            "pg".into(),
            conn.id,
            TunnelKind::Local,
            "127.0.0.1".into(),
            5432,
            Some("localhost".into()),
            Some(5432),
            false,
            None,
        );
        db.add_tunnel(&t).unwrap();

        remove_tunnel("pg", &config).unwrap();
        assert!(db.tunnel("pg").unwrap().is_none());
        assert!(remove_tunnel("pg", &config).is_err());
    }
}
