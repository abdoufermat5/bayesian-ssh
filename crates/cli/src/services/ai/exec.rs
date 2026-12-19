//! Executor for AI calls: timeouts, output caps, non-interactive auth, jailed and certified modes.
//!
//! Every call goes through `SshTransport::exec_limited` with
//! `non_interactive = true`, so a missing key or agent fails with a clear error instead of
//! prompting on a TTY an MCP server does not have.

use super::cert;
use super::cert_cache;
use super::jail;
use super::jail_caps;
use super::types::{ExecLimits, ExecMode, ExecResult, Executor};
use crate::config::AppConfig;
use crate::models::Connection;
use crate::services::credentials::{
    CredentialStore, MISSING_STORED_PASSWORD_ERROR, VAULT_LOCKED_ERROR,
};
use crate::services::transport::{
    CertAuth, ExecOptions, LimitedOutput, TransportError, execute_with_fallback,
};
use async_trait::async_trait;
use std::time::{Duration, Instant};

/// Longest wait for the TCP connect and the authentication of one call.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// Lifetime of the per-command certificate (design 7.3: single use, 2 minutes).
const CERT_TTL: Duration = Duration::from_secs(120);

/// The executor every AI tool uses. Non-interactive: never prompts on a TTY.
pub struct AiExecutor {
    config: AppConfig,
    /// Paths the read-only jail may read (`Policy::read_paths`).
    read_paths: Vec<String>,
    /// Paths the read-only jail must mask (`Policy::deny_paths`).
    deny_paths: Vec<String>,
    /// Name of this executor's `ControlMaster` directory. One MCP run (or CLI command)
    /// pays for the bastion handshake once instead of once per call.
    control_id: String,
}

/// Does a `ControlPath` of `<dir>/<40 hex characters>` fit in a Unix socket address?
#[cfg(unix)]
fn control_path_fits(dir: &std::path::Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    // `/` + `%C` (40 hex characters).
    const SOCKET_ROOM: usize = 41;
    // The smallest `sun_path` we may meet (macOS 104; Linux and the BSDs are larger).
    const LIMIT: usize = 100;
    dir.as_os_str().as_bytes().len() + SOCKET_ROOM <= LIMIT
}

impl Drop for AiExecutor {
    fn drop(&mut self) {
        // Best effort: the master outlives us for `ControlPersist`, but its sockets are
        // unreachable once the private directory is gone.
        #[cfg(unix)]
        if let Some(dir) = self.control_dir() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

impl AiExecutor {
    pub fn new(config: &AppConfig) -> Self {
        Self {
            config: config.clone(),
            read_paths: Vec::new(),
            deny_paths: Vec::new(),
            control_id: uuid::Uuid::new_v4().simple().to_string()[..8].to_string(),
        }
    }

    /// Private directory for this executor's SSH control sockets (created on first use).
    ///
    /// `ControlPath` is `<dir>/<40-character %C>`, and a Unix socket address is short
    /// (104 bytes on macOS, 108 on Linux). The `ai` dir is preferred, but a normal config
    /// path plus 41 bytes does not fit, so fall back to a short private directory under
    /// `/tmp`. `None` means connection sharing is skipped rather than broken.
    #[cfg(unix)]
    fn control_dir(&self) -> Option<std::path::PathBuf> {
        let name = format!("bssh-ai-{}-{}", std::process::id(), self.control_id);
        let mut candidates = vec![
            crate::services::ai::ai_dir(&self.config)
                .join("ssh")
                .join(&self.control_id),
        ];
        let tmp = std::path::Path::new("/tmp");
        if tmp.is_dir() {
            candidates.push(tmp.join(&name));
        }
        candidates.push(std::env::temp_dir().join(&name));
        candidates.into_iter().find(|p| control_path_fits(p))
    }

    /// Paths a jailed command may read; passed to `jail::wrap_with`.
    pub fn with_read_paths(mut self, read_paths: Vec<String>) -> Self {
        self.read_paths = read_paths;
        self
    }

    /// Paths a jailed command must not reach; passed to `jail::wrap_with`.
    pub fn with_deny_paths(mut self, deny_paths: Vec<String>) -> Self {
        self.deny_paths = deny_paths;
        self
    }

    /// What the jail is allowed to read and must mask. Bubblewrap masks the literal deny
    /// paths; Landlock cannot, so `ExecMode::JailedAsAgent` relies on the agent principal.
    fn jail_spec(&self) -> jail::JailSpec {
        jail::JailSpec {
            read_paths: self.read_paths.clone(),
            deny_paths: self.deny_paths.clone(),
        }
    }

    fn apply_agent_cert(
        conn: &Connection,
        issued: cert::IssuedCert,
        opts: &mut ExecOptions,
    ) -> Connection {
        opts.cert_auth = Some(CertAuth {
            private_key_openssh: issued.private_key_openssh,
            certificate_openssh: issued.certificate_openssh,
        });
        let mut agent_conn = conn.clone();
        agent_conn.user = cert::AGENT_PRINCIPAL.to_string();
        if conn.bastion.is_some() {
            agent_conn.bastion_user = Some(
                conn.bastion_user
                    .clone()
                    .unwrap_or_else(|| conn.user.clone()),
            );
        } else {
            agent_conn.key_path = None;
        }
        agent_conn
    }

    fn require_ca(&self, what: &str) -> anyhow::Result<()> {
        if !cert::ca_available(&self.config) {
            anyhow::bail!(
                "{what} is not supported yet: no local CA \
                 (initialise one with `bssh ai ca init`)"
            );
        }
        Ok(())
    }

    async fn agent_connection_async(
        &self,
        conn: &Connection,
        command: &str,
        opts: &mut ExecOptions,
        what: &str,
    ) -> anyhow::Result<Connection> {
        self.require_ca(what)?;
        let issued = cert_cache::issue_async(&self.config, command, CERT_TTL, None)
            .await
            .map_err(|e| anyhow::anyhow!("{what} is not supported yet: {e}"))?;
        Ok(Self::apply_agent_cert(conn, issued, opts))
    }

    fn base_exec_options(limits: &ExecLimits) -> ExecOptions {
        ExecOptions {
            timeout: Some(limits.timeout),
            max_output_bytes: Some(limits.max_output_bytes),
            connect_timeout: Some(CONNECT_TIMEOUT.min(limits.timeout.max(Duration::from_secs(1)))),
            non_interactive: true,
            cert_auth: None,
            control_dir: None,
        }
    }

    fn attach_control_dir(&self, opts: &mut ExecOptions) {
        #[cfg(unix)]
        if opts.cert_auth.is_none() {
            opts.control_dir = self.control_dir();
        }
        #[cfg(not(unix))]
        let _ = opts;
    }

    #[cfg(test)]
    fn prepare(
        &self,
        conn: &Connection,
        command: &str,
        mode: &ExecMode,
        limits: &ExecLimits,
    ) -> anyhow::Result<(Connection, String, ExecOptions)> {
        let mut opts = Self::base_exec_options(limits);
        let (conn, command, mut opts) = match mode {
            ExecMode::Plain => (conn.clone(), command.to_string(), opts),
            ExecMode::Jailed(kind) => {
                let wrapped = jail_caps::wrap_with_cached(conn, *kind, &self.jail_spec(), command)?;
                (conn.clone(), wrapped, opts)
            }
            ExecMode::JailedAsAgent(kind) => {
                let wrapped = jail_caps::wrap_with_cached(conn, *kind, &self.jail_spec(), command)?;
                self.require_ca("jailed exec")?;
                let issued = cert::issue(&self.config, &wrapped, CERT_TTL, None)
                    .map_err(|e| anyhow::anyhow!("jailed exec is not supported yet: {e}"))?;
                (
                    Self::apply_agent_cert(conn, issued, &mut opts),
                    wrapped,
                    opts,
                )
            }
            ExecMode::Certified => {
                self.require_ca("certified exec")?;
                let issued = cert::issue(&self.config, command, CERT_TTL, None)
                    .map_err(|e| anyhow::anyhow!("certified exec is not supported yet: {e}"))?;
                (
                    Self::apply_agent_cert(conn, issued, &mut opts),
                    command.to_string(),
                    opts,
                )
            }
        };
        self.attach_control_dir(&mut opts);
        Ok((conn, command, opts))
    }

    async fn prepare_async(
        &self,
        conn: &Connection,
        command: &str,
        mode: &ExecMode,
        limits: &ExecLimits,
    ) -> anyhow::Result<(Connection, String, ExecOptions)> {
        let mut opts = Self::base_exec_options(limits);
        let (conn, command, mut opts) = match mode {
            ExecMode::Plain => (conn.clone(), command.to_string(), opts),
            ExecMode::Jailed(kind) => {
                let wrapped = jail_caps::wrap_with_cached(conn, *kind, &self.jail_spec(), command)?;
                (conn.clone(), wrapped, opts)
            }
            ExecMode::JailedAsAgent(kind) => {
                let wrapped = jail_caps::wrap_with_cached(conn, *kind, &self.jail_spec(), command)?;
                let agent = self
                    .agent_connection_async(conn, &wrapped, &mut opts, "jailed exec")
                    .await?;
                (agent, wrapped, opts)
            }
            ExecMode::Certified => {
                let agent = self
                    .agent_connection_async(conn, command, &mut opts, "certified exec")
                    .await?;
                (agent, command.to_string(), opts)
            }
        };
        self.attach_control_dir(&mut opts);
        Ok((conn, command, opts))
    }
}

/// Decode as UTF-8, replacing invalid sequences. When `truncated`, a multi-byte character
/// cut in half by the cap is dropped instead of becoming U+FFFD.
fn decode(bytes: &[u8], truncated: bool) -> String {
    let bytes = if truncated {
        match std::str::from_utf8(bytes) {
            Err(e) if e.error_len().is_none() => &bytes[..e.valid_up_to()],
            _ => bytes,
        }
    } else {
        bytes
    };
    String::from_utf8_lossy(bytes).into_owned()
}

/// Map the transport's result to the contract type. `exit_code` is `None` only for a
/// timeout; a command that ended without any exit status is reported as `-1`.
pub(crate) fn to_exec_result(out: LimitedOutput, elapsed: Duration) -> ExecResult {
    let LimitedOutput {
        stdout,
        stderr,
        exit_code,
        truncated,
        timed_out,
    } = out;
    ExecResult {
        stdout: decode(&stdout, truncated),
        stderr: decode(&stderr, truncated),
        exit_code: if timed_out {
            None
        } else {
            Some(exit_code.unwrap_or(-1))
        },
        truncated,
        timed_out,
        duration_ms: u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
    }
}

#[async_trait]
impl Executor for AiExecutor {
    async fn exec(
        &self,
        conn: &Connection,
        command: &str,
        mode: ExecMode,
        limits: ExecLimits,
    ) -> anyhow::Result<ExecResult> {
        // An agent runs without a human in the loop: a team sync that moved
        // this host must be confirmed first, never followed silently.
        crate::services::pending::ensure_cleared(conn)?;
        let (conn, command, opts) = self.prepare_async(conn, command, &mode, &limits).await?;
        let started = Instant::now();
        let out = execute_with_fallback(&conn, &self.config, |transport| {
            let conn = conn.clone();
            let command = command.clone();
            let opts = opts.clone();
            Box::pin(async move { transport.exec_limited(&conn, &command, &opts).await })
        })
        .await
        .map_err(|e| match e {
            TransportError::Fallback(e) | TransportError::Permanent(e) => e,
        })
        .map_err(|e| map_ai_auth_error(&self.config, &conn, e))?;
        Ok(to_exec_result(out, started.elapsed()))
    }
}

/// Confirm stored passwords are usable without a TTY. Transport still performs
/// the actual login; this only maps vault failures onto the frozen AI strings.
/// Keys and ssh-agent stay first: a locked vault is reported only when a stored
/// credential exists and password lookup is required to explain the failure.
fn stored_password_ready(config: &AppConfig, conn: &Connection) -> anyhow::Result<()> {
    let store = CredentialStore::new(config);
    if !store.has_credential(conn.id) {
        return Ok(());
    }
    match store.password_for(conn, false) {
        Ok(_) => {
            if conn.bastion.is_some() {
                match store.bastion_password_for(conn, false) {
                    Ok(_) => Ok(()),
                    Err(e) => Err(map_vault_error(e)),
                }
            } else {
                Ok(())
            }
        }
        Err(e) => Err(map_vault_error(e)),
    }
}

fn map_vault_error(err: anyhow::Error) -> anyhow::Error {
    if is_locked_vault(&format!("{err:#}")) {
        anyhow::anyhow!("{VAULT_LOCKED_ERROR}")
    } else {
        err
    }
}

fn is_locked_vault(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("credential vault is locked")
        || lower.contains("stored credential vault is locked")
        || (lower.contains("vault") && lower.contains("locked"))
}

fn needs_password_auth(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("needs interactive auth") || lower.contains("no stored password")
}

fn map_ai_auth_error(config: &AppConfig, conn: &Connection, err: anyhow::Error) -> anyhow::Error {
    let text = format!("{err:#}");
    if is_locked_vault(&text) {
        return anyhow::anyhow!("{VAULT_LOCKED_ERROR}");
    }
    if !needs_password_auth(&text) {
        return err;
    }
    match stored_password_ready(config, conn) {
        Err(mapped) => mapped,
        Ok(()) => {
            let store = CredentialStore::new(config);
            match store.password_for(conn, false) {
                Ok(Some(_)) => err,
                Ok(None) => anyhow::anyhow!("{MISSING_STORED_PASSWORD_ERROR}"),
                Err(e) => map_vault_error(e),
            }
        }
    }
}

#[cfg(test)]
mod tests;
