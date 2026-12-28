//! `bssh tunnel` — manage and launch saved SSH tunnel profiles (`-L`, `-R`, `-D`).

mod format;
mod handlers;

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::cli::TunnelCommands;
use crate::cli::commands::forward::{parse_dynamic_spec, parse_local_spec, parse_remote_spec};
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Tunnel, TunnelKind};
use crate::ui::{Glyph, Style, Tone};

use handlers::{add_tunnel, list_tunnels, up_tunnels};

/// JSON row returned by `bssh tunnel list --json`.
#[derive(Debug, Serialize)]
pub(super) struct TunnelListItem {
    #[serde(flatten)]
    pub(super) tunnel: Tunnel,
    pub(super) host: Option<String>,
    pub(super) exposure_warning: bool,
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

pub(super) struct AddTunnelArgs {
    pub(super) name: String,
    pub(super) host: String,
    pub(super) local: Option<String>,
    pub(super) remote: Option<String>,
    pub(super) dynamic: Option<String>,
    pub(super) auto_reconnect: bool,
    pub(super) description: Option<String>,
}

pub(super) struct ParsedTunnelSpec {
    pub(super) kind: TunnelKind,
    pub(super) bind_host: String,
    pub(super) bind_port: u16,
    pub(super) remote_host: Option<String>,
    pub(super) remote_port: Option<u16>,
}

pub(super) fn parse_tunnel_spec(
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

#[cfg(test)]
mod tests;
