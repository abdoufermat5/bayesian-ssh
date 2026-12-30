//! Alias command implementation - manage connection aliases

use crate::cli::utils::resolve_connection;
use crate::config::AppConfig;
use crate::database::Database;
use crate::services::SshService;
use crate::ui::{Glyph, Style};
use anyhow::{Result, bail};

/// Execute the alias command
pub async fn execute(action: AliasAction, config: AppConfig) -> Result<()> {
    // One database connection for the lookups, the target resolution and the write.
    let ssh_service = SshService::new(config.clone())?;

    match action {
        AliasAction::Add { alias, target } => {
            add_alias(&ssh_service, &alias, &target, &config).await?;
        }
        AliasAction::Remove { alias } => {
            remove_alias(ssh_service.database(), &alias)?;
        }
        AliasAction::List { target } => {
            list_aliases(&ssh_service, target.as_deref(), &config).await?;
        }
    }

    Ok(())
}

#[derive(Debug, Clone)]
pub enum AliasAction {
    Add { alias: String, target: String },
    Remove { alias: String },
    List { target: Option<String> },
}

async fn add_alias(
    ssh_service: &SshService,
    alias: &str,
    target: &str,
    config: &AppConfig,
) -> Result<()> {
    let db = ssh_service.database();
    // Check if alias already exists
    if let Some(existing) = db.connection_by_alias(alias)? {
        bail!(
            "Alias '{}' already exists and points to '{}'",
            alias,
            existing.name
        );
    }

    // Check if alias conflicts with an existing connection name
    if db.connection(alias)?.is_some() {
        bail!(
            "Cannot create alias '{}' - a connection with that name already exists",
            alias
        );
    }

    // Find the target connection
    let connection = resolve_connection(ssh_service, target, "alias", true, config).await?;

    // Add the alias
    db.add_alias(alias, &connection.id.to_string())?;

    let style = Style::terminal();
    println!(
        "{} Added alias '{}' {} '{}'",
        style.mark(Glyph::Ok),
        alias,
        style.glyph(Glyph::Arrow),
        connection.name
    );
    println!("   You can now use: bssh connect {}", alias);

    Ok(())
}

fn remove_alias(db: &Database, alias: &str) -> Result<()> {
    if !db.remove_alias(alias)? {
        bail!("Alias '{}' not found", alias);
    }
    let style = Style::terminal();
    println!("{} Removed alias '{}'", style.mark(Glyph::Ok), alias);
    Ok(())
}

async fn list_aliases(
    ssh_service: &SshService,
    target: Option<&str>,
    config: &AppConfig,
) -> Result<()> {
    let db = ssh_service.database();
    if let Some(target_name) = target {
        // List aliases for a specific connection
        let connection =
            resolve_connection(ssh_service, target_name, "show aliases for", true, config).await?;

        let aliases = db.aliases_for_connection(&connection.id.to_string())?;

        if aliases.is_empty() {
            println!("📝 No aliases for connection '{}'", connection.name);
            println!(
                "   Use 'bssh alias add <alias> {}' to create one",
                connection.name
            );
        } else {
            println!("📝 Aliases for '{}':", connection.name);
            for alias in &aliases {
                println!("   • {}", alias);
            }
        }
    } else {
        // List all aliases (list_connections already batch-loads aliases)
        let connections = db.list_connections(None, false)?;
        let mut found_any = false;

        println!("📝 All Connection Aliases\n");

        for conn in connections {
            if !conn.aliases.is_empty() {
                found_any = true;
                println!("  {} ({})", conn.name, conn.host);
                for alias in &conn.aliases {
                    println!("    └─ {}", alias);
                }
                println!();
            }
        }

        if !found_any {
            println!("  No aliases defined yet.");
            println!("\n  Use 'bssh alias add <alias> <connection>' to create aliases.");
        }
    }

    Ok(())
}
