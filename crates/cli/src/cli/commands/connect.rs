use crate::cli::utils::resolve_connection;
use crate::config::AppConfig;
use crate::models::{Connection, validation};
use crate::services::transport::cli_console;
use crate::services::{ConnectOverrides, SshService};
use crate::ui::{Glyph, Style};
use anyhow::{Result, anyhow};
use tracing::info;

/// What `bssh connect` was asked to do; `record` is `None` when neither
/// `--record` nor `--no-record` was given.
pub struct ConnectArgs {
    pub target: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub kerberos: Option<bool>,
    pub bastion: Option<String>,
    pub no_bastion: bool,
    pub bastion_user: Option<String>,
    pub key: Option<String>,
    pub record: Option<bool>,
    pub console: bool,
}

/// Decide whether this connect call should open a console session instead of SSH.
fn select_console_uri(connection: &Connection, explicit_console: bool) -> Result<Option<&str>> {
    if explicit_console {
        let uri = connection.effective_console_uri().ok_or_else(|| {
            anyhow!(
                "connection '{}' has no console URI configured (supported schemes: pve://, vsphere://, docker://, k8s://, ssm://)",
                connection.name
            )
        })?;
        return Ok(Some(uri));
    }
    if validation::is_console_uri(&connection.host) {
        return Ok(Some(connection.host.as_str()));
    }
    Ok(None)
}

pub async fn execute(args: ConnectArgs, config: AppConfig) -> Result<()> {
    let ConnectArgs {
        target,
        user,
        port,
        kerberos,
        bastion,
        no_bastion,
        bastion_user,
        key,
        record,
        console,
    } = args;
    info!("Connecting to target: {}", target);

    let ssh_service = SshService::new(config.clone())?;

    let mut connection =
        match resolve_connection(&ssh_service, &target, "connect to", true, &config).await {
            Ok(c) => c,
            Err(_) => {
                info!(
                    "Connection not resolved, attempting direct connection to {}",
                    target
                );
                Connection {
                    bastion: bastion.clone(),
                    bastion_user: bastion_user.clone(),
                    use_kerberos: kerberos.unwrap_or(config.use_kerberos_by_default),
                    key_path: key.clone(),
                    ..Connection::new(
                        target.clone(),
                        target.clone(),
                        user.clone().unwrap_or_else(|| config.default_user.clone()),
                        port.unwrap_or(config.default_port),
                    )
                }
            }
        };

    if let Some(stale_since) = connection.stale_since {
        let source_name = ssh_service
            .database()
            .list_sources()?
            .into_iter()
            .find(|summary| Some(summary.source.id) == connection.source_id)
            .map(|summary| summary.source.name)
            .unwrap_or_else(|| "its source".to_string());
        let err_style = Style::stderr();
        eprintln!(
            "{} not seen in the last sync of {} (since {})",
            err_style.mark(Glyph::Ask),
            source_name,
            stale_since.format("%Y-%m-%d")
        );
    }

    // Team connections go into the team's audit log at the next `bssh teams
    // sync`. Best-effort: auditing must never stand between you and a host.
    if connection.source_id.is_some() {
        let recorded = crate::services::teams::session::record_session_start(
            ssh_service.database(),
            &connection,
        );
        if let Err(e) = recorded {
            tracing::warn!("couldn't queue the team audit event: {e:#}");
        }
    }

    if let Some(uri) = select_console_uri(&connection, console)? {
        let uri = uri.to_string();
        connection.update_last_used();
        if let Err(e) = ssh_service.database().touch_connection(&connection) {
            tracing::warn!("couldn't update last_used for console session: {e:#}");
        }
        let exit_code =
            cli_console::run_console_session(ssh_service.database(), &connection, &uri)?;
        if exit_code != 0 {
            std::process::exit(exit_code);
        }
        return Ok(());
    }

    ssh_service
        .connect_to_connection(
            &connection,
            ConnectOverrides {
                user,
                port,
                kerberos,
                bastion,
                no_bastion,
                bastion_user,
                key,
                record,
            },
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_console_requires_effective_console_uri() {
        let mut conn = Connection::new("vm1".into(), "10.0.0.5".into(), "root".into(), 22);
        assert!(select_console_uri(&conn, true).is_err());
        assert_eq!(select_console_uri(&conn, false).unwrap(), None);

        conn.console_uri = Some("pve://node1/qemu/101".into());
        assert_eq!(
            select_console_uri(&conn, true).unwrap(),
            Some("pve://node1/qemu/101")
        );
        assert_eq!(select_console_uri(&conn, false).unwrap(), None);
    }

    #[test]
    fn console_uri_host_auto_dispatches_without_flag() {
        let conn = Connection::new("ct1".into(), "docker://nginx".into(), "root".into(), 22);
        assert_eq!(
            select_console_uri(&conn, false).unwrap(),
            Some("docker://nginx")
        );
        assert_eq!(
            select_console_uri(&conn, true).unwrap(),
            Some("docker://nginx")
        );
    }

    #[test]
    fn connect_console_flag_parses() {
        use crate::cli::parser::{Cli, Commands};
        use clap::Parser;

        let cli = Cli::try_parse_from(["bssh", "connect", "vm1", "--console"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Connect(ref args)) if args.target == "vm1" && args.console
        ));

        let plain = Cli::try_parse_from(["bssh", "connect", "vm1"]).unwrap();
        assert!(matches!(
            plain.command,
            Some(Commands::Connect(ref args)) if args.target == "vm1" && !args.console
        ));
    }
}
