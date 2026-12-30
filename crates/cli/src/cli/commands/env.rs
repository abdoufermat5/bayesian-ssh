use crate::cli::EnvCommands;
use crate::config::AppConfig;
use crate::ui::{Glyph, Style};
use anyhow::{Context, Result};
use std::path::PathBuf;
use tracing::info;

pub async fn execute(command: EnvCommands) -> Result<()> {
    match command {
        EnvCommands::List => list_environments()?,
        // Names are joined onto the environments dir (and `remove` runs
        // remove_dir_all on the result), so reject traversal/absolute paths.
        EnvCommands::Use { name } => {
            AppConfig::validate_env_name(&name)?;
            use_environment(&name)?
        }
        EnvCommands::Create { name } => {
            AppConfig::validate_env_name(&name)?;
            create_environment(&name)?
        }
        EnvCommands::Remove { name } => {
            AppConfig::validate_env_name(&name)?;
            remove_environment(&name)?
        }
    }
    Ok(())
}

fn environments_dir() -> Result<PathBuf> {
    let base = dirs::config_dir()
        .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
        .ok_or_else(|| anyhow::anyhow!("cannot determine user config directory"))?;
    Ok(base.join("bayesian-ssh").join("environments"))
}

/// Return sorted environment names from `~/.config/bayesian-ssh/environments`.
pub(crate) fn list_environment_names() -> Vec<String> {
    let Ok(envs_dir) = environments_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&envs_dir) else {
        return Vec::new();
    };
    let mut envs: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_owned))
        .collect();
    envs.sort();
    envs
}

fn list_environments() -> Result<()> {
    let envs_dir = environments_dir()?;
    if !envs_dir.exists() {
        println!("No environments found.");
        return Ok(());
    }

    let active_env = AppConfig::active_env();
    let mut envs = Vec::new();

    for entry in std::fs::read_dir(&envs_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir()
            && let Some(name) = path.file_name().and_then(|n| n.to_str())
        {
            envs.push(name.to_string());
        }
    }

    envs.sort();

    println!("Environments:");
    for env in envs {
        if env == active_env {
            println!("  * {} (active)", env);
        } else {
            println!("    {}", env);
        }
    }

    Ok(())
}

fn use_environment(name: &str) -> Result<()> {
    let env_dir = environments_dir()?.join(name);
    if !env_dir.exists() {
        anyhow::bail!(
            "Environment '{}' does not exist. Use `bssh env create {}` to create it.",
            name,
            name
        );
    }

    AppConfig::set_active_env(name)?;
    let style = Style::terminal();
    println!("{} Now using environment '{}'", style.mark(Glyph::Ok), name);
    Ok(())
}

fn create_environment(name: &str) -> Result<()> {
    let env_dir = environments_dir()?.join(name);
    if env_dir.exists() {
        anyhow::bail!("Environment '{}' already exists.", name);
    }

    std::fs::create_dir_all(&env_dir)?;

    // Create default config for this environment
    let config = AppConfig::default_for_env(name);
    config.save()?;

    let style = Style::terminal();
    println!(
        "{} Created new environment '{}'",
        style.mark(Glyph::Ok),
        name
    );
    println!("To start using it, run: bssh env use {}", name);
    Ok(())
}

fn remove_environment(name: &str) -> Result<()> {
    let active_env = AppConfig::active_env();
    if name == active_env {
        anyhow::bail!(
            "Cannot remove the currently active environment '{}'. Change environment first.",
            name
        );
    }

    if name == "default" {
        anyhow::bail!("Cannot remove the built-in 'default' environment.");
    }

    let env_dir = environments_dir()?.join(name);
    if !env_dir.exists() {
        anyhow::bail!("Environment '{}' does not exist.", name);
    }

    std::fs::remove_dir_all(&env_dir).context("Failed to securely delete environment directory")?;

    let style = Style::terminal();
    println!("{} Removed environment '{}'", style.mark(Glyph::Ok), name);
    info!("Removed environment {}", name);
    Ok(())
}
