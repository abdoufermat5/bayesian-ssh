use super::history::reset_stale_session_sweep;
use super::{CommandError, EnvInfo, bayesian_config_root, invalidate_config_cache, run_blocking};
use bayesian_ssh::config::AppConfig;

#[tauri::command]
pub async fn get_active_env() -> Result<String, CommandError> {
    run_blocking(|| Ok(AppConfig::active_env())).await
}

pub(crate) fn set_active_env_blocking(name: String) -> Result<(), CommandError> {
    AppConfig::validate_env_name(&name)?;
    let envs_dir = bayesian_config_root().join("environments");

    let env_dir = envs_dir.join(&name);
    if !env_dir.exists() && name != "default" {
        return Err(format!("Environment '{}' does not exist.", name).into());
    }

    AppConfig::set_active_env(&name).map_err(CommandError::from)?;
    reset_stale_session_sweep();
    invalidate_config_cache();
    Ok(())
}

#[tauri::command]
pub async fn set_active_env(
    name: String,
    teams: tauri::State<'_, super::teams::TeamsState>,
) -> Result<(), CommandError> {
    run_blocking(move || set_active_env_blocking(name)).await?;
    teams.clear();
    Ok(())
}

pub(crate) fn list_environments_blocking() -> Result<Vec<EnvInfo>, CommandError> {
    let envs_dir = bayesian_config_root().join("environments");

    let active_env = AppConfig::active_env();
    let mut envs = vec![EnvInfo {
        name: "default".to_string(),
        is_active: active_env == "default",
    }];

    if envs_dir.exists()
        && let Ok(entries) = std::fs::read_dir(&envs_dir)
    {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir()
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
            {
                let name_str = name.to_string();
                if name_str != "default" {
                    envs.push(EnvInfo {
                        name: name_str.clone(),
                        is_active: name_str == active_env,
                    });
                }
            }
        }
    }

    envs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(envs)
}

#[tauri::command]
pub async fn list_environments() -> Result<Vec<EnvInfo>, CommandError> {
    run_blocking(list_environments_blocking).await
}

pub(crate) fn create_environment_blocking(name: String) -> Result<(), CommandError> {
    AppConfig::validate_env_name(&name)?;
    let envs_dir = bayesian_config_root().join("environments");

    let env_dir = envs_dir.join(&name);
    if env_dir.exists() {
        return Err(format!("Environment '{}' already exists.", name).into());
    }

    std::fs::create_dir_all(&env_dir)?;

    let config = AppConfig::default_for_env(&name);
    config.save()?;

    Ok(())
}

#[tauri::command]
pub async fn create_environment(name: String) -> Result<(), CommandError> {
    run_blocking(move || create_environment_blocking(name)).await
}

#[tauri::command]
pub async fn remove_environment(name: String) -> Result<(), CommandError> {
    run_blocking(move || {
        // Must run before `name` is joined onto the environments dir: a name like
        // "../.." would otherwise make remove_dir_all delete outside of it.
        AppConfig::validate_env_name(&name)?;
        let active_env = AppConfig::active_env();
        if name == active_env {
            return Err("Cannot remove the currently active environment.".into());
        }
        if name == "default" {
            return Err("Cannot remove the built-in 'default' environment.".into());
        }

        let envs_dir = bayesian_config_root().join("environments");

        let env_dir = envs_dir.join(&name);
        if !env_dir.exists() {
            return Err(format!("Environment '{}' does not exist.", name).into());
        }

        std::fs::remove_dir_all(&env_dir)?;
        Ok(())
    })
    .await
}
