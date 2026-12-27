//! Async E2E-encrypted Pair Ops WebSocket client for `bssh-gui-core`.
//!
//! Uses a blind relay HTTP+WebSocket contract where the relay never sees
//! plaintext terminal output, peer input, or session keys. Room keys are
//! wrapped per peer with hybrid ML-KEM-768 + X25519 envelopes (v2), and every
//! wire frame is authenticated and encrypted with AES-256-GCM.

mod crypto;
mod transport;

pub use crypto::{
    PairWireMessage, open_wire_message, seal_wire_message, unwrap_room_key_from_b64,
    wrap_room_key_for_peer,
};

use std::sync::{Arc, Mutex, OnceLock};

use bayesian_ssh::services::pqc::envelope::{HybridRecipientKeypair, HybridRecipientPublicKey};
use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

use self::transport::{ActiveTransport, delete_room_http, run_host_flow, run_join_flow};
use crate::events::{CoreEvent, EventBus, ToastLevel};
use crate::pair_ops::{PairPeer, PeerRole};

const MAX_AUDIT_EVENTS: usize = 200;

static PAIR_RUNTIME: OnceLock<Option<tokio::runtime::Runtime>> = OnceLock::new();

fn pair_runtime() -> Option<&'static tokio::runtime::Runtime> {
    PAIR_RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .thread_name("bssh-pair-client")
                .build()
                .ok()
        })
        .as_ref()
}

/// Live connection status for the Pair Ops relay client.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PairConnectionStatus {
    #[default]
    Disconnected,
    Connecting,
    Connected {
        room_id: String,
        is_host: bool,
    },
    Error(String),
}

/// Configuration for connecting to a Pair Ops blind relay room.
#[derive(Debug, Clone)]
pub struct PairClientConfig {
    pub relay_url: String,
    pub team_id: Uuid,
    pub bearer_token: String,
    pub device_id: Uuid,
    pub display_name: String,
}

pub(super) struct PairClientInner {
    pub(super) bus: EventBus,
    pub(super) status: PairConnectionStatus,
    pub(super) room_id: Option<String>,
    pub(super) peers: Vec<PairPeer>,
    pub(super) audit_events: Vec<String>,
    pub(super) transport: Option<ActiveTransport>,
    pub(super) generation: u64,
}

impl PairClientInner {
    pub(super) fn append_audit(&mut self, msg: impl Into<String>) {
        let line = format!("[{}] {}", Utc::now().format("%H:%M:%S"), msg.into());
        self.audit_events.push(line);
        if self.audit_events.len() > MAX_AUDIT_EVENTS {
            let excess = self.audit_events.len() - MAX_AUDIT_EVENTS;
            self.audit_events.drain(..excess);
        }
    }

    fn register_peer(&mut self, device_id: Uuid, display_name: String, verified_pqc: bool) {
        if let Some(existing) = self.peers.iter_mut().find(|p| p.device_id == device_id) {
            existing.display_name = display_name;
            existing.verified_pqc = verified_pqc;
            existing.role = PeerRole::ReadOnly;
            return;
        }
        self.peers.push(PairPeer {
            device_id,
            display_name: display_name.clone(),
            role: PeerRole::ReadOnly,
            verified_pqc,
        });
        self.append_audit(format!("Peer '{display_name}' joined as ReadOnly"));
    }

    fn apply_grant(&mut self, device_id: Uuid, expires_at: DateTime<Utc>) -> bool {
        let Some(peer) = self.peers.iter_mut().find(|p| p.device_id == device_id) else {
            return false;
        };
        let name = peer.display_name.clone();
        peer.role = PeerRole::CoPilot { expires_at };
        self.append_audit(format!(
            "Granted CoPilot input to '{name}' until {}",
            expires_at.format("%H:%M:%S UTC")
        ));
        true
    }

    fn apply_revoke_all(&mut self) -> usize {
        let mut revoked = 0usize;
        for peer in &mut self.peers {
            if matches!(peer.role, PeerRole::CoPilot { .. }) {
                peer.role = PeerRole::ReadOnly;
                revoked += 1;
            }
        }
        self.append_audit(format!(
            "Revoked all CoPilot input grants ({revoked} reset to ReadOnly)"
        ));
        revoked
    }

    fn can_peer_write_at(&self, device_id: Uuid, now: DateTime<Utc>) -> bool {
        self.peers
            .iter()
            .find(|p| p.device_id == device_id)
            .is_some_and(|p| match p.role {
                PeerRole::ReadOnly => false,
                PeerRole::CoPilot { expires_at } => now < expires_at,
            })
    }

    /// Processes a decrypted wire message, enforcing ReadOnly default, timed CoPilot grants,
    /// and instant revocation. Returns accepted peer input bytes when authorized.
    pub(super) fn handle_wire_message(
        &mut self,
        msg: PairWireMessage,
        now: DateTime<Utc>,
    ) -> Option<Vec<u8>> {
        match msg {
            PairWireMessage::PeerJoined {
                device_id,
                display_name,
                verified_pqc,
            } => {
                self.register_peer(device_id, display_name, verified_pqc);
                None
            }
            PairWireMessage::GrantInput {
                device_id,
                expires_at,
            } => {
                self.apply_grant(device_id, expires_at);
                None
            }
            PairWireMessage::RevokeAllInput => {
                self.apply_revoke_all();
                None
            }
            PairWireMessage::PeerInput { device_id, data } => {
                if self.can_peer_write_at(device_id, now) {
                    Some(data)
                } else {
                    self.append_audit(format!(
                        "Rejected unauthorized PeerInput from {device_id} (ReadOnly or expired)"
                    ));
                    None
                }
            }
            PairWireMessage::TerminalOutput { data } => Some(data),
        }
    }
}

/// Thread-safe handle to the async Pair Ops E2E WebSocket client.
#[derive(Clone)]
pub struct PairClientHandle {
    pub(super) inner: Arc<Mutex<PairClientInner>>,
}

impl PairClientHandle {
    pub fn new(bus: EventBus) -> Self {
        Self {
            inner: Arc::new(Mutex::new(PairClientInner {
                bus,
                status: PairConnectionStatus::Disconnected,
                room_id: None,
                peers: Vec::new(),
                audit_events: Vec::new(),
                transport: None,
                generation: 0,
            })),
        }
    }

    pub fn status(&self) -> PairConnectionStatus {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .status
            .clone()
    }

    pub fn room_id(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .room_id
            .clone()
    }

    pub fn peers(&self) -> Vec<PairPeer> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .peers
            .clone()
    }

    pub fn audit_events(&self) -> Vec<String> {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .audit_events
            .clone()
    }

    pub fn host_room(
        &self,
        cfg: PairClientConfig,
        peer_pubkeys: Vec<(Uuid, HybridRecipientPublicKey)>,
    ) {
        self.disconnect();
        let Some(rt) = pair_runtime() else {
            self.set_error("Failed to initialize Pair Ops async runtime");
            return;
        };
        let generation = self.begin_connecting("Creating encrypted Pair Ops room...");
        let handle = self.clone();
        rt.spawn(async move {
            if let Err(err) = run_host_flow(handle.clone(), generation, cfg, peer_pubkeys).await {
                handle.fail_if_current(generation, format!("Host room failed: {err}"));
            }
        });
    }

    pub fn join_room(
        &self,
        cfg: PairClientConfig,
        room_id: Uuid,
        local_keypair: HybridRecipientKeypair,
    ) {
        self.disconnect();
        let Some(rt) = pair_runtime() else {
            self.set_error("Failed to initialize Pair Ops async runtime");
            return;
        };
        let generation = self.begin_connecting(format!("Joining Pair Ops room {room_id}..."));
        let handle = self.clone();
        rt.spawn(async move {
            if let Err(err) =
                run_join_flow(handle.clone(), generation, cfg, room_id, local_keypair).await
            {
                handle.fail_if_current(generation, format!("Join room failed: {err}"));
            }
        });
    }

    pub fn send_terminal_output(&self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(transport) = &guard.transport {
            let _ = transport
                .tx
                .send(PairWireMessage::TerminalOutput { data: bytes });
        }
    }

    pub fn grant_input(&self, peer_id: Uuid, duration: Duration) {
        let expires_at = Utc::now() + duration;
        let bus = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if guard.apply_grant(peer_id, expires_at)
                && let Some(transport) = &guard.transport
            {
                let _ = transport.tx.send(PairWireMessage::GrantInput {
                    device_id: peer_id,
                    expires_at,
                });
            }
            guard.bus.clone()
        };
        bus.emit(CoreEvent::PairOpsUpdated);
    }

    pub fn revoke_all_input(&self) {
        let bus = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.apply_revoke_all();
            if let Some(transport) = &guard.transport {
                let _ = transport.tx.send(PairWireMessage::RevokeAllInput);
            }
            guard.bus.clone()
        };
        bus.emit(CoreEvent::PairOpsUpdated);
    }

    pub fn disconnect(&self) {
        let (cleanup, bus) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.generation = guard.generation.wrapping_add(1);
            let mut cleanup = None;
            if let Some(mut transport) = guard.transport.take() {
                if let Some(shutdown) = transport.shutdown.take() {
                    let _ = shutdown.send(());
                }
                cleanup = transport.cleanup.take();
            }
            if !matches!(guard.status, PairConnectionStatus::Disconnected) {
                guard.append_audit("Disconnected from Pair Ops relay");
            }
            guard.status = PairConnectionStatus::Disconnected;
            guard.room_id = None;
            for peer in &mut guard.peers {
                peer.role = PeerRole::ReadOnly;
            }
            (cleanup, guard.bus.clone())
        };
        if let Some(c) = cleanup
            && let Some(rt) = pair_runtime()
        {
            rt.spawn(async move {
                let _ = delete_room_http(&c.http_base, c.team_id, c.room_id, &c.bearer_token).await;
            });
        }
        bus.emit(CoreEvent::PairOpsUpdated);
    }

    fn begin_connecting(&self, audit_msg: impl Into<String>) -> u64 {
        let (generation, bus) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.generation = guard.generation.wrapping_add(1);
            guard.status = PairConnectionStatus::Connecting;
            guard.peers.clear();
            guard.append_audit(audit_msg);
            (guard.generation, guard.bus.clone())
        };
        bus.emit(CoreEvent::PairOpsUpdated);
        generation
    }

    fn set_error(&self, msg: impl Into<String>) {
        let msg = msg.into();
        let bus = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.append_audit(msg.clone());
            guard.status = PairConnectionStatus::Error(msg.clone());
            guard.bus.clone()
        };
        bus.emit(CoreEvent::Toast {
            level: ToastLevel::Error,
            message: msg,
        });
        bus.emit(CoreEvent::PairOpsUpdated);
    }

    fn fail_if_current(&self, generation: u64, msg: String) {
        let bus = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if guard.generation != generation {
                return;
            }
            guard.transport = None;
            guard.room_id = None;
            guard.append_audit(msg.clone());
            guard.status = PairConnectionStatus::Error(msg.clone());
            guard.bus.clone()
        };
        bus.emit(CoreEvent::Toast {
            level: ToastLevel::Error,
            message: msg,
        });
        bus.emit(CoreEvent::PairOpsUpdated);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readonly_default_timed_grant_and_instant_revoke_enforcement() {
        let bus = EventBus::new();
        let handle = PairClientHandle::new(bus);
        let peer_id = Uuid::new_v4();
        let now = Utc::now();

        {
            let mut inner = handle.inner.lock().expect("lock");
            inner.handle_wire_message(
                PairWireMessage::PeerJoined {
                    device_id: peer_id,
                    display_name: "oncall-sre".into(),
                    verified_pqc: true,
                },
                now,
            );
            assert!(
                inner
                    .handle_wire_message(
                        PairWireMessage::PeerInput {
                            device_id: peer_id,
                            data: b"ls\n".to_vec(),
                        },
                        now,
                    )
                    .is_none()
            );

            let expires = now + Duration::minutes(5);
            inner.handle_wire_message(
                PairWireMessage::GrantInput {
                    device_id: peer_id,
                    expires_at: expires,
                },
                now,
            );
            assert_eq!(
                inner.handle_wire_message(
                    PairWireMessage::PeerInput {
                        device_id: peer_id,
                        data: b"whoami\n".to_vec(),
                    },
                    now + Duration::seconds(10),
                ),
                Some(b"whoami\n".to_vec())
            );
            assert!(
                inner
                    .handle_wire_message(
                        PairWireMessage::PeerInput {
                            device_id: peer_id,
                            data: b"id\n".to_vec(),
                        },
                        expires + Duration::seconds(1),
                    )
                    .is_none()
            );

            inner.handle_wire_message(PairWireMessage::RevokeAllInput, now);
            assert!(!inner.can_peer_write_at(peer_id, now));
        }

        let peers = handle.peers();
        assert_eq!(peers.len(), 1);
        assert_eq!(peers[0].role, PeerRole::ReadOnly);
    }
}
