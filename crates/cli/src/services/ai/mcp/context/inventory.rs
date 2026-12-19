//! Where the inventory comes from, and which hosts a run may see.

use crate::config::AppConfig;
use crate::database::Database;
use crate::models::Connection;
use crate::services::ai::policy::TagTrust;
use crate::services::ai::types::Policy;
use anyhow::Result;
use async_trait::async_trait;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Shared host snapshot. Cloning is cheap; callers that need owned rows clone
/// only the connections they keep.
pub type HostSnapshot = Arc<[Connection]>;

/// Where the inventory comes from (the bssh database). A trait so tests use a fixed list.
#[async_trait]
pub trait HostSource: Send + Sync {
    async fn list(&self) -> Result<HostSnapshot>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    #[cfg(unix)]
    dev_ino: (u64, u64),
    #[cfg(not(unix))]
    present: bool,
}

fn file_identity(path: &Path) -> Option<FileIdentity> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(FileIdentity {
            dev_ino: (meta.dev(), meta.ino()),
        })
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        Some(FileIdentity { present: true })
    }
}

fn data_version(db: &Database) -> Result<i64> {
    Ok(db.conn.query_row("PRAGMA data_version", [], |r| r.get(0))?)
}

struct CachedDb {
    db: Database,
    file_id: Option<FileIdentity>,
    data_version: i64,
    snapshot: HostSnapshot,
}

/// The real inventory, keeping one SQLite handle open and reusing a snapshot
/// validated by SQLite's `PRAGMA data_version` and file identity.
pub struct DbHosts {
    config: AppConfig,
    cache: Mutex<Option<CachedDb>>,
    #[cfg(test)]
    opens: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    queries: std::sync::atomic::AtomicUsize,
}

impl DbHosts {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            config: config.clone(),
            cache: Mutex::new(None),
            #[cfg(test)]
            opens: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            queries: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn list_sync(&self) -> Result<HostSnapshot> {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let current_id = file_identity(&self.config.database_path);
        let need_reopen = match guard.as_ref() {
            Some(cached) => cached.file_id != current_id,
            None => true,
        };
        if need_reopen {
            #[cfg(test)]
            self.opens
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let db = Database::new(&self.config)?;
            let file_id = file_identity(&self.config.database_path);
            let ver = data_version(&db)?;
            #[cfg(test)]
            self.queries
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let snapshot: HostSnapshot = db.list_connections(None, false)?.into();
            *guard = Some(CachedDb {
                db,
                file_id,
                data_version: ver,
                snapshot: Arc::clone(&snapshot),
            });
            return Ok(snapshot);
        }

        let cached = guard.as_mut().expect("checked above");
        let ver = data_version(&cached.db)?;
        if ver != cached.data_version {
            #[cfg(test)]
            self.queries
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            cached.snapshot = cached.db.list_connections(None, false)?.into();
            cached.data_version = ver;
        }
        Ok(Arc::clone(&cached.snapshot))
    }
}

#[async_trait]
impl HostSource for DbHosts {
    async fn list(&self) -> Result<HostSnapshot> {
        // Plain sync database read (Database is not Sync, so keep the guard out of awaits).
        self.list_sync()
    }
}

/// Fixed inventory (tests, gateway previews).
pub struct StaticHosts(pub Vec<Connection>);

#[async_trait]
impl HostSource for StaticHosts {
    async fn list(&self) -> Result<HostSnapshot> {
        Ok(self.0.clone().into())
    }
}

/// Visibility check: policy, connection, and whether that connection's tags may relax the
/// policy (`ai.trusted_tag_sources`). Most implementations are [`crate::services::ai::policy::host_in_scope`].
pub type ScopeFn = Arc<dyn Fn(&Policy, &Connection, TagTrust) -> bool + Send + Sync>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[tokio::test]
    async fn db_hosts_reuses_connection_and_refreshes_on_external_writes() {
        let dir = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: dir.path().join("inv.db"),
            ..Default::default()
        };
        let writer = Database::new(&config).unwrap();
        let c1 = Connection::new("web-1".into(), "10.0.0.1".into(), "ops".into(), 22);
        writer.add_connection(&c1).unwrap();

        let hosts = DbHosts::new(&config);
        let first = hosts.list().await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].name, "web-1");
        assert_eq!(hosts.opens.load(Ordering::Relaxed), 1);
        assert_eq!(hosts.queries.load(Ordering::Relaxed), 1);

        // Repeated reads reuse both the open DB and cached snapshot.
        let second = hosts.list().await.unwrap();
        assert_eq!(second.len(), 1);
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(hosts.opens.load(Ordering::Relaxed), 1);
        assert_eq!(hosts.queries.load(Ordering::Relaxed), 1);

        // External write bumps SQLite data_version: refreshes without reopening Database::new!
        let c2 = Connection::new("web-2".into(), "10.0.0.2".into(), "ops".into(), 22);
        writer.add_connection(&c2).unwrap();

        let third = hosts.list().await.unwrap();
        assert_eq!(third.len(), 2);
        assert_eq!(hosts.opens.load(Ordering::Relaxed), 1);
        assert_eq!(hosts.queries.load(Ordering::Relaxed), 2);
    }
}
