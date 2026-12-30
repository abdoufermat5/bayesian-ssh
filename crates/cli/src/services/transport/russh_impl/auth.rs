use std::io::{IsTerminal, Write};
use std::sync::Arc;

use anyhow::{Result, anyhow};
use russh::client::{Handle, KeyboardInteractiveAuthResponse, Prompt};
use russh::keys::PrivateKeyWithHashAlg;
use tracing::{debug, info};
use zeroize::Zeroizing;

use super::RusshTransport;
use super::handler::ClientHandler;
use crate::models::Connection;
use crate::services::auth;
use crate::services::credentials::CredentialStore;
use crate::services::transport::types::{CertAuth, TransportError};

impl RusshTransport {
    /// Try public-key (unencrypted and, interactively, encrypted), ssh-agent,
    /// stored password, password prompt, then keyboard-interactive auth.
    pub(super) async fn authenticate(
        &self,
        handle: &mut Handle<ClientHandler>,
        conn: &Connection,
    ) -> Result<bool, TransportError> {
        self.authenticate_with(handle, conn, false).await
    }

    /// Like [`Self::authenticate`]. With `non_interactive` it never prompts:
    /// stored passwords are still used (from the unlocked vault via
    /// `BSSH_CREDENTIAL_PASSPHRASE` / process cache), while keys and agent
    /// remain available. When none work it returns an error that says what to
    /// do instead of asking for a password.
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
        let mut encrypted_keys = Vec::new();
        let candidate_paths = {
            let conn_clone = conn.clone();
            let auth_cfg = self.config.auth.clone();
            tokio::task::spawn_blocking(move || auth::candidate_key_paths(&conn_clone, &auth_cfg))
                .await
                .map_err(|e| TransportError::Permanent(anyhow!("key discovery task: {e}")))?
        };
        for path in candidate_paths {
            let path_for_load = path.clone();
            let loaded = tokio::task::spawn_blocking(move || {
                auth::try_load_key_no_passphrase(&path_for_load)
            })
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("key load task: {e}")))?;
            match loaded {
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
                Ok(None) => {
                    debug!("Key {path:?} is encrypted; will try later if interactive");
                    encrypted_keys.push(path);
                }
                Err(e) => debug!("Could not load key {path:?}: {e}"),
            }
        }
        let (agent_ok, tried_agent) = self.authenticate_agent(handle, user, rsa_hash).await;
        if agent_ok {
            return Ok(true);
        }

        let allow_prompt = !non_interactive && std::io::stdin().is_terminal();

        // Encrypted keys: try agent first (it may already hold the key), then
        // prompt for a passphrase only in an interactive session.
        if allow_prompt {
            for path in encrypted_keys {
                let prompt = format!("Enter passphrase for key '{}': ", path.display());
                let pass = tokio::task::spawn_blocking(move || rpassword::prompt_password(prompt))
                    .await
                    .map_err(|e| TransportError::Permanent(anyhow!("key passphrase prompt: {e}")))?
                    .map_err(|e| {
                        TransportError::Permanent(anyhow!("key passphrase prompt: {e}"))
                    })?;
                let pass = Zeroizing::new(pass);
                if pass.is_empty() {
                    continue;
                }
                let path_for_decrypt = path.clone();
                let pass_for_decrypt = Zeroizing::new(pass.as_str().to_owned());
                let decrypted = tokio::task::spawn_blocking(move || {
                    auth::load_key_with_passphrase(&path_for_decrypt, &pass_for_decrypt)
                })
                .await
                .map_err(|e| TransportError::Permanent(anyhow!("key decrypt task: {e}")))?;
                match decrypted {
                    Ok(key) => {
                        debug!("Trying encrypted pubkey auth with {path:?}");
                        tried_keys += 1;
                        let key = PrivateKeyWithHashAlg::new(Arc::new(key), rsa_hash);
                        if handle
                            .authenticate_publickey(user, key)
                            .await
                            .map_err(|e| TransportError::Permanent(anyhow!("{e}")))?
                            .success()
                        {
                            info!("Authenticated with encrypted key {path:?}");
                            return Ok(true);
                        }
                        debug!("Encrypted key {path:?} rejected");
                    }
                    Err(e) => debug!("Could not decrypt key {path:?}: {e}"),
                }
            }
        }

        // Stored password from the per-environment encrypted credential vault.
        // `allow_prompt` controls unlocking with an interactive vault
        // passphrase; a passphrase supplied via env/cache works even in
        // non-interactive mode.
        let store = CredentialStore::new(&self.config);
        let lookup_conn = conn.clone();
        let has_credential = store.has_credential(conn.id);
        let stored_password =
            tokio::task::spawn_blocking(move || store.password_for(&lookup_conn, allow_prompt))
                .await
                .map_err(|e| TransportError::Permanent(anyhow!("credential lookup task: {e}")))?
                .map_err(|e| TransportError::Permanent(anyhow!("{e}")))?;

        if let Some(pw) = stored_password {
            debug!("Trying stored password for {user}@{}", conn.host);
            let password_ok = match handle.authenticate_password(user, pw.as_str()).await {
                Ok(res) => res.success(),
                Err(e) => return Err(TransportError::Permanent(anyhow!("{e}"))),
            };
            if password_ok {
                info!(
                    "Authenticated with stored password for {user}@{}",
                    conn.host
                );
                return Ok(true);
            }
            // Servers commonly expose only keyboard-interactive even though it
            // asks a single "Password:" question. Answer it with the stored
            // password, but never feed it to OTP/verification prompts.
            if self
                .authenticate_keyboard_interactive(handle, user, Some(pw.as_str()), false)
                .await?
            {
                info!(
                    "Authenticated with stored password (keyboard-interactive) for {user}@{}",
                    conn.host
                );
                return Ok(true);
            }
            return Err(TransportError::Permanent(anyhow!(
                "stored password for {user}@{} was rejected by the server; \
                 update it with `bssh credentials set`",
                conn.host
            )));
        }

        if non_interactive {
            if has_credential {
                return Err(TransportError::Permanent(anyhow!(
                    "{}",
                    crate::services::credentials::MISSING_STORED_PASSWORD_ERROR
                )));
            }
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
        let pw = Zeroizing::new(pw);
        let password_ok = match handle.authenticate_password(user, pw.as_str()).await {
            Ok(res) => res.success(),
            Err(e) => return Err(TransportError::Permanent(anyhow!("{e}"))),
        };
        if password_ok {
            return Ok(true);
        }
        self.authenticate_keyboard_interactive(handle, user, Some(pw.as_str()), true)
            .await
    }

    /// Run keyboard-interactive authentication.
    ///
    /// With `interactive == false` the supplied password is only used to
    /// answer plain password prompts; any other prompt (OTP, passcode,
    /// echo) stops the attempt instead of leaking the password. With
    /// `interactive == true`, other prompts are shown to the user.
    async fn authenticate_keyboard_interactive(
        &self,
        handle: &mut Handle<ClientHandler>,
        user: &str,
        password: Option<&str>,
        interactive: bool,
    ) -> Result<bool, TransportError> {
        let mut response = match handle
            .authenticate_keyboard_interactive_start(user, None::<String>)
            .await
        {
            Ok(r) => r,
            Err(e) => {
                debug!("keyboard-interactive start failed: {e}");
                return Ok(false);
            }
        };
        for _round in 0..8 {
            match response {
                KeyboardInteractiveAuthResponse::Success => return Ok(true),
                KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
                KeyboardInteractiveAuthResponse::InfoRequest {
                    name: _,
                    instructions: _,
                    prompts,
                } => {
                    let answers = if interactive {
                        self.answer_interactive_prompts(prompts, password).await?
                    } else {
                        answer_password_prompts(prompts, password)?
                    };
                    response = handle
                        .authenticate_keyboard_interactive_respond(answers)
                        .await
                        .map_err(|e| TransportError::Permanent(anyhow!("{e}")))?;
                }
            }
        }
        debug!("keyboard-interactive exceeded prompt rounds");
        Ok(false)
    }

    async fn answer_interactive_prompts(
        &self,
        prompts: Vec<Prompt>,
        password: Option<&str>,
    ) -> Result<Vec<String>, TransportError> {
        let mut answers = Vec::with_capacity(prompts.len());
        for prompt in prompts {
            if prompt.prompt.is_empty() && !prompt.echo {
                answers.push(String::new());
                continue;
            }
            if !prompt.echo
                && is_password_prompt(&prompt.prompt)
                && let Some(pw) = password
            {
                answers.push(pw.to_owned());
                continue;
            }
            let label = if prompt.prompt.ends_with(' ') {
                prompt.prompt.clone()
            } else {
                format!("{}: ", prompt.prompt.trim_end_matches(':').trim_end())
            };
            let echo = prompt.echo;
            let answer = tokio::task::spawn_blocking(move || -> std::io::Result<String> {
                if echo {
                    print!("{label}");
                    std::io::stdout().flush()?;
                    let mut line = String::new();
                    std::io::stdin().read_line(&mut line)?;
                    while line.ends_with('\n') || line.ends_with('\r') {
                        line.pop();
                    }
                    Ok(line)
                } else {
                    rpassword::prompt_password(label)
                }
            })
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("keyboard-interactive prompt: {e}")))?
            .map_err(|e| TransportError::Permanent(anyhow!("keyboard-interactive prompt: {e}")))?;
            answers.push(answer);
        }
        Ok(answers)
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

fn is_password_prompt(prompt: &str) -> bool {
    let lower = prompt.to_ascii_lowercase();
    !lower.contains("passphrase")
        && !lower.contains("one-time")
        && !lower.contains("passcode")
        && !lower.contains("verification")
        && !lower.contains("authentication code")
        && !lower.contains("security code")
        && !lower.contains("otp")
        && !lower.contains("2fa")
        && !lower.contains("mfa")
        && !lower.contains("duo")
        && !lower.contains("new password")
        && lower.contains("password")
}

fn answer_password_prompts(
    prompts: Vec<Prompt>,
    password: Option<&str>,
) -> Result<Vec<String>, TransportError> {
    if prompts.is_empty() {
        return Ok(Vec::new());
    }
    let Some(password) = password else {
        return Err(TransportError::Permanent(anyhow!(
            "keyboard-interactive requires user input"
        )));
    };
    let mut answers = Vec::with_capacity(prompts.len());
    for prompt in &prompts {
        if prompt.prompt.is_empty() && !prompt.echo {
            answers.push(String::new());
            continue;
        }
        if prompt.echo || !is_password_prompt(&prompt.prompt) {
            return Err(TransportError::Permanent(anyhow!(
                "server asked for interactive verification, not a password"
            )));
        }
        answers.push(password.to_owned());
    }
    Ok(answers)
}
