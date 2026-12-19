//! The sync engine (PROTOCOL.md, "Sync"; PERIMETER.md R1-R3).
//!
//! Local-first: callers read and write the local store and never wait on this.
//! `sync()` is best-effort and never loses a queued edit: outbox rows are
//! removed only after the server accepted them, and every failure is reported
//! in the [`SyncReport`] instead of aborting the run.
//!
//! Order of a run: pull (cursor-based, until `has_more` is false), push the
//! outbox (resolving conflicts by re-sealing on top of the new current
//! revision), then upload queued audit events in `seq` order.

#[cfg(test)]
pub(crate) mod testutil;

#[cfg(test)]
mod tests;

use super::client::ClientResult;
use super::codec::VaultCodec;
use super::store::{OutboxRow, TeamsStore};
use anyhow::{Result, anyhow};
use async_trait::async_trait;
use bssh_teams_proto::api::{
    EncryptedEntry, IngestAuditRequest, IngestAuditResponse, PullResponse, PushRequest,
    PushResponse, VaultPayload,
};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Entries requested per pull page (server default is 500, max 1000).
pub const DEFAULT_PULL_PAGE: u32 = 500;
/// Audit events uploaded per request.
const AUDIT_BATCH: usize = 100;
/// Push attempts per sync run, so a pathological server can't loop us forever.
const MAX_PUSH_ROUNDS: usize = 5;

/// What the engine needs from the server. Implemented by
/// [`TeamsClient`](super::client::TeamsClient); tests use an in-memory fake.
#[async_trait(?Send)]
pub trait TeamsTransport {
    async fn pull(&self, team_id: Uuid, since: u64, limit: u32) -> ClientResult<PullResponse>;
    async fn push(&self, team_id: Uuid, req: PushRequest) -> ClientResult<PushResponse>;
    async fn ingest_audit(
        &self,
        team_id: Uuid,
        req: IngestAuditRequest,
    ) -> ClientResult<IngestAuditResponse>;
}

/// A local edit that was discarded because the entry was deleted remotely.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DroppedEdit {
    pub entry_id: Uuid,
    pub reason: String,
}

/// A pulled entry that failed the integrity checks and was not applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedEntry {
    pub entry_id: Uuid,
    pub revision: u64,
    pub reason: String,
}

/// What to tell the user when [`SyncReport::audit_quota_exceeded`] is set.
pub const AUDIT_QUOTA_MESSAGE: &str = "The team's audit storage is full. Your audit events stay \
     queued on this device and upload once the server's operator raises the team's audit \
     storage limit.";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// Entries newly applied to the local copy from the server.
    pub pulled: usize,
    /// Local edits the server accepted.
    pub pushed: usize,
    /// Conflicts resolved by re-sealing the local edit on the new revision.
    pub conflicts_resolved: usize,
    /// Local edits dropped because the entry was tombstoned remotely. Tell the user.
    pub dropped_edits: Vec<DroppedEdit>,
    /// Audit events the server acknowledged (stored or already stored).
    pub audit_uploaded: usize,
    /// The server refused the audit upload: the team's audit storage is full.
    /// Nothing was lost: the events stay queued and the next sync tries
    /// again, which only works once the server's operator has
    /// raised the limit. Tell the user once per sync ([`AUDIT_QUOTA_MESSAGE`]).
    pub audit_quota_exceeded: bool,
    /// The server refused pushes: a member was removed and an admin must post
    /// a new key version first. Edits stay queued.
    pub rotation_required: bool,
    /// Pulled entries that broke the revision chain or came from an unknown
    /// author: a sign of a misbehaving or malicious server. Not applied.
    /// Reported once; the pull cursor moves past them.
    pub rejected: Vec<RejectedEntry>,
    pub errors: Vec<String>,
}

impl SyncReport {
    pub fn is_clean(&self) -> bool {
        self.errors.is_empty()
            && !self.rotation_required
            && !self.audit_quota_exceeded
            && self.rejected.is_empty()
    }
}

pub struct SyncEngine<'a, T: TeamsTransport + ?Sized, C: VaultCodec + ?Sized> {
    store: &'a TeamsStore,
    transport: &'a T,
    codec: &'a C,
    team_id: Uuid,
    page_size: u32,
}

impl<'a, T: TeamsTransport + ?Sized, C: VaultCodec + ?Sized> SyncEngine<'a, T, C> {
    pub fn new(store: &'a TeamsStore, transport: &'a T, codec: &'a C, team_id: Uuid) -> Self {
        Self {
            store,
            transport,
            codec,
            team_id,
            page_size: DEFAULT_PULL_PAGE,
        }
    }

    pub fn with_page_size(mut self, page_size: u32) -> Self {
        self.page_size = page_size.max(1);
        self
    }

    /// Run one sync. Never fails: problems are listed in the report.
    pub async fn sync(&self) -> SyncReport {
        let mut report = SyncReport::default();
        match self.pull(&mut report).await {
            Ok(()) => {
                if let Err(e) = self.push_outbox(&mut report).await {
                    report.errors.push(format!("push: {e:#}"));
                }
            }
            // Without a fresh pull the push could only conflict; try later.
            Err(e) => report.errors.push(format!("pull: {e:#}")),
        }
        if let Err(e) = self.upload_audit(&mut report).await {
            report.errors.push(format!("audit: {e:#}"));
        }
        report
    }

    /// Pull until `has_more` is false and apply entries in revision order.
    async fn pull(&self, report: &mut SyncReport) -> Result<()> {
        loop {
            let since = self.store.last_pulled_revision(self.team_id)?;
            let page = self
                .transport
                .pull(self.team_id, since, self.page_size)
                .await?;
            if page.entries.iter().any(|e| e.revision <= since) {
                return Err(anyhow!("server returned an entry at or below the cursor"));
            }
            if page.entries.is_empty() {
                if page.has_more {
                    return Err(anyhow!("server reported more entries but sent none"));
                }
                return Ok(());
            }
            let cursor = page
                .entries
                .iter()
                .map(|e| e.revision)
                .max()
                .unwrap_or(since);
            let vetted = self.vet_page(&page.entries, report)?;
            report.pulled += self.store.apply_pulled(self.team_id, &vetted, cursor)?;
            if !page.has_more {
                return Ok(());
            }
        }
    }

    /// Integrity checks on pulled entries. The server-assigned `revision` is
    /// not signed but `base_revision` is, and the pull is append-only, so per
    /// entry each pulled edit must be based on exactly the revision we hold
    /// (0 if new) and carry a higher revision. Anything else is a relabeled or
    /// skipped revision. Authors must be known devices of the team.
    fn vet_page(
        &self,
        entries: &[EncryptedEntry],
        report: &mut SyncReport,
    ) -> Result<Vec<EncryptedEntry>> {
        let mut sorted: Vec<&EncryptedEntry> = entries.iter().collect();
        sorted.sort_by_key(|e| e.revision);
        let ids: Vec<Uuid> = {
            let mut ids: Vec<Uuid> = entries.iter().map(|e| e.entry_id).collect();
            ids.sort_unstable();
            ids.dedup();
            ids
        };
        let stored_by_id = self.store.entries_by_ids(self.team_id, &ids)?;
        let mut held: HashMap<Uuid, u64> = HashMap::new();
        let mut ok = Vec::new();
        for e in sorted {
            let stored = stored_by_id.get(&e.entry_id);
            let have = match held.get(&e.entry_id) {
                Some(h) => *h,
                None => stored.map_or(0, |s| s.revision),
            };
            let reason = if !self.codec.knows_author(e.author_device_id) {
                Some(format!("unknown author device {}", e.author_device_id))
            } else if let Err(err) = self.codec.verify_signature(e) {
                Some(format!("invalid entry signature: {err}"))
            } else if have > 0 && e.revision == have {
                // Re-delivery of what we hold (e.g. our own accepted push).
                match stored {
                    Some(s) if same_content(s, e) => continue,
                    _ => Some(format!("revision {have} redefined with different content")),
                }
            } else if e.revision <= have {
                Some(format!(
                    "revision {} does not exceed held revision {have}",
                    e.revision
                ))
            } else if e.base_revision != have {
                Some(format!(
                    "base revision {} does not match held revision {have}",
                    e.base_revision
                ))
            } else {
                None
            };
            match reason {
                None => {
                    held.insert(e.entry_id, e.revision);
                    ok.push(e.clone());
                }
                Some(reason) => report.rejected.push(RejectedEntry {
                    entry_id: e.entry_id,
                    revision: e.revision,
                    reason,
                }),
            }
        }
        Ok(ok)
    }

    async fn push_outbox(&self, report: &mut SyncReport) -> Result<()> {
        for _round in 0..MAX_PUSH_ROUNDS {
            let rows = self.store.outbox(self.team_id)?;
            if rows.is_empty() {
                return Ok(());
            }
            let req = PushRequest {
                entries: rows.iter().map(|r| r.entry.clone()).collect(),
            };
            let resp = match self.transport.push(self.team_id, req).await {
                Ok(r) => r,
                Err(e) if e.is_rotation_required() => {
                    report.rotation_required = true;
                    report.errors.push(
                        "push refused: the team key must be rotated by an admin; \
                         edits stay queued"
                            .into(),
                    );
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            };

            let mut progress = false;
            for acc in &resp.accepted {
                let Some(row) = rows.iter().find(|r| r.entry.entry_id == acc.entry_id) else {
                    continue;
                };
                self.store
                    .record_accepted(self.team_id, &row.entry, acc.revision)?;
                if self.store.remove_outbox_exact(
                    self.team_id,
                    row.entry.entry_id,
                    &row.sealed_json,
                )? {
                    report.pushed += 1;
                    progress = true;
                }
            }

            if resp.conflicts.is_empty() {
                if !progress {
                    return Err(anyhow!("server accepted none of the queued edits"));
                }
                continue;
            }

            self.pull(report).await?;
            for c in &resp.conflicts {
                let Some(row) = rows.iter().find(|r| r.entry.entry_id == c.entry_id) else {
                    continue;
                };
                if let Err(e) = self.resolve_conflict(row, c.current_revision, report) {
                    report
                        .errors
                        .push(format!("entry {}: {e:#}; edit stays queued", c.entry_id));
                }
            }
        }
        report.errors.push(format!(
            "gave up after {MAX_PUSH_ROUNDS} push rounds; remaining edits stay queued"
        ));
        Ok(())
    }

    /// The server's current revision of `row`'s entry differs from the base
    /// the edit was made on. The local copy has been pulled; decide what to do.
    fn resolve_conflict(
        &self,
        row: &OutboxRow,
        server_revision: u64,
        report: &mut SyncReport,
    ) -> Result<()> {
        let id = row.entry.entry_id;
        let current = self
            .store
            .entry(self.team_id, id)?
            .ok_or_else(|| anyhow!("conflict on an entry the server did not return"))?;
        if current.revision < server_revision {
            return Err(anyhow!(
                "pull did not reach revision {server_revision} (have {})",
                current.revision
            ));
        }

        // A lost response: the server already stored exactly this edit.
        if same_content(&current, &row.entry) {
            self.store
                .remove_outbox_exact(self.team_id, id, &row.sealed_json)?;
            report.pushed += 1;
            return Ok(());
        }

        let remote = self.codec.open(&current)?;
        let ours = self.codec.open(&row.entry)?;
        if matches!(remote, VaultPayload::Tombstone) {
            self.store
                .remove_outbox_exact(self.team_id, id, &row.sealed_json)?;
            // Deleting something already deleted loses nothing worth mentioning.
            if !matches!(ours, VaultPayload::Tombstone) {
                report.dropped_edits.push(DroppedEdit {
                    entry_id: id,
                    reason: "the entry was deleted by another member".into(),
                });
            }
            return Ok(());
        }

        // Last push wins: re-seal on the new current revision. The overwritten
        // version stays in the server's history.
        let resealed = self.codec.seal(id, current.revision, &ours)?;
        if self
            .store
            .replace_outbox_exact(self.team_id, &row.sealed_json, &resealed)?
        {
            report.conflicts_resolved += 1;
        }
        Ok(())
    }

    /// Upload queued audit events in `seq` order. Duplicates count as success.
    /// A full audit quota is reported in `report`, not as an error: one
    /// request, no retry.
    async fn upload_audit(&self, report: &mut SyncReport) -> Result<()> {
        let device_id = self.codec.device_id();
        loop {
            let batch = self
                .store
                .pending_audit(self.team_id, device_id, AUDIT_BATCH)?;
            if batch.is_empty() {
                return Ok(());
            }
            // Keep serialized request well under the 1 MiB server body limit so
            // large AI-detail events cannot wedge the sequential audit chain.
            const MAX_AUDIT_BATCH_BYTES: usize = 512 * 1024;
            let mut send_batch = Vec::with_capacity(batch.len());
            let mut approx_bytes = 64usize;
            for event in batch {
                let sz = serde_json::to_vec(&event)
                    .map(|v| v.len() + 2)
                    .unwrap_or(512);
                if !send_batch.is_empty() && approx_bytes + sz > MAX_AUDIT_BATCH_BYTES {
                    break;
                }
                approx_bytes += sz;
                send_batch.push(event);
            }
            let batch = send_batch;
            let resp = match self
                .transport
                .ingest_audit(
                    self.team_id,
                    IngestAuditRequest {
                        events: batch.clone(),
                    },
                )
                .await
            {
                Ok(resp) => resp,
                // Refused and stored nothing: keep the events, stop here (a
                // retry can't succeed before the limit is raised), report it.
                Err(e) if e.is_audit_quota_exceeded() => {
                    report.audit_quota_exceeded = true;
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            };
            let acked: HashSet<Uuid> = resp
                .accepted
                .iter()
                .chain(resp.duplicates.iter())
                .copied()
                .collect();
            let seqs: Vec<u64> = batch
                .iter()
                .take_while(|e| acked.contains(&e.event_id))
                .map(|e| e.seq)
                .collect();
            self.store.remove_audit(self.team_id, device_id, &seqs)?;
            report.audit_uploaded += seqs.len();
            if seqs.len() < batch.len() {
                return Err(anyhow!(
                    "server acknowledged {} of {} audit events",
                    seqs.len(),
                    batch.len()
                ));
            }
        }
    }
}

/// Same sealed edit, ignoring the server-assigned revision.
fn same_content(a: &EncryptedEntry, b: &EncryptedEntry) -> bool {
    a.entry_id == b.entry_id
        && a.base_revision == b.base_revision
        && a.author_device_id == b.author_device_id
        && a.key_version == b.key_version
        && a.nonce == b.nonce
        && a.ciphertext == b.ciphertext
        && a.signature == b.signature
}
