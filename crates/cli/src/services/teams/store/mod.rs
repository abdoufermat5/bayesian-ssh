//! Local persistence for bssh Teams, in the existing SQLite database (schema
//! v8). Only ciphertext and wrapped keys are stored: team keys are never
//! written unwrapped, and vault entries are decrypted on read.

mod sync;
mod vault;

use super::codec::check_incoming_keys;
use crate::config::AppConfig;
use crate::database::Database;
use anyhow::{Context, Result, anyhow};
use bssh_teams_proto::api::{AuditActor, AuditKind, EncryptedEntry, WrappedKey};
use bssh_teams_proto::wire::{Fixed, PublicKey32};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

/// Tables added by schema v8. Run once by `Database::migrate_v8_teams_tables`.
pub(crate) const SCHEMA_V8: &str = "
CREATE TABLE IF NOT EXISTS teams_local (
    team_id TEXT PRIMARY KEY,
    server_url TEXT NOT NULL,
    account_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    trust_root_ed25519 BLOB NOT NULL,
    last_pulled_revision INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS team_wrapped_keys (
    team_id TEXT NOT NULL,
    key_version INTEGER NOT NULL,
    wrapped_key_json TEXT NOT NULL,
    PRIMARY KEY (team_id, key_version)
);
CREATE TABLE IF NOT EXISTS vault_entries (
    team_id TEXT NOT NULL,
    entry_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    entry_json TEXT NOT NULL,
    PRIMARY KEY (team_id, entry_id)
);
CREATE TABLE IF NOT EXISTS vault_outbox (
    team_id TEXT NOT NULL,
    entry_id TEXT NOT NULL,
    base_revision INTEGER NOT NULL,
    sealed_entry_json TEXT NOT NULL,
    queued_at TEXT NOT NULL,
    PRIMARY KEY (team_id, entry_id)
);
CREATE TABLE IF NOT EXISTS audit_outbox (
    team_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    event_json TEXT NOT NULL,
    PRIMARY KEY (team_id, device_id, seq)
);
CREATE TABLE IF NOT EXISTS audit_chain (
    team_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    next_seq INTEGER NOT NULL,
    prev_hash BLOB NOT NULL,
    PRIMARY KEY (team_id, device_id)
);
CREATE TABLE IF NOT EXISTS device_keys (
    device_id TEXT PRIMARY KEY,
    sealed BLOB NOT NULL,
    created_at TEXT NOT NULL
);
";

/// A team this device has joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamLocal {
    pub team_id: Uuid,
    pub server_url: String,
    pub account_id: Uuid,
    pub device_id: Uuid,
    /// Pinned Ed25519 key of the creating admin device.
    pub trust_root_ed25519: PublicKey32,
    pub last_pulled_revision: u64,
    pub created_at: DateTime<Utc>,
}

/// A queued local edit, already sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxRow {
    pub entry: EncryptedEntry,
    /// The exact JSON stored, used to remove precisely this edit once accepted.
    pub sealed_json: String,
    pub queued_at: DateTime<Utc>,
}

/// One event for [`TeamsStore::append_audit_event_with`].
#[derive(Debug, Clone)]
pub struct AuditAppend<'a> {
    pub kind: AuditKind,
    pub entry_id: Option<Uuid>,
    /// When it happened; only millisecond precision is signed.
    pub occurred_at: DateTime<Utc>,
    /// Signed with the event (bssh AI events).
    pub actor: Option<AuditActor>,
    /// Plaintext, encrypted to the team audit key before signing.
    pub detail: Option<&'a [u8]>,
}

pub struct TeamsStore {
    db: Database,
}

fn uuid(s: &str) -> Result<Uuid> {
    Uuid::parse_str(s).with_context(|| format!("corrupt uuid in local teams store: {s}"))
}

fn to_i64(v: u64) -> Result<i64> {
    i64::try_from(v).map_err(|_| anyhow!("value {v} out of range"))
}

fn to_u64(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

fn parse_time(s: &str) -> Result<DateTime<Utc>> {
    Ok(DateTime::parse_from_rfc3339(s)?.with_timezone(&Utc))
}

fn key32(b: Vec<u8>) -> Result<PublicKey32> {
    let a: [u8; 32] = b
        .try_into()
        .map_err(|_| anyhow!("corrupt 32-byte value in local teams store"))?;
    Ok(Fixed(a))
}

impl TeamsStore {
    /// Open (and migrate, if needed) the database described by `config`.
    pub fn open(config: &AppConfig) -> Result<Self> {
        Ok(Self {
            db: Database::new(config)?,
        })
    }

    pub fn from_database(db: Database) -> Self {
        Self { db }
    }

    /// The underlying database, for the connection tables team vaults are
    /// materialized into.
    pub fn database(&self) -> &Database {
        &self.db
    }

    // -- teams ---------------------------------------------------------------

    pub fn upsert_team(&self, t: &TeamLocal) -> Result<()> {
        self.db.conn.execute(
            "INSERT INTO teams_local (team_id, server_url, account_id, device_id,
                 trust_root_ed25519, last_pulled_revision, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(team_id) DO UPDATE SET
                 server_url = excluded.server_url,
                 account_id = excluded.account_id,
                 device_id = excluded.device_id,
                 trust_root_ed25519 = excluded.trust_root_ed25519",
            params![
                t.team_id.to_string(),
                t.server_url,
                t.account_id.to_string(),
                t.device_id.to_string(),
                t.trust_root_ed25519.0.to_vec(),
                to_i64(t.last_pulled_revision)?,
                t.created_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn team(&self, team_id: Uuid) -> Result<Option<TeamLocal>> {
        Ok(self
            .list_teams()?
            .into_iter()
            .find(|t| t.team_id == team_id))
    }

    pub fn list_teams(&self) -> Result<Vec<TeamLocal>> {
        let mut stmt = self.db.conn.prepare(
            "SELECT team_id, server_url, account_id, device_id, trust_root_ed25519,
                    last_pulled_revision, created_at
             FROM teams_local ORDER BY created_at, team_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Vec<u8>>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (team, url, acct, dev, root, rev, created) = row?;
            out.push(TeamLocal {
                team_id: uuid(&team)?,
                server_url: url,
                account_id: uuid(&acct)?,
                device_id: uuid(&dev)?,
                trust_root_ed25519: key32(root)?,
                last_pulled_revision: to_u64(rev),
                created_at: parse_time(&created)?,
            });
        }
        Ok(out)
    }

    pub fn last_pulled_revision(&self, team_id: Uuid) -> Result<u64> {
        let v: Option<i64> = self
            .db
            .conn
            .query_row(
                "SELECT last_pulled_revision FROM teams_local WHERE team_id = ?1",
                [team_id.to_string()],
                |r| r.get(0),
            )
            .optional()?;
        v.map(to_u64)
            .ok_or_else(|| anyhow!("unknown team {team_id}"))
    }

    // -- keys ----------------------------------------------------------------

    /// Validate wrapped keys from the server ([`check_incoming_keys`]) and
    /// store the new ones exactly as received. Returns how many were new.
    /// `current_version` is the team's `current_key_version` if known.
    pub fn accept_wrapped_keys(
        &self,
        team_id: Uuid,
        my_device_id: Uuid,
        incoming: &[WrappedKey],
        current_version: Option<u32>,
    ) -> Result<usize> {
        let stored = self.wrapped_keys(team_id)?;
        let fresh = check_incoming_keys(team_id, my_device_id, &stored, incoming, current_version)?;
        self.save_wrapped_keys(team_id, &fresh)?;
        Ok(fresh.len())
    }

    /// Store wrapped keys exactly as received. Never pass an unwrapped key.
    /// Unchecked: network input goes through [`Self::accept_wrapped_keys`].
    pub(crate) fn save_wrapped_keys(&self, team_id: Uuid, keys: &[WrappedKey]) -> Result<()> {
        let tx = self.db.conn.unchecked_transaction()?;
        for k in keys {
            if k.team_id != team_id {
                anyhow::bail!("wrapped key belongs to another team");
            }
            tx.execute(
                "INSERT OR REPLACE INTO team_wrapped_keys (team_id, key_version, wrapped_key_json)
                 VALUES (?1, ?2, ?3)",
                params![
                    team_id.to_string(),
                    k.key_version,
                    serde_json::to_string(k)?
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Wrapped keys, oldest version first.
    pub fn wrapped_keys(&self, team_id: Uuid) -> Result<Vec<WrappedKey>> {
        let mut stmt = self.db.conn.prepare(
            "SELECT wrapped_key_json FROM team_wrapped_keys
             WHERE team_id = ?1 ORDER BY key_version",
        )?;
        let rows = stmt.query_map([team_id.to_string()], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    }

    /// Store the passphrase-sealed device key blob (from `DeviceKeys::seal`).
    pub fn save_sealed_device_keys(&self, device_id: Uuid, sealed: &[u8]) -> Result<()> {
        self.db.conn.execute(
            "INSERT OR REPLACE INTO device_keys (device_id, sealed, created_at)
             VALUES (?1, ?2, ?3)",
            params![device_id.to_string(), sealed, Utc::now().to_rfc3339()],
        )?;
        Ok(())
    }

    pub fn sealed_device_keys(&self, device_id: Uuid) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db
            .conn
            .query_row(
                "SELECT sealed FROM device_keys WHERE device_id = ?1",
                [device_id.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }
}

#[cfg(test)]
mod tests;
