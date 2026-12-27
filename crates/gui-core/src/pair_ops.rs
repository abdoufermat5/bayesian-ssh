use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use anyhow::{Result, anyhow};
use chrono::{DateTime, Duration, Utc};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

const NONCE_LEN: usize = 12;
const MAX_AUDIT_EVENTS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PeerRole {
    ReadOnly,
    CoPilot { expires_at: DateTime<Utc> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairPeer {
    pub device_id: Uuid,
    pub display_name: String,
    pub role: PeerRole,
    pub verified_pqc: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairOpsState {
    pub room_id: Option<String>,
    pub relay_url: String,
    pub active: bool,
    pub peers: Vec<PairPeer>,
    pub audit_events: Vec<String>,
}

/// Host-side E2E-encrypted Pair Ops session using a zeroized 256-bit
/// AES-256-GCM session key. Peers are strictly ReadOnly by default and
/// input grants are always time-bounded and instantly revocable.
pub struct PairOpsSession {
    key: Zeroizing<[u8; 32]>,
    state: PairOpsState,
}

impl Default for PairOpsSession {
    fn default() -> Self {
        Self::new("wss://relay.bssh.local/pair")
    }
}

impl PairOpsSession {
    pub fn new(relay_url: impl Into<String>) -> Self {
        let mut raw_key = [0u8; 32];
        OsRng.fill_bytes(&mut raw_key);
        Self {
            key: Zeroizing::new(raw_key),
            state: PairOpsState {
                room_id: None,
                relay_url: relay_url.into(),
                active: false,
                peers: Vec::new(),
                audit_events: Vec::new(),
            },
        }
    }

    pub fn state(&self) -> &PairOpsState {
        &self.state
    }

    pub fn start_room(&mut self) -> String {
        let room_id = format!("pair-{}", &Uuid::new_v4().to_string()[..8]);
        self.state.room_id = Some(room_id.clone());
        self.state.active = true;
        self.append_audit(format!("Room {room_id} opened (E2E AES-256-GCM)"));
        room_id
    }

    pub fn add_peer(
        &mut self,
        device_id: Uuid,
        display_name: impl Into<String>,
        verified_pqc: bool,
    ) {
        let name = display_name.into();
        if let Some(existing) = self
            .state
            .peers
            .iter_mut()
            .find(|p| p.device_id == device_id)
        {
            existing.display_name = name;
            existing.verified_pqc = verified_pqc;
            existing.role = PeerRole::ReadOnly;
            return;
        }
        self.state.peers.push(PairPeer {
            device_id,
            display_name: name.clone(),
            role: PeerRole::ReadOnly,
            verified_pqc,
        });
        self.append_audit(format!("Peer '{name}' joined as ReadOnly"));
    }

    pub fn grant_input(&mut self, device_id: Uuid, duration: Duration) -> bool {
        let Some(peer) = self
            .state
            .peers
            .iter_mut()
            .find(|p| p.device_id == device_id)
        else {
            return false;
        };
        let expires_at = Utc::now() + duration;
        let name = peer.display_name.clone();
        peer.role = PeerRole::CoPilot { expires_at };
        self.append_audit(format!(
            "Granted CoPilot input to '{name}' until {}",
            expires_at.format("%H:%M:%S UTC")
        ));
        true
    }

    pub fn revoke_all_input(&mut self) {
        let mut revoked = 0usize;
        for peer in &mut self.state.peers {
            if matches!(peer.role, PeerRole::CoPilot { .. }) {
                peer.role = PeerRole::ReadOnly;
                revoked += 1;
            }
        }
        self.append_audit(format!(
            "Revoked all CoPilot input grants ({revoked} reset to ReadOnly)"
        ));
    }

    pub fn can_peer_write(&self, device_id: Uuid) -> bool {
        self.state
            .peers
            .iter()
            .find(|p| p.device_id == device_id)
            .is_some_and(|p| match p.role {
                PeerRole::ReadOnly => false,
                PeerRole::CoPilot { expires_at } => Utc::now() < expires_at,
            })
    }

    /// Encrypts `plaintext` into `[nonce: 12][aes256gcm_ciphertext_and_tag]`.
    pub fn seal_frame(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let cipher = Aes256Gcm::new_from_slice(self.key.as_ref())
            .map_err(|e| anyhow!("invalid AES-256-GCM key: {e}"))?;
        let mut nonce_bytes = [0u8; NONCE_LEN];
        OsRng.fill_bytes(&mut nonce_bytes);
        let nonce = Nonce::from_slice(&nonce_bytes);
        let ciphertext = cipher
            .encrypt(nonce, plaintext)
            .map_err(|e| anyhow!("pair-ops frame encryption failed: {e}"))?;

        let mut frame = Vec::with_capacity(NONCE_LEN + ciphertext.len());
        frame.extend_from_slice(&nonce_bytes);
        frame.extend_from_slice(&ciphertext);
        Ok(frame)
    }

    /// Decrypts and authenticates `[nonce: 12][aes256gcm_ciphertext_and_tag]`.
    pub fn open_frame(&self, frame: &[u8]) -> Result<Vec<u8>> {
        if frame.len() < NONCE_LEN + 16 {
            return Err(anyhow!("pair-ops frame too short"));
        }
        let cipher = Aes256Gcm::new_from_slice(self.key.as_ref())
            .map_err(|e| anyhow!("invalid AES-256-GCM key: {e}"))?;
        let nonce = Nonce::from_slice(&frame[..NONCE_LEN]);
        cipher
            .decrypt(nonce, &frame[NONCE_LEN..])
            .map_err(|_| anyhow!("pair-ops frame authentication failed"))
    }

    pub fn append_audit(&mut self, msg: impl Into<String>) {
        let line = format!("[{}] {}", Utc::now().format("%H:%M:%S"), msg.into());
        self.state.audit_events.push(line);
        if self.state.audit_events.len() > MAX_AUDIT_EVENTS {
            let excess = self.state.audit_events.len() - MAX_AUDIT_EVENTS;
            self.state.audit_events.drain(..excess);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_seal_open_roundtrip_and_tamper_rejection() {
        let session = PairOpsSession::new("wss://relay.example/pair");
        let plaintext = b"kubectl get pods -n prod";
        let mut frame = session.seal_frame(plaintext).expect("seal ok");
        let opened = session.open_frame(&frame).expect("open ok");
        assert_eq!(opened, plaintext);

        let last = frame.len() - 1;
        frame[last] ^= 0xAA;
        assert!(session.open_frame(&frame).is_err());
    }

    #[test]
    fn peer_defaults_readonly_timed_grant_and_instant_revoke() {
        let mut session = PairOpsSession::new("wss://relay.example/pair");
        let peer_id = Uuid::new_v4();
        session.add_peer(peer_id, "sre-oncall", true);
        assert!(!session.can_peer_write(peer_id));

        assert!(session.grant_input(peer_id, Duration::minutes(5)));
        assert!(session.can_peer_write(peer_id));

        session.revoke_all_input();
        assert!(!session.can_peer_write(peer_id));

        // Expired grant must fail closed.
        assert!(session.grant_input(peer_id, Duration::seconds(-5)));
        assert!(!session.can_peer_write(peer_id));
    }
}
