//! Cached Teams audit-event forwarding so `LocalAudit::record` does not reopen
//! SQLite (`Database::new`) on every single `AiEvent`.

use super::teams::{PENDING_SCHEMA, agent_context, kind_of, run_id_of};
use super::types::AiEvent;
use crate::config::AppConfig;
use crate::database::Database;
use crate::services::teams::session::{self, Identity, kind_str, team_of_connection};
use anyhow::Result;
use bssh_teams_proto::api::{AuditActor, MemberKind};
use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use uuid::Uuid;

/// Re-check Teams identity at least this often even if file stamps appear unchanged.
const IDENTITY_TTL: Duration = Duration::from_secs(30);

/// Bound cache size so temporary test databases do not accumulate.
const MAX_CACHED_PATHS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    mtime: Option<SystemTime>,
    len: u64,
    #[cfg(unix)]
    dev_ino: (u64, u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DbStamp {
    db: FileStamp,
    wal: Option<FileStamp>,
    change_counter: Option<u32>,
}

impl DbStamp {
    fn same_inode(&self, other: &Self) -> bool {
        #[cfg(unix)]
        {
            self.db.dev_ino == other.db.dev_ino
        }
        #[cfg(not(unix))]
        {
            let _ = other;
            true
        }
    }
}

enum ForwarderState {
    /// Teams is not configured in this database; no SQLite connection is held open.
    Disabled { stamp: DbStamp, checked_at: Instant },
    /// Teams is active; keep the SQLite connection open and schema ready.
    Active {
        db: Box<Database>,
        stamp: DbStamp,
        identity: Identity,
        checked_at: Instant,
        schema_ready: bool,
    },
}

struct AgentDbEntry {
    db: Database,
    stamp: DbStamp,
    schema_ready: bool,
    last_used: Instant,
}

#[derive(Default)]
struct ForwardCache {
    local: HashMap<PathBuf, ForwarderState>,
    agent: HashMap<PathBuf, AgentDbEntry>,
}

static FORWARD_CACHE: OnceLock<Mutex<ForwardCache>> = OnceLock::new();

#[cfg(test)]
static DB_OPEN_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn cache() -> &'static Mutex<ForwardCache> {
    FORWARD_CACHE.get_or_init(|| Mutex::new(ForwardCache::default()))
}

fn open_db(config: &AppConfig) -> Result<Database> {
    #[cfg(test)]
    DB_OPEN_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Database::new(config)
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let dev_ino = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    };
    Some(FileStamp {
        mtime: meta.modified().ok(),
        len: meta.len(),
        #[cfg(unix)]
        dev_ino,
    })
}

fn sqlite_change_counter(path: &Path) -> Option<u32> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; 4];
    f.seek(SeekFrom::Start(24)).ok()?;
    f.read_exact(&mut buf).ok()?;
    Some(u32::from_be_bytes(buf))
}

fn wal_path(db_path: &Path) -> PathBuf {
    let mut os = db_path.as_os_str().to_os_string();
    os.push("-wal");
    PathBuf::from(os)
}

fn read_db_stamp(db_path: &Path) -> Option<DbStamp> {
    let db = file_stamp(db_path)?;
    let wal = file_stamp(&wal_path(db_path));
    let change_counter = sqlite_change_counter(db_path);
    Some(DbStamp {
        db,
        wal,
        change_counter,
    })
}

fn prune_local_if_full(map: &mut HashMap<PathBuf, ForwarderState>, keep: &Path) {
    if map.len() < MAX_CACHED_PATHS || map.contains_key(keep) {
        return;
    }
    if let Some(oldest) = map
        .iter()
        .min_by_key(|(_, s)| match s {
            ForwarderState::Disabled { checked_at, .. } => *checked_at,
            ForwarderState::Active { checked_at, .. } => *checked_at,
        })
        .map(|(p, _)| p.clone())
    {
        map.remove(&oldest);
    }
}

fn prune_agent_if_full(map: &mut HashMap<PathBuf, AgentDbEntry>, keep: &Path) {
    if map.len() < MAX_CACHED_PATHS || map.contains_key(keep) {
        return;
    }
    if let Some(oldest) = map
        .iter()
        .min_by_key(|(_, e)| e.last_used)
        .map(|(p, _)| p.clone())
    {
        map.remove(&oldest);
    }
}

fn queue_event_on_db(
    db: &Database,
    schema_ready: &mut bool,
    team_id: Uuid,
    actor: AuditActor,
    entry_id: Option<Uuid>,
    event: &AiEvent,
) -> Result<()> {
    if !*schema_ready {
        db.conn.execute_batch(PENDING_SCHEMA)?;
        *schema_ready = true;
    }
    db.conn.execute(
        "INSERT INTO ai_audit_pending (team_id, entry_id, kind, occurred_at, actor_json, detail_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            team_id.to_string(),
            entry_id.map(|e| e.to_string()),
            kind_str(kind_of(event)),
            Utc::now().to_rfc3339(),
            serde_json::to_string(&actor)?,
            serde_json::to_string(event)?,
        ],
    )?;
    Ok(())
}

fn forward_with_identity(
    db: &Database,
    schema_ready: &mut bool,
    identity: &Identity,
    event: &AiEvent,
) -> Result<()> {
    if !*schema_ready {
        db.conn.execute_batch(PENDING_SCHEMA)?;
        *schema_ready = true;
    }
    let run = run_id_of(event).to_string();

    // The team: the host's, else the run's, else the only team there is.
    let mut entry_id = None;
    let mut team = None;
    if let AiEvent::Call { call, .. } = event {
        let conn = match call.host.as_deref() {
            Some(h) => db.connection(h)?,
            None => None,
        };
        if let Some(conn) = conn
            && let Some((t, e)) = team_of_connection(db, &conn)?
        {
            team = Some(t);
            entry_id = Some(e);
        }
    }
    if team.is_none() {
        let known: Option<Option<String>> = db
            .conn
            .query_row(
                "SELECT team_id FROM ai_audit_runs WHERE run_id = ?1",
                [&run],
                |r| r.get(0),
            )
            .optional()?;
        team = known.flatten().and_then(|t| Uuid::parse_str(&t).ok());
    }
    if team.is_none() {
        let teams = session::local_teams(db)?;
        if let [(only, _)] = teams.as_slice() {
            team = Some(*only);
        }
    }
    // Remember run -> team and the client name for later events of the run.
    let client = if let AiEvent::RunStarted { client, .. } = event {
        Some(client.clone())
    } else {
        None
    };
    db.conn.execute(
        "INSERT INTO ai_audit_runs (run_id, team_id, client) VALUES (?1, ?2, ?3)
         ON CONFLICT(run_id) DO UPDATE SET
           team_id = COALESCE(excluded.team_id, ai_audit_runs.team_id),
           client = COALESCE(excluded.client, ai_audit_runs.client)",
        params![run, team.map(|t| t.to_string()), client],
    )?;
    let Some(team) = team else {
        tracing::debug!("AI event not forwarded: no team to file it under");
        return Ok(());
    };
    let name: Option<String> = db
        .conn
        .query_row(
            "SELECT client FROM ai_audit_runs WHERE run_id = ?1",
            [&run],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let actor = AuditActor {
        kind: MemberKind::Agent,
        name: name.unwrap_or_else(|| "agent".into()),
        on_behalf_of: Some(identity.email.clone()),
    };
    queue_event_on_db(db, schema_ready, team, actor, entry_id, event)
}

/// Forward an AI audit event using cached Teams state and reused SQLite connections.
pub(super) fn forward_event(config: &AppConfig, event: &AiEvent) -> Result<()> {
    let now = Instant::now();
    if let Some(ctx) = agent_context() {
        let path = ctx.agent_config.database_path.clone();
        let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
        let current_stamp = read_db_stamp(&path);
        let need_open = match (guard.agent.get(&path), current_stamp) {
            (Some(entry), Some(st)) => !entry.stamp.same_inode(&st),
            _ => true,
        };
        if need_open {
            prune_agent_if_full(&mut guard.agent, &path);
            let db = open_db(&ctx.agent_config)?;
            let stamp = read_db_stamp(&path);
            let Some(stamp) = stamp else {
                let mut ready = false;
                let actor = AuditActor {
                    kind: MemberKind::Agent,
                    name: ctx.agent_name,
                    on_behalf_of: None,
                };
                return queue_event_on_db(&db, &mut ready, ctx.team_id, actor, None, event);
            };
            guard.agent.insert(
                path.clone(),
                AgentDbEntry {
                    db,
                    stamp,
                    schema_ready: false,
                    last_used: now,
                },
            );
        }
        let entry = guard.agent.get_mut(&path).expect("inserted above");
        entry.last_used = now;
        let actor = AuditActor {
            kind: MemberKind::Agent,
            name: ctx.agent_name,
            on_behalf_of: None,
        };
        let res = queue_event_on_db(
            &entry.db,
            &mut entry.schema_ready,
            ctx.team_id,
            actor,
            None,
            event,
        );
        if let Some(st) = read_db_stamp(&path) {
            entry.stamp = st;
        }
        return res;
    }

    let path = &config.database_path;
    let Some(current_stamp) = read_db_stamp(path) else {
        // No database file on disk yet: Teams cannot be configured.
        if let Ok(mut guard) = cache().lock() {
            guard.local.remove(path);
        }
        return Ok(());
    };

    let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
    match guard.local.get_mut(path) {
        Some(ForwarderState::Disabled { stamp, checked_at })
            if *stamp == current_stamp
                && now.saturating_duration_since(*checked_at) < IDENTITY_TTL =>
        {
            return Ok(());
        }
        Some(ForwarderState::Active {
            db,
            stamp,
            identity,
            checked_at,
            schema_ready,
        }) if stamp.same_inode(&current_stamp) => {
            if *stamp != current_stamp || now.saturating_duration_since(*checked_at) >= IDENTITY_TTL
            {
                match session::load_identity(db)? {
                    Some(fresh) => {
                        *identity = fresh;
                        *checked_at = now;
                    }
                    None => {
                        guard.local.insert(
                            path.clone(),
                            ForwarderState::Disabled {
                                stamp: current_stamp,
                                checked_at: now,
                            },
                        );
                        return Ok(());
                    }
                }
            }
            let res = forward_with_identity(db, schema_ready, identity, event);
            if let Some(after) = read_db_stamp(path) {
                *stamp = after;
            }
            return res;
        }
        _ => {}
    }

    // Cache miss, file changed while disabled, or database inode replaced.
    prune_local_if_full(&mut guard.local, path);
    let db = open_db(config)?;
    let Some(identity) = session::load_identity(&db)? else {
        guard.local.insert(
            path.clone(),
            ForwarderState::Disabled {
                stamp: current_stamp,
                checked_at: now,
            },
        );
        return Ok(());
    };
    let mut schema_ready = false;
    let res = forward_with_identity(&db, &mut schema_ready, &identity, event);
    let after_stamp = read_db_stamp(path).unwrap_or(current_stamp);
    guard.local.insert(
        path.clone(),
        ForwarderState::Active {
            db: Box::new(db),
            stamp: after_stamp,
            identity,
            checked_at: now,
            schema_ready,
        },
    );
    res
}

/// Clear cached forwarder connections/state. Useful in tests.
#[cfg(test)]
pub(crate) fn clear_cache() {
    if let Ok(mut guard) = cache().lock() {
        guard.local.clear();
        guard.agent.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn end_event(run: &str) -> AiEvent {
        AiEvent::RunEnded {
            run_id: run.into(),
            reason: "done".into(),
        }
    }

    #[test]
    fn non_teams_forwarding_short_circuits_without_reopening_db() {
        let _guard = TEST_LOCK.lock().unwrap();
        clear_cache();

        let dir = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: dir.path().join("t.db"),
            ..Default::default()
        };

        // Missing DB file: zero opens.
        let before = DB_OPEN_COUNT.load(Ordering::Relaxed);
        forward_event(&config, &end_event("r0")).unwrap();
        assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before);
        assert!(!config.database_path.exists());

        // Create a normal non-Teams DB.
        let _db = Database::new(&config).unwrap();

        // First event probes the DB once and caches Disabled.
        forward_event(&config, &end_event("r1")).unwrap();
        assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before + 1);

        // Subsequent events do NOT reopen SQLite at all.
        for i in 0..10 {
            forward_event(&config, &end_event(&format!("r-{i}"))).unwrap();
        }
        assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before + 1);
    }

    #[test]
    fn detects_teams_identity_added_after_disabled_and_reuses_connection() {
        let _guard = TEST_LOCK.lock().unwrap();
        clear_cache();

        let dir = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: dir.path().join("teams.db"),
            ..Default::default()
        };
        let db = Database::new(&config).unwrap();

        // Initially outside Teams -> cached Disabled.
        let before = DB_OPEN_COUNT.load(Ordering::Relaxed);
        forward_event(&config, &end_event("r0")).unwrap();
        assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before + 1);

        // Now configure Teams identity in the DB (bumps SQLite change counter).
        db.conn
            .execute(
                "INSERT INTO teams_identity (id, server_url, email, account_id, device_id, created_at)
                 VALUES (1, 'https://t.example', 'a@b.io', ?1, ?2, ?3)",
                params![
                    Uuid::new_v4().to_string(),
                    Uuid::new_v4().to_string(),
                    Utc::now().to_rfc3339()
                ],
            )
            .unwrap();

        // First event after enabling Teams detects the change and opens Active connection.
        forward_event(&config, &end_event("r1")).unwrap();
        assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before + 2);

        // Subsequent events reuse the open connection without reopening Database::new!
        forward_event(&config, &end_event("r2")).unwrap();
        forward_event(&config, &end_event("r3")).unwrap();
        assert_eq!(DB_OPEN_COUNT.load(Ordering::Relaxed), before + 2);

        // Verify ai_audit_runs recorded the runs.
        let count: i64 = db
            .conn
            .query_row("SELECT count(*) FROM ai_audit_runs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 3);
    }
}
