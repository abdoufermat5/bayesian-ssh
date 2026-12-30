use super::{AuditAppend, TeamsStore, key32, to_i64, to_u64};
use crate::services::teams::codec::VaultCodec;
use anyhow::Result;
use bssh_teams_proto::api::{AuditEvent, AuditKind};
use bssh_teams_proto::layout::{AUDIT_GENESIS, audit_event_hash};
use bssh_teams_proto::wire::Fixed;
use chrono::{DateTime, SubsecRound, Utc};
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

impl TeamsStore {
    /// Write the next event of this device's hash chain locally, signed via
    /// `codec`, and queue it for upload. Chain head and queue move together.
    pub fn append_audit_event(
        &self,
        team_id: Uuid,
        codec: &dyn VaultCodec,
        kind: AuditKind,
        entry_id: Option<Uuid>,
    ) -> Result<AuditEvent> {
        self.append_audit_event_at(team_id, codec, kind, entry_id, Utc::now())
    }

    /// [`Self::append_audit_event`] for something that happened at
    /// `occurred_at`, e.g. a session recorded while the device keys were
    /// locked and signed at the next sync.
    pub fn append_audit_event_at(
        &self,
        team_id: Uuid,
        codec: &dyn VaultCodec,
        kind: AuditKind,
        entry_id: Option<Uuid>,
        occurred_at: DateTime<Utc>,
    ) -> Result<AuditEvent> {
        self.append_audit_event_with(
            team_id,
            codec,
            AuditAppend {
                kind,
                entry_id,
                occurred_at,
                actor: None,
                detail: None,
            },
        )
    }

    /// [`Self::append_audit_event_at`] for any event, with the optional
    /// `actor` and `detail` of [`AuditAppend`].
    ///
    /// # Errors
    ///
    /// Fails if the chain head or the outbox can't be read or written, or if
    /// the event can't be sealed or serialized.
    pub fn append_audit_event_with(
        &self,
        team_id: Uuid,
        codec: &dyn VaultCodec,
        event: AuditAppend<'_>,
    ) -> Result<AuditEvent> {
        let tx = self.db.conn.unchecked_transaction()?;
        let appended = Self::append_audit_event_in_tx(&tx, team_id, codec, event)?;
        tx.commit()?;
        Ok(appended)
    }

    pub(crate) fn append_audit_event_in_tx(
        tx: &rusqlite::Transaction<'_>,
        team_id: Uuid,
        codec: &dyn VaultCodec,
        event: AuditAppend<'_>,
    ) -> Result<AuditEvent> {
        let AuditAppend {
            kind,
            entry_id,
            occurred_at,
            actor,
            detail,
        } = event;
        let device_id = codec.device_id();
        let team_str = team_id.to_string();
        let device_str = device_id.to_string();
        let head: Option<(i64, Vec<u8>)> = tx
            .prepare_cached(
                "SELECT next_seq, prev_hash FROM audit_chain WHERE team_id = ?1 AND device_id = ?2",
            )?
            .query_row(params![&team_str, &device_str], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        let (seq, prev_hash) = match head {
            Some((s, h)) => (to_u64(s), key32(h)?),
            None => (0, AUDIT_GENESIS),
        };
        let mut event = AuditEvent {
            event_id: Uuid::new_v4(),
            team_id,
            device_id,
            seq,
            kind,
            entry_id,
            // Only millisecond precision is signed; truncate so the stored
            // event matches what the server verifies.
            occurred_at: occurred_at.trunc_subsecs(3),
            prev_hash,
            signature: Fixed::ZERO,
            actor,
            detail: None,
        };
        if let Some(plain) = detail {
            event.detail = Some(codec.seal_audit_detail(&event, plain)?);
        }
        codec.sign_audit(&mut event);
        let hash = audit_event_hash(&event);
        tx.prepare_cached(
            "INSERT INTO audit_outbox (team_id, device_id, seq, event_json)
             VALUES (?1, ?2, ?3, ?4)",
        )?
        .execute(params![
            &team_str,
            &device_str,
            to_i64(seq)?,
            serde_json::to_string(&event)?
        ])?;
        tx.prepare_cached(
            "INSERT OR REPLACE INTO audit_chain (team_id, device_id, next_seq, prev_hash)
             VALUES (?1, ?2, ?3, ?4)",
        )?
        .execute(params![
            &team_str,
            &device_str,
            to_i64(seq + 1)?,
            hash.0.to_vec()
        ])?;
        Ok(event)
    }

    /// Events not yet acknowledged by the server, in `seq` order.
    pub fn pending_audit(
        &self,
        team_id: Uuid,
        device_id: Uuid,
        limit: usize,
    ) -> Result<Vec<AuditEvent>> {
        let mut stmt = self.db.conn.prepare(
            "SELECT event_json FROM audit_outbox
             WHERE team_id = ?1 AND device_id = ?2 ORDER BY seq LIMIT ?3",
        )?;
        let rows = stmt.query_map(
            params![team_id.to_string(), device_id.to_string(), limit as i64],
            |r| r.get::<_, String>(0),
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(serde_json::from_str(&row?)?);
        }
        Ok(out)
    }

    pub fn remove_audit(&self, team_id: Uuid, device_id: Uuid, seqs: &[u64]) -> Result<()> {
        let tx = self.db.conn.unchecked_transaction()?;
        for s in seqs {
            tx.execute(
                "DELETE FROM audit_outbox WHERE team_id = ?1 AND device_id = ?2 AND seq = ?3",
                params![team_id.to_string(), device_id.to_string(), to_i64(*s)?],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
