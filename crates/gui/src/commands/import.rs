use super::{CommandError, open_db_and_config, run_blocking};
use bayesian_ssh::models::{Connection, Source, SourceKind};
use bayesian_ssh::services::inventory::{InventoryProvider, ssh_config::SshConfigProvider};
use std::path::{Path, PathBuf};

pub(crate) fn expand_tilde_with_home(raw: &str, home: Option<&Path>) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(home) = home {
        if trimmed == "~" {
            return home.to_path_buf();
        }
        if let Some(rest) = trimmed
            .strip_prefix("~/")
            .or_else(|| trimmed.strip_prefix("~\\"))
        {
            return home.join(rest);
        }
    }
    PathBuf::from(trimmed)
}

pub(crate) fn expand_tilde_path(raw: &str) -> PathBuf {
    expand_tilde_with_home(raw, dirs::home_dir().as_deref())
}

pub(crate) fn default_ssh_config_path_with_home(home: Option<&Path>) -> Option<PathBuf> {
    home.map(|h| h.join(".ssh").join("config"))
}

pub(crate) fn resolve_ssh_config_path_with_home(
    file: Option<&str>,
    configured: Option<&Path>,
    home: Option<&Path>,
) -> Result<PathBuf, CommandError> {
    if let Some(raw) = file.map(str::trim).filter(|f| !f.is_empty()) {
        Ok(expand_tilde_with_home(raw, home))
    } else if let Some(cfg) = configured.filter(|p| !p.as_os_str().is_empty()) {
        Ok(expand_tilde_with_home(&cfg.to_string_lossy(), home))
    } else {
        default_ssh_config_path_with_home(home)
            .ok_or_else(|| "No SSH config path configured.".to_string().into())
    }
}

/// Resolve the OpenSSH config path during first-run onboarding.
///
/// Onboarding enables OpenSSH import by default; if the resolved path is the
/// standard `~/.ssh/config` and does not exist yet on this machine, return
/// `Ok(None)` so setup still completes with zero imported hosts. Explicit
/// custom paths that do not exist still error so typos are surfaced.
pub(crate) fn resolve_onboarding_import_path_with_home(
    file: Option<&str>,
    home: Option<&Path>,
) -> Result<Option<PathBuf>, CommandError> {
    let default_path = default_ssh_config_path_with_home(home);
    let resolved = resolve_ssh_config_path_with_home(file, None, home)?;
    if !resolved.exists() {
        if default_path.as_ref() == Some(&resolved) {
            return Ok(None);
        }
        return Err(format!("SSH config file not found: {}", resolved.display()).into());
    }
    Ok(Some(resolved))
}

pub(crate) fn resolve_onboarding_import_path(
    file: Option<&str>,
) -> Result<Option<PathBuf>, CommandError> {
    resolve_onboarding_import_path_with_home(file, dirs::home_dir().as_deref())
}

pub(crate) fn import_ssh_config_blocking(file: Option<String>) -> Result<usize, CommandError> {
    let (db, config) = open_db_and_config()?;
    let ssh_config_path = resolve_ssh_config_path_with_home(
        file.as_deref(),
        config.ssh_config_path.as_deref(),
        dirs::home_dir().as_deref(),
    )?;

    if !ssh_config_path.exists() {
        return Err(format!("SSH config file not found: {}", ssh_config_path.display()).into());
    }

    let source = Source::new(
        "ssh-config-import".to_string(),
        SourceKind::SshConfig,
        serde_json::json!({ "path": ssh_config_path.to_string_lossy() }),
    );
    let discovered = SshConfigProvider.fetch(&source)?;

    let mut imported_count = 0usize;
    for host in discovered {
        if db.connection(&host.name)?.is_some() {
            continue;
        }

        let mut connection = Connection {
            key_path: host.key_path,
            bastion: host.bastion,
            bastion_user: host.bastion_user,
            ..Connection::new(
                host.name,
                host.host,
                host.user.unwrap_or_else(|| config.default_user.clone()),
                host.port.unwrap_or(config.default_port),
            )
        };
        if connection.validate().is_err() {
            continue;
        }
        connection.add_tag("imported".to_string());
        db.add_connection(&connection)?;
        imported_count += 1;
    }

    Ok(imported_count)
}

#[tauri::command]
pub async fn import_ssh_config(
    file: Option<String>,
    allowed: tauri::State<'_, super::allowed_paths::AllowedPaths>,
) -> Result<usize, CommandError> {
    let validated_file = if let Some(raw) = file.filter(|f| !f.trim().is_empty()) {
        let canon = allowed.check_read_file(std::path::Path::new(&raw))?;
        Some(canon.to_string_lossy().to_string())
    } else {
        None
    };
    run_blocking(move || import_ssh_config_blocking(validated_file)).await
}

#[cfg(test)]
mod tests {
    use super::{expand_tilde_with_home, resolve_onboarding_import_path_with_home};
    use std::path::PathBuf;

    fn temp_home(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bssh-onboarding-import-test-{label}-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn expand_tilde_handles_home_prefixes_and_leaves_absolute_paths() {
        let home = PathBuf::from("/home/tester");
        assert_eq!(
            expand_tilde_with_home("~/.ssh/config", Some(&home)),
            home.join(".ssh/config")
        );
        assert_eq!(
            expand_tilde_with_home(" ~\\.ssh\\config ", Some(&home)),
            home.join(".ssh\\config")
        );
        assert_eq!(expand_tilde_with_home("~", Some(&home)), home);
        assert_eq!(
            expand_tilde_with_home("/etc/ssh/ssh_config", Some(&home)),
            PathBuf::from("/etc/ssh/ssh_config")
        );
    }

    #[test]
    fn onboarding_import_skips_missing_default_ssh_config() {
        let home = temp_home("missing-default");
        let abs_default = home.join(".ssh").join("config");
        let abs_default_str = abs_default.to_string_lossy().to_string();

        for input in [
            None,
            Some(""),
            Some("~/.ssh/config"),
            Some(abs_default_str.as_str()),
        ] {
            let resolved = resolve_onboarding_import_path_with_home(input, Some(&home))
                .expect("missing default ~/.ssh/config must not fail onboarding");
            assert_eq!(resolved, None, "input={input:?}");
        }

        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn onboarding_import_expands_existing_tilde_ssh_config() {
        let home = temp_home("existing-default");
        let ssh_dir = home.join(".ssh");
        std::fs::create_dir_all(&ssh_dir).unwrap();
        let config_path = ssh_dir.join("config");
        std::fs::write(&config_path, "Host prod\n  HostName 10.0.0.1\n").unwrap();

        let resolved = resolve_onboarding_import_path_with_home(Some("~/.ssh/config"), Some(&home))
            .expect("existing ~/.ssh/config should resolve");
        assert_eq!(resolved, Some(config_path));

        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn onboarding_import_rejects_missing_custom_path() {
        let home = temp_home("missing-custom");
        let custom = home.join("does-not-exist-ssh-config");
        let err =
            resolve_onboarding_import_path_with_home(Some(&custom.to_string_lossy()), Some(&home))
                .expect_err("explicit missing custom path should return an error");
        assert!(
            err.to_string().contains("SSH config file not found"),
            "unexpected error: {err}"
        );

        let _ = std::fs::remove_dir_all(&home);
    }
}
