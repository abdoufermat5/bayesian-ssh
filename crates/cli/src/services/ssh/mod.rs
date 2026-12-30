use crate::config::AppConfig;
use crate::database::Database;
use crate::models::Connection;
use anyhow::Result;
use tracing::{info, warn};

mod connect;
mod overrides;

pub struct SshService {
    pub(super) config: AppConfig,
    pub(super) database: Database,
}

/// Command-line overrides applied on top of a stored connection, or a direct
/// connect when no connection matches the target.
#[derive(Debug, Default, Clone)]
pub struct ConnectOverrides {
    pub user: Option<String>,
    pub port: Option<u16>,
    pub kerberos: Option<bool>,
    pub bastion: Option<String>,
    pub no_bastion: bool,
    pub bastion_user: Option<String>,
    pub key: Option<String>,
    pub record: Option<bool>,
}

/// A connection to save with `bssh add`: required name and host, plus the
/// same optional overrides `connect` takes. Unset fields fall back to the
/// config defaults.
#[derive(Debug, Default, Clone)]
pub struct NewConnection {
    pub name: String,
    pub host: String,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub kerberos: Option<bool>,
    pub bastion: Option<String>,
    pub no_bastion: bool,
    pub bastion_user: Option<String>,
    pub key: Option<String>,
    pub tags: Vec<String>,
    pub forward_agent: bool,
}

impl SshService {
    pub fn new(config: AppConfig) -> Result<Self> {
        let database = Database::new(&config)?;
        Ok(SshService { config, database })
    }

    pub async fn add_connection(&self, new: NewConnection) -> Result<()> {
        let conn = self.build_connection(new);
        self.database.add_connection(&conn)?;
        info!("Connection '{}' added successfully", conn.name);
        Ok(())
    }

    /// Add many connections in one transaction. Names that already exist are
    /// skipped (re-importing is idempotent); invalid ones are reported, not fatal.
    pub fn add_connections(
        &self,
        new: Vec<NewConnection>,
    ) -> Result<crate::database::BatchInsertResult> {
        let conns: Vec<Connection> = new.into_iter().map(|n| self.build_connection(n)).collect();
        self.database.add_connections_batch(&conns)
    }

    /// A new connection with the configured defaults (user, port, bastion, Kerberos).
    fn build_connection(&self, new: NewConnection) -> Connection {
        let NewConnection {
            name,
            host,
            user,
            port,
            kerberos,
            bastion,
            no_bastion,
            bastion_user,
            key,
            tags,
            forward_agent,
        } = new;
        // Determine bastion configuration
        let final_bastion = if no_bastion {
            None // Force no bastion
        } else {
            bastion.or_else(|| self.config.default_bastion.clone())
        };

        let final_bastion_user = if no_bastion {
            None // Force no bastion user
        } else {
            bastion_user.or_else(|| self.config.default_bastion_user.clone())
        };

        // Determine Kerberos setting: disable by default for direct connections
        let final_kerberos = if let Some(k) = kerberos {
            k // Use explicitly provided value
        } else if final_bastion.is_some() {
            self.config.use_kerberos_by_default // Use default for bastion connections
        } else {
            false // Disable for direct connections
        };

        let connection = Connection {
            bastion: final_bastion,
            bastion_user: final_bastion_user,
            use_kerberos: final_kerberos,
            key_path: key,
            ..Connection::new(
                name,
                host,
                user.unwrap_or_else(|| self.config.default_user.clone()),
                port.unwrap_or(self.config.default_port),
            )
        };

        // Add tags
        let mut conn = connection;
        conn.forward_agent = forward_agent;
        for tag in tags {
            conn.add_tag(tag);
        }
        conn
    }

    pub async fn list_connections(
        &self,
        tag_filter: Option<&str>,
        recent_only: bool,
    ) -> Result<Vec<Connection>> {
        self.database.list_connections(tag_filter, recent_only)
    }

    pub async fn remove_connection(&self, target: &str) -> Result<bool> {
        let existing = self.database.connection(target)?;
        let removed = self.database.remove_connection(target)?;
        if removed && let Some(connection) = existing {
            self.remove_stored_credential(connection.id);
        }
        Ok(removed)
    }

    pub async fn remove_connections_by_ids(&self, ids: &[uuid::Uuid]) -> Result<usize> {
        let removed = self.database.remove_connections_by_ids(ids)?;
        if removed > 0 {
            let store = crate::services::credentials::CredentialStore::new(&self.config);
            for &id in ids {
                if let Err(e) = store.remove(id) {
                    warn!("Failed to remove stored credential for connection {id}: {e}");
                }
            }
        }
        Ok(removed)
    }

    fn remove_stored_credential(&self, id: uuid::Uuid) {
        let store = crate::services::credentials::CredentialStore::new(&self.config);
        if let Err(e) = store.remove(id) {
            warn!("Failed to remove stored credential for connection {id}: {e}");
        }
    }

    pub async fn connection(&self, target: &str) -> Result<Option<Connection>> {
        self.database.connection(target)
    }

    /// The database this service opened (for the small admin operations that
    /// do not need a full service round-trip, like clearing a pending change).
    pub fn database(&self) -> &crate::database::Database {
        &self.database
    }

    pub async fn update_connection(&self, mut connection: Connection) -> Result<()> {
        let previous = self.database.connection(&connection.id.to_string())?;
        let route_changed = previous
            .as_ref()
            .map(|old| {
                crate::models::RouteValues::of(old) != crate::models::RouteValues::of(&connection)
            })
            .unwrap_or(false);
        connection.update_last_used();
        self.database.update_connection(&connection)?;
        if route_changed {
            self.remove_stored_credential(connection.id);
        }
        Ok(())
    }

    pub async fn stats(&self) -> Result<crate::models::ConnectionStats> {
        self.database.stats()
    }

    pub async fn fuzzy_search(&self, query: &str, limit: usize) -> Result<Vec<Connection>> {
        self.database.fuzzy_search_connections(query, limit)
    }

    // Search with configurable mode (bayesian or fuzzy)
    pub async fn search(&self, query: &str, limit: usize, mode: &str) -> Result<Vec<Connection>> {
        let ctx = if self.config.prediction.enabled {
            Some(crate::database::RankContext::current(
                &self.database,
                &self.config,
            ))
        } else {
            None
        };
        self.database
            .search_connections_ctx(query, limit, mode, ctx.as_ref())
    }

    pub async fn recent_connections(&self, limit: usize) -> Result<Vec<Connection>> {
        self.database
            .list_connections(None, true)
            .map(|mut connections| {
                connections.truncate(limit);
                connections
            })
    }
}

#[cfg(test)]
mod tests;
