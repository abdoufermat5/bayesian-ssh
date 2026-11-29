//! A fake codec (JSON + fake signature) and an in-memory server.

use super::*;
use crate::config::AppConfig;
use crate::services::teams::client::TeamsError;
use crate::services::teams::store::TeamLocal;
use bssh_teams_proto::api::*;
use bssh_teams_proto::wire::{Bytes, Fixed};
use chrono::Utc;
use std::cell::{Cell, RefCell};

pub struct FakeCodec {
    pub device: Uuid,
    pub key_version: Cell<u32>,
    /// `None`: every author is known.
    pub known: RefCell<Option<HashSet<Uuid>>>,
    counter: Cell<u8>,
}

impl FakeCodec {
    pub fn new(device: Uuid) -> Self {
        Self {
            device,
            key_version: Cell::new(1),
            known: RefCell::new(None),
            counter: Cell::new(0),
        }
    }
}

impl VaultCodec for FakeCodec {
    fn seal(
        &self,
        entry_id: Uuid,
        base_revision: u64,
        payload: &VaultPayload,
    ) -> Result<EncryptedEntry> {
        self.counter.set(self.counter.get().wrapping_add(1));
        let mut nonce = [0u8; 12];
        nonce[0] = self.counter.get();
        nonce[1..9].copy_from_slice(&base_revision.to_be_bytes());
        let mut sig = [0u8; 64];
        sig[..16].copy_from_slice(self.device.as_bytes());
        Ok(EncryptedEntry {
            entry_id,
            revision: 0,
            base_revision,
            key_version: self.key_version.get(),
            author_device_id: self.device,
            nonce: Fixed(nonce),
            ciphertext: Bytes(serde_json::to_vec(payload)?),
            signature: Fixed(sig),
        })
    }

    fn open(&self, entry: &EncryptedEntry) -> Result<VaultPayload> {
        if entry.signature.0[..16] != *entry.author_device_id.as_bytes() {
            return Err(anyhow!("fake signature mismatch"));
        }
        Ok(serde_json::from_slice(&entry.ciphertext.0)?)
    }

    fn key_version(&self) -> u32 {
        self.key_version.get()
    }

    fn device_id(&self) -> Uuid {
        self.device
    }

    fn sign_audit(&self, event: &mut AuditEvent) {
        event.signature = Fixed([event.seq as u8 + 1; 64]);
    }

    fn knows_author(&self, device_id: Uuid) -> bool {
        self.known
            .borrow()
            .as_ref()
            .is_none_or(|k| k.contains(&device_id))
    }
}

#[derive(Default)]
pub struct ServerState {
    pub history: Vec<EncryptedEntry>,
    pub rotation_required: bool,
    pub audit_seen: HashSet<Uuid>,
    pub audit_stored: Vec<AuditEvent>,
    pub next_audit_seq: u64,
    /// Refuse audit uploads like a team at its audit storage cap.
    pub audit_quota_full: bool,
}

impl ServerState {
    pub fn current(&self, id: Uuid) -> u64 {
        self.history
            .iter()
            .filter(|e| e.entry_id == id)
            .map(|e| e.revision)
            .max()
            .unwrap_or(0)
    }

    /// Store with an arbitrary revision label (a lying server).
    pub fn put_at(&mut self, mut e: EncryptedEntry, revision: u64) {
        e.revision = revision;
        self.history.push(e);
    }

    pub fn put(&mut self, mut e: EncryptedEntry) -> u64 {
        let rev = self.history.len() as u64 + 1;
        e.revision = rev;
        self.history.push(e);
        rev
    }
}

pub type Hook = Box<dyn FnOnce(&mut ServerState)>;

#[derive(Default)]
pub struct FakeServer {
    pub state: RefCell<ServerState>,
    pub pull_calls: Cell<usize>,
    pub push_calls: Cell<usize>,
    pub audit_calls: Cell<usize>,
    /// Fail this many push calls with a network error before storing anything.
    pub fail_pushes: Cell<u32>,
    /// Store the push but answer with a network error (lost response).
    pub lose_next_push_response: Cell<bool>,
    pub before_push: RefCell<Option<Hook>>,
}

#[async_trait(?Send)]
impl TeamsTransport for FakeServer {
    async fn pull(&self, _team: Uuid, since: u64, limit: u32) -> ClientResult<PullResponse> {
        self.pull_calls.set(self.pull_calls.get() + 1);
        let st = self.state.borrow();
        let newer: Vec<_> = st
            .history
            .iter()
            .filter(|e| e.revision > since)
            .cloned()
            .collect();
        let has_more = newer.len() > limit as usize;
        Ok(PullResponse {
            entries: newer.into_iter().take(limit as usize).collect(),
            latest_revision: st.history.len() as u64,
            has_more,
        })
    }

    async fn push(&self, _team: Uuid, req: PushRequest) -> ClientResult<PushResponse> {
        self.push_calls.set(self.push_calls.get() + 1);
        if let Some(h) = self.before_push.borrow_mut().take() {
            h(&mut self.state.borrow_mut());
        }
        if self.fail_pushes.get() > 0 {
            self.fail_pushes.set(self.fail_pushes.get() - 1);
            return Err(TeamsError::Network("connection reset".into()));
        }
        let mut st = self.state.borrow_mut();
        if st.rotation_required {
            return Err(TeamsError::Api {
                status: 409,
                error: ApiError {
                    code: ErrorCode::RotationRequired,
                    message: "rotate".into(),
                },
            });
        }
        let mut resp = PushResponse {
            accepted: vec![],
            conflicts: vec![],
        };
        for e in req.entries {
            let cur = st.current(e.entry_id);
            if e.base_revision == cur {
                let id = e.entry_id;
                let revision = st.put(e);
                resp.accepted.push(Accepted {
                    entry_id: id,
                    revision,
                });
            } else {
                resp.conflicts.push(PushConflict {
                    entry_id: e.entry_id,
                    current_revision: cur,
                });
            }
        }
        if self.lose_next_push_response.replace(false) {
            return Err(TeamsError::Network("timeout".into()));
        }
        Ok(resp)
    }

    async fn ingest_audit(
        &self,
        _team: Uuid,
        req: IngestAuditRequest,
    ) -> ClientResult<IngestAuditResponse> {
        let mut st = self.state.borrow_mut();
        self.audit_calls.set(self.audit_calls.get() + 1);
        if st.audit_quota_full {
            return Err(TeamsError::Api {
                status: 403,
                error: ApiError {
                    code: ErrorCode::AuditQuotaExceeded,
                    message: "audit storage is full".into(),
                },
            });
        }
        let mut resp = IngestAuditResponse {
            accepted: vec![],
            duplicates: vec![],
        };
        for ev in req.events {
            if st.audit_seen.contains(&ev.event_id) {
                resp.duplicates.push(ev.event_id);
                continue;
            }
            if ev.seq != st.next_audit_seq {
                return Err(TeamsError::Api {
                    status: 409,
                    error: ApiError {
                        code: ErrorCode::AuditChainBroken,
                        message: "gap".into(),
                    },
                });
            }
            st.next_audit_seq += 1;
            st.audit_seen.insert(ev.event_id);
            resp.accepted.push(ev.event_id);
            st.audit_stored.push(ev);
        }
        Ok(resp)
    }
}

pub struct Fixture {
    pub _dir: tempfile::TempDir,
    pub store: TeamsStore,
    pub team: Uuid,
    pub me: FakeCodec,
    pub other: FakeCodec,
    pub server: FakeServer,
}

pub fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let config = AppConfig {
        database_path: dir.path().join("test.db"),
        ..Default::default()
    };
    let store = TeamsStore::open(&config).unwrap();
    let team = Uuid::new_v4();
    let me = FakeCodec::new(Uuid::new_v4());
    store
        .upsert_team(&TeamLocal {
            team_id: team,
            server_url: "https://teams.example.com".into(),
            account_id: Uuid::new_v4(),
            device_id: me.device,
            trust_root_ed25519: Fixed([5u8; 32]),
            last_pulled_revision: 0,
            created_at: Utc::now(),
        })
        .unwrap();
    Fixture {
        _dir: dir,
        store,
        team,
        me,
        other: FakeCodec::new(Uuid::new_v4()),
        server: FakeServer::default(),
    }
}

pub fn conn(name: &str) -> VaultPayload {
    VaultPayload::Connection(ConnectionRecord {
        name: name.into(),
        host: format!("{name}.example.com"),
        user: "ops".into(),
        port: 22,
        bastion: None,
        bastion_user: None,
        use_kerberos: false,
        tags: vec![],
        notes: None,
    })
}

pub fn conn_name(p: &VaultPayload) -> String {
    match p {
        VaultPayload::Connection(c) => c.name.clone(),
        other => panic!("not a connection: {other:?}"),
    }
}
