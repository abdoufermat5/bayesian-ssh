use crate::cli::utils::{confirm, resolve_connection};
use crate::config::AppConfig;
use crate::services::SshService;
use crate::ui::{Glyph, Style, Tone};
use anyhow::Result;
use tracing::info;

/// Whether removal asks for confirmation first.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Confirmation {
    Ask,
    Skip,
}

impl From<bool> for Confirmation {
    fn from(force: bool) -> Self {
        if force { Self::Skip } else { Self::Ask }
    }
}

pub async fn execute(
    target: Option<String>,
    tag: Option<String>,
    force: bool,
    config: AppConfig,
) -> Result<()> {
    let style = Style::terminal();
    let ssh_service = SshService::new(config.clone())?;
    let confirmation = Confirmation::from(force);

    if let Some(tag_name) = tag {
        let connections = ssh_service.list_connections(Some(&tag_name), false).await?;
        if connections.is_empty() {
            println!("No connections found matching tag '{}'.", tag_name);
            return Ok(());
        }

        if confirmation == Confirmation::Ask {
            println!(
                "\n{} {} You are about to remove {} connection(s) matching tag '{}':",
                style.mark(Glyph::Ask),
                style.paint(Tone::Warn, "WARNING:"),
                connections.len(),
                tag_name
            );
            for conn in &connections {
                println!(" - {} ({}@{})", conn.name, conn.user, conn.host);
            }

            if !confirm(
                &format!("Remove all {} connection(s)?", connections.len()),
                false,
            )? {
                println!("{} Removal cancelled.", style.mark(Glyph::Bad));
                return Ok(());
            }
        }

        let ids: Vec<_> = connections.iter().map(|conn| conn.id).collect();
        let removed = ssh_service.remove_connections_by_ids(&ids).await?;
        println!(
            "{} Removed {} connection(s) matching tag '{}'.",
            style.mark(Glyph::Ok),
            removed,
            tag_name
        );
        return Ok(());
    }

    let target_str = match target {
        Some(t) => t,
        None => {
            let connections = ssh_service.list_connections(None, false).await?;
            if connections.is_empty() {
                println!("No saved connections to remove.");
                return Ok(());
            }
            println!("No target specified. Available connections:\n");
            for (i, conn) in connections.iter().enumerate() {
                let tags = if conn.tags.is_empty() {
                    String::new()
                } else {
                    format!(" [{}]", conn.tags.join(", "))
                };
                println!(
                    "  {:<3} {} ({}@{}:{}){}",
                    i + 1,
                    conn.name,
                    conn.user,
                    conn.host,
                    conn.port,
                    tags
                );
            }
            println!("\nUse `bssh remove <name>` or `bssh remove --tag <tag>`.");
            return Ok(());
        }
    };

    info!("Removing connection: {}", target_str);
    let connection =
        resolve_connection(&ssh_service, &target_str, "remove", false, &config).await?;
    remove_connection_with_confirmation(&ssh_service, &connection, confirmation, &style).await
}

async fn remove_connection_with_confirmation(
    ssh_service: &SshService,
    connection: &crate::models::Connection,
    confirmation: Confirmation,
    style: &Style,
) -> Result<()> {
    if confirmation == Confirmation::Ask {
        println!(
            "\n{} {} You are about to remove the following connection:",
            style.mark(Glyph::Ask),
            style.paint(Tone::Warn, "WARNING:")
        );
        println!("   Name: {}", connection.name);
        println!("   Host: {}:{}", connection.host, connection.port);
        println!("   User: {}", connection.user);

        if !connection.tags.is_empty() {
            println!("   Tags: {}", connection.tags.join(", "));
        }

        println!();
        if !confirm(&format!("Remove connection '{}'?", connection.name), false)? {
            println!("{} Removal cancelled.", style.mark(Glyph::Bad));
            return Ok(());
        }
    }

    if !ssh_service.remove_connection(&connection.name).await? {
        anyhow::bail!("Failed to remove connection '{}'", connection.name);
    }
    println!(
        "{} Connection '{}' removed successfully!",
        style.mark(Glyph::Ok),
        connection.name
    );

    Ok(())
}
