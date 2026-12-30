// ──────────────────────────────────────────────────────────────────────────────
// Handler — processes server-side callbacks
// ──────────────────────────────────────────────────────────────────────────────

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Result, anyhow};
use russh::client;
use russh::keys::{PublicKey, PublicKeyBase64, PublicKeyOrCertificate};
use tracing::{debug, info, warn};

use super::forward::proxy_tcp_channel;
use crate::config::{AppConfig, HostKeyPolicy};
use crate::services::known_hosts;

struct RemoteForwardTarget {
    local_host: String,
    local_port: u16,
    active_conns: Arc<AtomicU32>,
}

pub(super) struct ActiveConnGuard(Arc<AtomicU32>);

impl ActiveConnGuard {
    pub(super) fn enter(counter: Arc<AtomicU32>) -> Self {
        counter.fetch_add(1, Ordering::Relaxed);
        Self(counter)
    }
}

impl Drop for ActiveConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(super) struct ClientHandler {
    config: AppConfig,
    hostname: String,
    port: u16,
    host_key_accepted: bool,
    /// No terminal output: a first-seen host key is logged, not printed.
    quiet: bool,
    /// Local target for server-initiated `forwarded-tcpip` channels (`-R`).
    remote_forward: Option<Arc<RemoteForwardTarget>>,
    /// Fires when the underlying SSH session disconnects.
    disconnect_tx: Option<tokio::sync::oneshot::Sender<String>>,
}

impl ClientHandler {
    pub(super) fn new(config: AppConfig, hostname: String, port: u16) -> Self {
        Self {
            config,
            hostname,
            port,
            host_key_accepted: false,
            quiet: false,
            remote_forward: None,
            disconnect_tx: None,
        }
    }

    pub(super) fn quiet(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }

    pub(super) fn with_remote_forward(
        mut self,
        local_host: String,
        local_port: u16,
        active_conns: Arc<AtomicU32>,
    ) -> Self {
        self.remote_forward = Some(Arc::new(RemoteForwardTarget {
            local_host,
            local_port,
            active_conns,
        }));
        self
    }

    pub(super) fn with_disconnect_tx(mut self, tx: tokio::sync::oneshot::Sender<String>) -> Self {
        self.disconnect_tx = Some(tx);
        self
    }
}

/// The host key blob to check against known_hosts.
///
/// There is no `@cert-authority` support, so a host certificate gets the same
/// treatment OpenSSH gives one with no matching CA: its embedded host key is
/// checked like a plain key. A certificate never bypasses known_hosts.
fn host_key_blob(server_key: &PublicKeyOrCertificate) -> Vec<u8> {
    match server_key {
        PublicKeyOrCertificate::PublicKey { key, .. } => key.public_key_bytes(),
        PublicKeyOrCertificate::Certificate(cert) => {
            PublicKey::from(cert.public_key().clone()).public_key_bytes()
        }
    }
}

/// What to do with the host key `check` reported, under `policy`.
///
/// Pure — no I/O, no server — so every policy × result combination is
/// testable. `@revoked` keys are refused under every policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HostKeyVerdict {
    /// Known and unchanged, or a changed key accepted because checking is off.
    Accept,
    /// First sight of the host under `accept-new`/`off`: trust and pin it.
    AcceptAndPin,
    /// Unknown host under `strict`.
    RefuseUnknown,
    /// Changed key under `strict`/`accept-new` — possibly a MITM.
    RefuseMismatch,
    /// Key marked `@revoked` in known_hosts.
    RefuseRevoked,
}

pub(super) fn host_key_verdict(
    policy: HostKeyPolicy,
    check: &known_hosts::CheckResult,
) -> HostKeyVerdict {
    use known_hosts::CheckResult as R;
    match check {
        R::KnownGood => HostKeyVerdict::Accept,
        R::Revoked { .. } => HostKeyVerdict::RefuseRevoked,
        R::Mismatch { .. } => match policy {
            HostKeyPolicy::Off => HostKeyVerdict::Accept,
            HostKeyPolicy::Strict | HostKeyPolicy::AcceptNew => HostKeyVerdict::RefuseMismatch,
        },
        R::Unknown => match policy {
            HostKeyPolicy::Strict => HostKeyVerdict::RefuseUnknown,
            HostKeyPolicy::AcceptNew | HostKeyPolicy::Off => HostKeyVerdict::AcceptAndPin,
        },
    }
}

impl client::Handler for ClientHandler {
    type Error = anyhow::Error;

    async fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let khf = known_hosts::default_path();
        let key_bytes = host_key_blob(server_public_key);
        // known_hosts stores the key *blob* type (`ssh-rsa`), whereas
        // `PublicKey::name()` reports the negotiated signature algorithm
        // (`rsa-sha2-512`). Using the latter made every stored RSA entry
        // miss, so a changed RSA host key was silently TOFU-accepted.
        let key_type = known_hosts::blob_key_type(&key_bytes)
            .ok_or_else(|| anyhow!("malformed host key blob from {}", self.hostname))?;

        let policy = self.config.transport.host_key_policy();
        let check = {
            let khf = khf.clone();
            let hostname = self.hostname.clone();
            let port = self.port;
            let key_type = key_type.to_owned();
            let key_bytes = key_bytes.clone();
            tokio::task::spawn_blocking(move || {
                known_hosts::check(&khf, &hostname, port, &key_type, &key_bytes)
            })
            .await
            .map_err(|e| anyhow!("known_hosts check task failed: {e}"))??
        };
        let verdict = host_key_verdict(policy, &check);

        match verdict {
            HostKeyVerdict::Accept => {
                if let known_hosts::CheckResult::Mismatch {
                    stored_fp,
                    remote_fp,
                } = &check
                {
                    warn!(
                        "Host key mismatch for {} (stored={stored_fp}, remote={remote_fp}) — \
                         strict_host_key_checking=off, continuing",
                        self.hostname
                    );
                } else {
                    debug!("Host key verified for {}:{}", self.hostname, self.port);
                }
                self.host_key_accepted = true;
                Ok(true)
            }
            HostKeyVerdict::AcceptAndPin => {
                let remote_fp = known_hosts::fingerprint_sha256(&key_bytes);
                // accept-new (or off): print fingerprint and persist
                if self.quiet {
                    info!(
                        "accepting new host key for {}:{} ({key_type}, {remote_fp})",
                        self.hostname, self.port
                    );
                } else {
                    eprintln!(
                        "The authenticity of host '{}:{}' can't be established.\n\
                         {key_type} key fingerprint is {}.\n\
                         Host key added to known_hosts.",
                        self.hostname, self.port, remote_fp
                    );
                }
                let hostname = self.hostname.clone();
                let port = self.port;
                let key_type = key_type.to_owned();
                tokio::task::spawn_blocking(move || {
                    known_hosts::append(&khf, &hostname, port, &key_type, &key_bytes)
                })
                .await
                .map_err(|e| anyhow!("known_hosts append task failed: {e}"))??;
                self.host_key_accepted = true;
                Ok(true)
            }
            HostKeyVerdict::RefuseUnknown => {
                let remote_fp = known_hosts::fingerprint_sha256(&key_bytes);
                Err(anyhow!(
                    "Unknown host {}:{} (fingerprint: {remote_fp})\n\
                     Refusing under strict_host_key_checking=strict.",
                    self.hostname,
                    self.port
                ))
            }
            HostKeyVerdict::RefuseMismatch => {
                let (stored_fp, remote_fp) = match &check {
                    known_hosts::CheckResult::Mismatch {
                        stored_fp,
                        remote_fp,
                    } => (stored_fp.as_str(), remote_fp.as_str()),
                    _ => ("?", "?"),
                };
                Err(anyhow!(
                    "HOST KEY CHANGED for {}:{}\n\
                     Stored  : {stored_fp}\n\
                     Remote  : {remote_fp}\n\
                     This could indicate a man-in-the-middle attack.\n\
                     Remove the old key from known_hosts if this is expected.",
                    self.hostname,
                    self.port
                ))
            }
            HostKeyVerdict::RefuseRevoked => {
                let remote_fp = match &check {
                    known_hosts::CheckResult::Revoked { remote_fp } => remote_fp.as_str(),
                    _ => "?",
                };
                Err(anyhow!(
                    "REVOKED host key presented by {}:{} (fingerprint: {remote_fp})\n\
                     The key is marked @revoked in known_hosts; refusing to connect.",
                    self.hostname,
                    self.port
                ))
            }
        }
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<russh::client::Msg>,
        connected_address: &str,
        connected_port: u32,
        originator_address: &str,
        originator_port: u32,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut russh::client::Session,
    ) -> Result<(), Self::Error> {
        let Some(target) = self.remote_forward.as_ref().map(Arc::clone) else {
            warn!(
                "Rejecting unexpected forwarded-tcpip channel from \
                 {originator_address}:{originator_port} to {connected_address}:{connected_port}"
            );
            reply
                .reject(russh::ChannelOpenFailure::AdministrativelyProhibited)
                .await;
            return Ok(());
        };

        let addr = (target.local_host.as_str(), target.local_port);
        match tokio::net::TcpStream::connect(addr).await {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                reply.accept().await;
                let guard = ActiveConnGuard::enter(Arc::clone(&target.active_conns));
                tokio::spawn(async move {
                    let _guard = guard;
                    proxy_tcp_channel(stream, channel).await;
                });
            }
            Err(e) => {
                warn!(
                    "forwarded-tcpip connect to {}:{} failed: {e}",
                    target.local_host, target.local_port
                );
                reply.reject(russh::ChannelOpenFailure::ConnectFailed).await;
            }
        }
        Ok(())
    }

    async fn disconnected(
        &mut self,
        reason: client::DisconnectReason<Self::Error>,
    ) -> Result<(), Self::Error> {
        let msg = match &reason {
            client::DisconnectReason::ReceivedDisconnect(info) => {
                format!("remote disconnected: {info:?}")
            }
            client::DisconnectReason::Error(e) => format!("connection lost: {e}"),
        };
        if let Some(tx) = self.disconnect_tx.take() {
            let _ = tx.send(msg);
        }
        match reason {
            client::DisconnectReason::ReceivedDisconnect(_) => Ok(()),
            client::DisconnectReason::Error(e) => Err(e),
        }
    }
}
