//! Full connection CRUD, duplication, Bayesian rank explanations, password vault
//! operations, JSON export, SQLite backup, and workspace deletion.

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::database::Database;
use bayesian_ssh::models::Connection;
use chrono::Utc;
use uuid::Uuid;

use super::connections::normalize_user;
use super::topology::connection_to_fleet_item;
use super::{AppCore, ConnectionInput, FleetItem};
use crate::credentials_live;
use crate::events::PqcBadge;

impl AppCore {
    pub fn get_connection(&self, id: Uuid) -> Option<Connection> {
        self.open_active_db()
            .ok()
            .and_then(|db| db.connection(&id.to_string()).ok().flatten())
    }

    pub fn create_connection_full(&mut self, input: ConnectionInput) -> Result<FleetItem> {
        let db = self.open_active_db()?;
        let conn = create_connection_in_db(&db, input)?;
        self.reload_from_db();
        self.refresh_workspaces();
        Ok(self
            .fleet
            .iter()
            .find(|item| item.id == conn.id)
            .cloned()
            .unwrap_or_else(|| connection_to_fleet_item(&conn, None)))
    }

    pub fn update_connection_full(
        &mut self,
        id: Uuid,
        input: ConnectionInput,
    ) -> Result<FleetItem> {
        let db = self.open_active_db()?;
        let conn = update_connection_in_db(&db, id, input)?;
        self.reload_from_db();
        self.refresh_workspaces();
        Ok(self
            .fleet
            .iter()
            .find(|item| item.id == conn.id)
            .cloned()
            .unwrap_or_else(|| connection_to_fleet_item(&conn, None)))
    }

    pub fn duplicate_connection(&mut self, id: Uuid) -> Result<FleetItem> {
        let db = self.open_active_db()?;
        let dup = duplicate_connection_in_db(&db, id)?;
        self.reload_from_db();
        self.refresh_workspaces();
        Ok(self
            .fleet
            .iter()
            .find(|item| item.id == dup.id)
            .cloned()
            .unwrap_or_else(|| connection_to_fleet_item(&dup, None)))
    }

    /// Returns a concise human-readable Bayesian rank explanation for toast display.
    pub fn explain_host_rank(&self, id: Uuid) -> String {
        let Some(item) = self.fleet.iter().find(|f| f.id == id) else {
            return "Host not found in active workspace".to_string();
        };

        let prediction = self
            .bayesian
            .top_predictions(self.fleet.len().max(16))
            .into_iter()
            .find(|p| p.host_name == item.name);
        let usage_str = match prediction {
            Some(pred) => format!(
                "{:.0}% posterior ({})",
                pred.confidence * 100.0,
                pred.reason
            ),
            None => "baseline prior (no recent sessions)".to_string(),
        };

        let recency_str = match self.get_connection(id).and_then(|c| c.last_used) {
            Some(ts) => format!("last used {}", ts.format("%Y-%m-%d %H:%M UTC")),
            None => "never connected".to_string(),
        };

        let pqc_str = match &item.pqc {
            PqcBadge::PostQuantum { algorithm } => format!("PQ ({algorithm})"),
            PqcBadge::Classical { algorithm } => format!("Classical ({algorithm})"),
            PqcBadge::Unknown => "PQC unprobed".to_string(),
        };

        let tags_str = if item.tags.is_empty() {
            "untagged".to_string()
        } else {
            format!("tags: {}", item.tags.join(", "))
        };

        format!(
            "{} [{}]: {} · {} · {} · {}",
            item.name, self.active_workspace, usage_str, recency_str, pqc_str, tags_str
        )
    }

    pub fn refresh_vault_status(&mut self) {
        let ids: Vec<Uuid> = self.fleet.iter().map(|f| f.id).collect();
        match AppConfig::load(Some(self.active_workspace.clone())) {
            Ok(config) => {
                self.vault_status = credentials_live::vault_status(&config, &ids);
            }
            Err(err) => {
                self.vault_status.last_error = Some(err.to_string());
            }
        }
    }

    pub fn unlock_credential_vault(&mut self, passphrase: &str) -> Result<()> {
        let config = AppConfig::load(Some(self.active_workspace.clone()))
            .context("failed to load bssh config")?;
        credentials_live::unlock_vault(&config, passphrase)?;
        self.refresh_vault_status();
        Ok(())
    }

    pub fn lock_credential_vault(&mut self) {
        if let Ok(config) = AppConfig::load(Some(self.active_workspace.clone())) {
            credentials_live::lock_vault(&config);
        }
        self.refresh_vault_status();
    }

    pub fn set_host_password(
        &mut self,
        host_id: Uuid,
        password: &str,
        is_bastion: bool,
    ) -> Result<()> {
        let config = AppConfig::load(Some(self.active_workspace.clone()))
            .context("failed to load bssh config")?;
        let db = Database::new(&config).context("failed to open bssh SQLite database")?;
        let conn = db
            .connection(&host_id.to_string())?
            .ok_or_else(|| anyhow!("connection {host_id} not found"))?;
        credentials_live::set_connection_password(&config, &conn, password, is_bastion)?;
        self.refresh_vault_status();
        Ok(())
    }

    pub fn forget_host_password(&mut self, host_id: Uuid) -> Result<bool> {
        let config = AppConfig::load(Some(self.active_workspace.clone()))
            .context("failed to load bssh config")?;
        let removed = credentials_live::forget_connection_password(&config, host_id)?;
        self.refresh_vault_status();
        Ok(removed)
    }

    /// Exports saved connections (excluding credentials) to a `0600` JSON file under
    /// `<config_dir>/bayesian-ssh/exports/connections-<timestamp>.json`.
    pub fn export_connections_json_file(&self) -> Result<PathBuf> {
        let db = self.open_active_db()?;
        let connections = db.list_connections(None, false)?;
        let exports_dir = bssh_config_root()?.join("exports");
        ensure_private_dir(&exports_dir)?;

        let stamp = Utc::now().format("%Y%m%d-%H%M%S");
        let (path, mut file) =
            create_private_file(&exports_dir, &format!("connections-{stamp}"), "json")?;
        let payload =
            serde_json::to_vec_pretty(&connections).context("failed to serialize connections")?;
        if let Err(err) = file.write_all(&payload).and_then(|()| file.sync_all()) {
            let _ = fs::remove_file(&path);
            return Err(err)
                .with_context(|| format!("failed to write export file {}", path.display()));
        }
        Ok(path)
    }

    /// Creates a consistent `0600` SQLite backup of the active workspace database under
    /// `<config_dir>/bayesian-ssh/backups/<workspace>-<timestamp>.db`.
    pub fn backup_database_file(&self) -> Result<PathBuf> {
        let config = AppConfig::load(Some(self.active_workspace.clone()))
            .context("failed to load bssh config")?;
        if !config.database_path.exists() {
            bail!(
                "database file does not exist at {}",
                config.database_path.display()
            );
        }
        let backups_dir = bssh_config_root()?.join("backups");
        ensure_private_dir(&backups_dir)?;

        let stamp = Utc::now().format("%Y%m%d-%H%M%S");
        let stem = format!("{}-{stamp}", self.active_workspace);
        let (path, file) = create_private_file(&backups_dir, &stem, "db")?;
        drop(file);

        let result = Database::new(&config)
            .context("failed to open database for backup")
            .and_then(|db| db.vacuum_into(&path).context("SQLite VACUUM INTO failed"));
        if let Err(err) = result {
            let _ = fs::remove_file(&path);
            return Err(err);
        }
        #[cfg(unix)]
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        Ok(path)
    }

    /// Deletes an inactive, non-default workspace environment directory and refreshes the list.
    pub fn delete_workspace(&mut self, name: &str) -> Result<()> {
        let trimmed = name.trim();
        if trimmed == "default" {
            bail!("cannot delete the default workspace");
        }
        if trimmed == self.active_workspace {
            bail!("cannot delete the currently active workspace");
        }
        AppConfig::validate_env_name(trimmed)?;

        let env_dir = bssh_config_root()?.join("environments").join(trimmed);
        let meta = fs::symlink_metadata(&env_dir)
            .with_context(|| format!("workspace '{trimmed}' not found"))?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            bail!("refusing to delete non-directory workspace path '{trimmed}'");
        }
        fs::remove_dir_all(&env_dir).with_context(|| {
            format!("failed to delete workspace directory {}", env_dir.display())
        })?;
        self.refresh_workspaces();
        Ok(())
    }
}

pub(super) fn create_connection_in_db(db: &Database, input: ConnectionInput) -> Result<Connection> {
    let name = input.name.trim().to_string();
    let host = input.host.trim().to_string();
    if name.is_empty() {
        bail!("connection name cannot be empty");
    }
    if host.is_empty() {
        bail!("connection host cannot be empty");
    }
    let user = normalize_user(&input.user);
    let port = if input.port == 0 { 22 } else { input.port };

    let mut conn = Connection::new(name, host, user, port);
    apply_optional_fields(&mut conn, input);
    db.add_connection(&conn)?;
    Ok(conn)
}

pub(super) fn update_connection_in_db(
    db: &Database,
    id: Uuid,
    input: ConnectionInput,
) -> Result<Connection> {
    let name = input.name.trim().to_string();
    let host = input.host.trim().to_string();
    if name.is_empty() {
        bail!("connection name cannot be empty");
    }
    if host.is_empty() {
        bail!("connection host cannot be empty");
    }
    let mut conn = db
        .connection(&id.to_string())?
        .ok_or_else(|| anyhow!("connection {id} not found"))?;
    conn.name = name;
    conn.host = host;
    conn.user = normalize_user(&input.user);
    conn.port = if input.port == 0 { 22 } else { input.port };
    apply_optional_fields(&mut conn, input);
    db.update_connection(&conn)?;
    Ok(conn)
}

pub(super) fn duplicate_connection_in_db(db: &Database, id: Uuid) -> Result<Connection> {
    let orig = db
        .connection(&id.to_string())?
        .ok_or_else(|| anyhow!("connection {id} not found"))?;
    let existing: HashSet<String> = db
        .list_connections(None, false)?
        .into_iter()
        .map(|c| c.name.to_ascii_lowercase())
        .collect();

    let base = format!("{}-copy", orig.name);
    let mut candidate = base.clone();
    let mut suffix = 2u32;
    while existing.contains(&candidate.to_ascii_lowercase()) {
        candidate = format!("{base}-{suffix}");
        suffix = suffix.saturating_add(1);
    }

    let mut dup = orig;
    dup.id = Uuid::new_v4();
    dup.name = candidate;
    dup.created_at = Utc::now();
    dup.last_used = None;
    dup.aliases.clear();
    dup.source_id = None;
    dup.external_id = None;
    dup.stale_since = None;
    dup.pending_change = None;
    db.add_connection(&dup)?;
    Ok(dup)
}

fn apply_optional_fields(conn: &mut Connection, input: ConnectionInput) {
    conn.key_path = clean_opt(input.key_path);
    conn.bastion = clean_opt(input.bastion);
    conn.bastion_user = clean_opt(input.bastion_user);
    conn.tags = input
        .tags
        .into_iter()
        .filter_map(|t| Connection::normalize_tag(&t))
        .collect();
    conn.forward_agent = input.forward_agent;
    conn.use_kerberos = input.use_kerberos;
}

fn clean_opt(raw: Option<String>) -> Option<String> {
    raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn bssh_config_root() -> Result<PathBuf> {
    dirs::config_dir()
        .map(|d| d.join("bayesian-ssh"))
        .ok_or_else(|| anyhow!("unable to resolve configuration directory"))
}

fn ensure_private_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir)
        .with_context(|| format!("failed to create directory {}", dir.display()))?;
    #[cfg(unix)]
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    Ok(())
}

fn create_private_file(dir: &Path, stem: &str, ext: &str) -> Result<(PathBuf, File)> {
    let primary = dir.join(format!("{stem}.{ext}"));
    match open_private_new(&primary) {
        Ok(file) => Ok((primary, file)),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            let short = Uuid::new_v4().simple().to_string();
            let fallback = dir.join(format!("{stem}-{}.{ext}", &short[..8]));
            let file = open_private_new(&fallback)
                .with_context(|| format!("failed to create file {}", fallback.display()))?;
            Ok((fallback, file))
        }
        Err(err) => {
            Err(err).with_context(|| format!("failed to create file {}", primary.display()))
        }
    }
}

fn open_private_new(path: &Path) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let file = opts.open(path)?;
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(file)
}
