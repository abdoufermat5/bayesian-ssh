use std::sync::Arc;

use anyhow::{Result, anyhow};
use russh::client::Handle;
use russh::keys::PrivateKeyWithHashAlg;
use tracing::{debug, info};

use super::RusshTransport;
use super::handler::ClientHandler;
use crate::models::Connection;
use crate::services::auth;
use crate::services::transport::types::{CertAuth, TransportError};

impl RusshTransport {
    /// Try public-key (unencrypted), ssh-agent, then password auth.
    pub(super) async fn authenticate(
        &self,
        handle: &mut Handle<ClientHandler>,
        conn: &Connection,
    ) -> Result<bool, TransportError> {
        self.authenticate_with(handle, conn, false).await
    }

    /// Like [`Self::authenticate`]. With `non_interactive` it never prompts: when keys and
    /// agent fail it returns an error that says what to do instead of asking for a password.
    pub(super) async fn authenticate_with(
        &self,
        handle: &mut Handle<ClientHandler>,
        conn: &Connection,
        non_interactive: bool,
    ) -> Result<bool, TransportError> {
        let user = &conn.user;
        // Sign with SHA-2 for RSA keys when the server advertises it; `None`
        // falls back to legacy ssh-rsa (SHA-1). Ignored for non-RSA keys.
        let rsa_hash = handle
            .best_supported_rsa_hash()
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("{e}")))?
            .flatten();
        let mut tried_keys = 0usize;
        for path in auth::candidate_key_paths(conn, &self.config.auth) {
            match auth::try_load_key_no_passphrase(&path) {
                Ok(Some(key)) => {
                    debug!("Trying pubkey auth with {path:?}");
                    tried_keys += 1;
                    let key = PrivateKeyWithHashAlg::new(Arc::new(key), rsa_hash);
                    if handle
                        .authenticate_publickey(user, key)
                        .await
                        .map_err(|e| TransportError::Permanent(anyhow!("{e}")))?
                        .success()
                    {
                        info!("Authenticated with key {path:?}");
                        return Ok(true);
                    }
                    debug!("Key {path:?} rejected");
                }
                Ok(None) => debug!("Key {path:?} is encrypted, skipping"),
                Err(e) => debug!("Could not load key {path:?}: {e}"),
            }
        }
        let (agent_ok, tried_agent) = self.authenticate_agent(handle, user, rsa_hash).await;
        if agent_ok {
            return Ok(true);
        }
        if non_interactive {
            return Err(TransportError::Permanent(anyhow!(
                "needs interactive auth; use a key or ssh-agent \
                 (tried {tried_keys} key file(s) and {tried_agent} agent identity(ies) \
                 for {user}@{})",
                conn.host
            )));
        }
        // Password fallback. The prompt blocks on the TTY, so keep it off the
        // async worker threads; wipe our copy of the password once sent.
        let prompt = format!("{}@{}'s password: ", user, conn.host);
        let pw = tokio::task::spawn_blocking(move || rpassword::prompt_password(prompt))
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("password prompt: {e}")))?
            .map_err(|e| TransportError::Permanent(anyhow!("password prompt: {e}")))?;
        let pw = zeroize::Zeroizing::new(pw);
        handle
            .authenticate_password(user, pw.as_str())
            .await
            .map(|res| res.success())
            .map_err(|e| TransportError::Permanent(anyhow!("{e}")))
    }

    /// Offer the ssh-agent's identities one by one. Returns `(authenticated, identities
    /// tried)`. Any agent problem (no socket, refused, protocol error) counts as "no
    /// identities": the caller moves on to the next method.
    #[cfg(unix)]
    async fn authenticate_agent(
        &self,
        handle: &mut Handle<ClientHandler>,
        user: &str,
        rsa_hash: Option<russh::keys::HashAlg>,
    ) -> (bool, usize) {
        use russh::keys::agent::AgentIdentity;
        use russh::keys::agent::client::AgentClient;

        if !self.config.auth.use_agent {
            return (false, 0);
        }
        let Some(sock) = auth::agent_socket_path(&self.config.auth) else {
            debug!("No ssh-agent socket (SSH_AUTH_SOCK unset)");
            return (false, 0);
        };
        let mut agent = match AgentClient::connect_uds(&sock).await {
            Ok(a) => a,
            Err(e) => {
                debug!("Cannot reach ssh-agent at {sock:?}: {e}");
                return (false, 0);
            }
        };
        let identities = match agent.request_identities().await {
            Ok(ids) => ids,
            Err(e) => {
                debug!("ssh-agent identity list failed: {e}");
                return (false, 0);
            }
        };
        let mut tried = 0usize;
        for identity in identities {
            tried += 1;
            let res = match identity {
                AgentIdentity::PublicKey { key, comment } => {
                    debug!("Trying agent key {comment:?}");
                    let hash = matches!(key.algorithm(), russh::keys::Algorithm::Rsa { .. })
                        .then_some(rsa_hash)
                        .flatten();
                    handle
                        .authenticate_publickey_with(user, key, hash, &mut agent)
                        .await
                }
                AgentIdentity::Certificate {
                    certificate,
                    comment,
                } => {
                    debug!("Trying agent certificate {comment:?}");
                    handle
                        .authenticate_certificate_with(user, certificate, rsa_hash, &mut agent)
                        .await
                }
            };
            match res {
                Ok(r) if r.success() => {
                    info!("Authenticated with an ssh-agent identity");
                    return (true, tried);
                }
                Ok(_) => debug!("ssh-agent identity rejected"),
                Err(e) => debug!("ssh-agent signing failed: {e}"),
            }
        }
        (false, tried)
    }

    /// ssh-agent over a Unix socket only; other platforms skip it.
    #[cfg(not(unix))]
    async fn authenticate_agent(
        &self,
        _handle: &mut Handle<ClientHandler>,
        _user: &str,
        _rsa_hash: Option<russh::keys::HashAlg>,
    ) -> (bool, usize) {
        (false, 0)
    }

    /// Authenticate with an OpenSSH certificate and its private key.
    pub(super) async fn authenticate_cert(
        handle: &mut Handle<ClientHandler>,
        user: &str,
        cert: &CertAuth,
    ) -> Result<bool, TransportError> {
        let key = russh::keys::PrivateKey::from_openssh(cert.private_key_openssh.as_bytes())
            .map_err(|e| TransportError::Permanent(anyhow!("certificate key: {e}")))?;
        let certificate = russh::keys::Certificate::from_openssh(&cert.certificate_openssh)
            .map_err(|e| TransportError::Permanent(anyhow!("certificate: {e}")))?;
        handle
            .authenticate_openssh_cert(user, Arc::new(key), certificate)
            .await
            .map(|res| res.success())
            .map_err(|e| TransportError::Permanent(anyhow!("{e}")))
    }
}
