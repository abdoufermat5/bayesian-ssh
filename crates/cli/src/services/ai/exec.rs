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
        })?;
        Ok(to_exec_result(out, started.elapsed()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::ai::types::JailKind;

    fn conn() -> Connection {
        Connection {
            key_path: Some("/home/alice/.ssh/id_ed25519".into()),
            ..Connection::new("web-1".into(), "web-1.example".into(), "alice".into(), 22)
        }
    }

    fn limits() -> ExecLimits {
        ExecLimits {
            timeout: Duration::from_secs(5),
            max_output_bytes: 1024,
        }
    }

    #[test]
    fn plain_mode_keeps_command_and_sets_limits() {
        let exec = AiExecutor::new(&AppConfig::default());
        let (c, cmd, opts) = exec
            .prepare(&conn(), "uptime", &ExecMode::Plain, &limits())
            .unwrap();
        assert_eq!(c.user, "alice");
        assert_eq!(cmd, "uptime");
        assert_eq!(opts.timeout, Some(Duration::from_secs(5)));
        assert_eq!(opts.max_output_bytes, Some(1024));
        assert!(opts.non_interactive, "AI exec must never prompt");
        assert!(opts.cert_auth.is_none());
        // The connect phase is bounded, and never longer than the command's own limit.
        assert_eq!(opts.connect_timeout, Some(Duration::from_secs(5)));
    }

    #[test]
    fn connect_timeout_is_capped() {
        let exec = AiExecutor::new(&AppConfig::default());
        let l = ExecLimits {
            timeout: Duration::from_secs(600),
            ..limits()
        };
        let (_, _, opts) = exec.prepare(&conn(), "x", &ExecMode::Plain, &l).unwrap();
        assert_eq!(opts.connect_timeout, Some(CONNECT_TIMEOUT));
    }

    #[cfg(unix)]
    #[test]
    fn every_call_of_a_run_shares_one_control_directory() {
        let config = AppConfig::default();
        let exec = AiExecutor::new(&config);
        let (_, _, first) = exec
            .prepare(&conn(), "a", &ExecMode::Plain, &limits())
            .unwrap();
        let (_, _, second) = exec
            .prepare(&conn(), "b", &ExecMode::Plain, &limits())
            .unwrap();
        let dir = first.control_dir.expect("control dir");
        assert_eq!(
            Some(dir.clone()),
            second.control_dir,
            "one directory per run"
        );
        // Either the environment's ai dir, or the short temp fallback a deep config
        // path forces (a `%C` socket address is 40 bytes of a 108-byte limit).
        let under_ai = crate::services::ai::ai_dir(&config).join("ssh");
        assert!(
            dir.starts_with(&under_ai) || dir.starts_with(std::env::temp_dir()),
            "{dir:?}"
        );
        // `ControlPath` is this directory plus `/` and the 40-character hash.
        assert!(dir.as_os_str().len() + 41 <= 100, "{dir:?} is too long");
    }

    #[test]
    fn certified_through_a_bastion_keeps_the_users_hop_login() {
        let tmp = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: tmp.path().join("bssh.db"),
            ..AppConfig::default()
        };
        cert::init_ca(&config, None).expect("ca");
        let exec = AiExecutor::new(&config);
        let mut bastioned = conn();
        bastioned.bastion = Some("bastion.example".into());
        let (agent, cmd, opts) = exec
            .prepare(&bastioned, "id", &ExecMode::Certified, &limits())
            .unwrap();
        assert_eq!(cmd, "id");
        assert_eq!(agent.user, cert::AGENT_PRINCIPAL);
        assert_eq!(
            agent.bastion_user.as_deref(),
            Some("alice"),
            "the hop must log in as the user, not as bssh-agent"
        );
        assert_eq!(
            agent.key_path.as_deref(),
            Some("/home/alice/.ssh/id_ed25519"),
            "the original key is needed for the hop (the target uses the certificate)"
        );
        assert!(opts.control_dir.is_none(), "a certificate is per-command");
    }

    #[test]
    fn jailed_mode_goes_through_jail_wrap() {
        // A jail that can't be built must fail the call, never fall back to plain.
        let exec = AiExecutor::new(&AppConfig::default()).with_read_paths(vec!["/var/log".into()]);
        let res = exec.prepare(&conn(), "ls", &ExecMode::Jailed(JailKind::None), &limits());
        assert!(res.is_err(), "JailKind::None cannot run jailed");
    }

    #[test]
    fn jailed_mode_passes_the_policys_deny_paths_to_the_wrapper() {
        let exec = AiExecutor::new(&AppConfig::default())
            .with_read_paths(vec!["/var/log/**".into()])
            .with_deny_paths(vec!["/etc/shadow".into(), "/root/.ssh".into()]);
        let (c, cmd, _) = exec
            .prepare(
                &conn(),
                "cat /var/log/app.log",
                &ExecMode::Jailed(JailKind::Bubblewrap),
                &limits(),
            )
            .unwrap();
        assert_eq!(c.user, "alice", "the plain jail runs as the login user");
        // The wrapping shell layer re-quotes the script, so match the paths, not the quoting.
        assert!(cmd.contains("for m in"), "{cmd}");
        assert!(
            cmd.contains("/etc/shadow") && cmd.contains("/root/.ssh"),
            "{cmd}"
        );
        assert!(cmd.contains("--tmpfs \"$m\""), "{cmd}");
    }

    #[test]
    fn jailed_as_agent_runs_the_wrapped_command_under_a_certificate() {
        use russh::keys::ssh_key::Certificate;

        let tmp = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: tmp.path().join("bssh.db"),
            ..AppConfig::default()
        };
        cert::init_ca(&config, None).expect("ca");
        let exec = AiExecutor::new(&config)
            .with_read_paths(vec!["/var/log/**".into()])
            .with_deny_paths(vec!["/root/.ssh".into()]);
        let (c, cmd, opts) = exec
            .prepare(
                &conn(),
                "cat /var/log/app.log",
                &ExecMode::JailedAsAgent(JailKind::Bubblewrap),
                &limits(),
            )
            .unwrap();
        assert_eq!(c.user, cert::AGENT_PRINCIPAL);
        assert!(
            c.key_path.is_none(),
            "only the certificate may authenticate"
        );
        assert!(cmd.starts_with("sh -c "), "{cmd}");
        assert!(cmd.contains("for m in"), "{cmd}");
        assert!(cmd.contains("/root/.ssh"), "{cmd}");
        // The certificate runs the jail, not the bare command.
        let cert =
            Certificate::from_openssh(&opts.cert_auth.expect("certificate").certificate_openssh)
                .expect("parse certificate");
        assert_eq!(
            cert.critical_options()
                .get("force-command")
                .map(String::as_str),
            Some(cmd.as_str())
        );
        assert_eq!(cert.valid_principals(), [cert::AGENT_PRINCIPAL]);
    }

    #[test]
    fn jailed_as_agent_errors_clearly_without_a_ca() {
        let exec = AiExecutor::new(&AppConfig::default());
        let err = exec
            .prepare(
                &conn(),
                "cat /var/log/app.log",
                &ExecMode::JailedAsAgent(JailKind::Landlock),
                &limits(),
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("not supported yet"), "{err}");
    }

    #[test]
    fn certified_mode_errors_clearly_without_a_ca() {
        let exec = AiExecutor::new(&AppConfig::default());
        let err = exec
            .prepare(
                &conn(),
                "systemctl reload nginx",
                &ExecMode::Certified,
                &limits(),
            )
            .unwrap_err()
            .to_string();
        assert!(err.contains("not supported yet"), "{err}");
    }

    #[test]
    fn result_mapping_plain_exit() {
        let r = to_exec_result(
            LimitedOutput {
                stdout: b"ok\n".to_vec(),
                stderr: b"warn\n".to_vec(),
                exit_code: Some(3),
                truncated: false,
                timed_out: false,
            },
            Duration::from_millis(42),
        );
        assert_eq!(r.stdout, "ok\n");
        assert_eq!(r.stderr, "warn\n");
        assert_eq!(r.exit_code, Some(3));
        assert!(!r.truncated && !r.timed_out);
        assert_eq!(r.duration_ms, 42);
    }

    #[test]
    fn result_mapping_timeout_has_no_exit_code() {
        let r = to_exec_result(
            LimitedOutput {
                stdout: b"partial".to_vec(),
                exit_code: None,
                timed_out: true,
                ..LimitedOutput::default()
            },
            Duration::from_secs(5),
        );
        assert_eq!(r.exit_code, None);
        assert!(r.timed_out);
        assert_eq!(r.stdout, "partial");
    }

    #[test]
    fn result_mapping_missing_status_is_minus_one() {
        let r = to_exec_result(LimitedOutput::default(), Duration::ZERO);
        assert_eq!(r.exit_code, Some(-1));
    }

    #[test]
    fn invalid_utf8_is_replaced() {
        let r = to_exec_result(
            LimitedOutput {
                stdout: vec![b'a', 0xff, b'b'],
                exit_code: Some(0),
                ..LimitedOutput::default()
            },
            Duration::ZERO,
        );
        assert_eq!(r.stdout, "a\u{fffd}b");
    }

    #[test]
    fn truncation_does_not_leave_half_a_character() {
        // "é" is 0xC3 0xA9; the cap cut after the first byte.
        let r = to_exec_result(
            LimitedOutput {
                stdout: vec![b'a', 0xC3],
                exit_code: Some(0),
                truncated: true,
                ..LimitedOutput::default()
            },
            Duration::ZERO,
        );
        assert_eq!(r.stdout, "a");
        assert!(r.truncated);
    }
}
