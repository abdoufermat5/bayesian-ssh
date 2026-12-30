use crate::cli::parser::CredentialsCommands;
use crate::cli::utils::resolve_connection;
use crate::config::AppConfig;
use crate::models::split_bastion;
use crate::services::SshService;
use crate::services::credentials::CredentialStore;
use crate::ui::{Glyph, Style};
use anyhow::{Context, Result, bail};
use std::io::{BufRead, IsTerminal};
use zeroize::Zeroizing;

pub async fn execute(command: CredentialsCommands, config: AppConfig) -> Result<()> {
    let style = Style::terminal();
    let ssh_service = SshService::new(config.clone())?;
    let store = CredentialStore::new(&config);

    match command {
        CredentialsCommands::Set {
            target,
            bastion,
            password_stdin,
        } => {
            let connection = resolve_connection(
                &ssh_service,
                &target,
                "store a credential for",
                false,
                &config,
            )
            .await?;
            if bastion && connection.bastion.is_none() {
                bail!(
                    "connection '{}' has no bastion/jump host configured",
                    connection.name
                );
            }

            let password = if password_stdin {
                let mut line = String::new();
                let n = std::io::stdin()
                    .lock()
                    .read_line(&mut line)
                    .context("read password from stdin")?;
                if n == 0 {
                    bail!("no password provided on stdin");
                }
                while line.ends_with('\n') || line.ends_with('\r') {
                    line.pop();
                }
                if line.is_empty() {
                    bail!("password cannot be empty");
                }
                Zeroizing::new(line)
            } else {
                if !std::io::stdin().is_terminal() {
                    bail!(
                        "cannot prompt for a password without a terminal; pipe it with --password-stdin"
                    );
                }
                let prompt = if bastion {
                    let bastion_value = connection.bastion.as_deref().unwrap_or_default();
                    let (host, _) = split_bastion(bastion_value);
                    let user = connection
                        .bastion_user
                        .as_deref()
                        .unwrap_or(&connection.user);
                    format!("Bastion {user}@{host}'s password: ")
                } else {
                    format!("{}@{}'s password: ", connection.user, connection.host)
                };
                let password = Zeroizing::new(rpassword::prompt_password(prompt)?);
                if password.is_empty() {
                    bail!("password cannot be empty");
                }
                password
            };

            if bastion {
                store.set_bastion_password(&connection, password)?;
                println!(
                    "{} Stored bastion password for '{}' (bound to its current route).",
                    style.mark(Glyph::Ok),
                    connection.name
                );
            } else {
                store.set_password(&connection, password)?;
                println!(
                    "{} Stored password for '{}' (bound to its current route).",
                    style.mark(Glyph::Ok),
                    connection.name
                );
            }
        }
        CredentialsCommands::Forget { target } => {
            let connection = resolve_connection(
                &ssh_service,
                &target,
                "forget a credential for",
                false,
                &config,
            )
            .await?;
            if store.remove(connection.id)? {
                println!(
                    "{} Removed stored credential for '{}'.",
                    style.mark(Glyph::Ok),
                    connection.name
                );
            } else {
                println!("No stored credential for '{}'.", connection.name);
            }
        }
        CredentialsCommands::List => {
            let mut found = false;
            for connection in ssh_service.list_connections(None, false).await? {
                if store.has_credential(connection.id) {
                    found = true;
                    println!(
                        "{}  ({}@{}:{})",
                        connection.name, connection.user, connection.host, connection.port
                    );
                }
            }
            if !found {
                println!("No stored credentials in this environment.");
            }
        }
        CredentialsCommands::Unlock => {
            let passphrase = vault_passphrase_for_unlock()?;
            store.unlock(passphrase.as_str())?;
            println!(
                "{} Credential vault unlocked for this process.",
                style.mark(Glyph::Ok)
            );
        }
        CredentialsCommands::Lock => {
            store.lock();
            if store.is_unlocked() {
                println!(
                    "Cleared the in-process vault cache. {} is still set, so the vault remains unlocked.",
                    crate::services::credentials::CREDENTIAL_PASSPHRASE_ENV
                );
            } else {
                println!("{} Credential vault locked.", style.mark(Glyph::Ok));
            }
        }
    }
    Ok(())
}

fn vault_passphrase_for_unlock() -> Result<Zeroizing<String>> {
    if let Ok(passphrase) = std::env::var(crate::services::credentials::CREDENTIAL_PASSPHRASE_ENV)
        && !passphrase.is_empty()
    {
        return Ok(Zeroizing::new(passphrase));
    }
    if !std::io::stdin().is_terminal() {
        bail!(
            "cannot unlock the credential vault without a terminal; set {}",
            crate::services::credentials::CREDENTIAL_PASSPHRASE_ENV
        );
    }
    let passphrase = Zeroizing::new(rpassword::prompt_password("Credential vault passphrase: ")?);
    if passphrase.is_empty() {
        bail!("credential vault passphrase cannot be empty");
    }
    Ok(passphrase)
}

pub fn askpass(prompt: &str, config: AppConfig) -> Result<()> {
    crate::services::credentials::askpass(config, prompt)
}
