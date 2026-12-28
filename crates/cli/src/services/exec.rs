//! Structured, non-interactive batch SSH execution for automated callers.

use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::cli::utils::MAX_PARALLEL_HOSTS;
use crate::config::{AppConfig, HostKeyPolicy};
use crate::models::Connection;
use crate::services::ai::synthesis::strip_ansi_escapes;
use crate::services::transport::{
    ExecOptions, LimitedOutput, SshTransport, TransportError, execute_with_fallback,
};

/// Execution options for [`run_on_targets`] and [`run_on_targets_with_transport`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchExecOptions {
    pub timeout: Option<Duration>,
    pub connect_timeout: Duration,
    pub max_output_bytes: usize,
    pub non_interactive: bool,
    pub force_strict_host_key: bool,
    pub max_parallel: usize,
}

impl Default for BatchExecOptions {
    fn default() -> Self {
        Self {
            timeout: None,
            connect_timeout: Duration::from_secs(15),
            max_output_bytes: 64 * 1024,
            non_interactive: true,
            force_strict_host_key: true,
            max_parallel: MAX_PARALLEL_HOSTS,
        }
    }
}

/// Classification of a single target's execution outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchExecOutcome {
    Succeeded,
    Failed,
    TimedOut,
    AuthRequired,
    TransportError,
}

/// Structured execution result for one target host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetExecResult {
    pub connection_id: Uuid,
    pub target_name: String,
    pub outcome: BatchExecOutcome,
    pub exit_code: Option<i32>,
    pub duration_ms: i64,
    pub stdout_text: String,
    pub stderr_text: String,
    pub truncated: bool,
    pub error_message: Option<String>,
}

/// Execute `command` across `targets` using the configured SSH transport dispatcher.
pub async fn run_on_targets(
    targets: &[Connection],
    command: &str,
    opts: BatchExecOptions,
    config: &AppConfig,
) -> Vec<TargetExecResult> {
    let cfg = Arc::new(effective_config(config, &opts));
    run_targets_inner(targets, command, opts, move |conn, cmd, exec_opts| {
        let cfg = Arc::clone(&cfg);
        async move {
            execute_with_fallback(&conn, &cfg, |transport| {
                let conn = conn.clone();
                let cmd = cmd.clone();
                let exec_opts = exec_opts.clone();
                Box::pin(async move { transport.exec_limited(&conn, &cmd, &exec_opts).await })
            })
            .await
        }
    })
    .await
}

/// Execute `command` across `targets` using an explicit [`SshTransport`] implementation.
pub async fn run_on_targets_with_transport(
    targets: &[Connection],
    command: &str,
    opts: BatchExecOptions,
    transport: Arc<dyn SshTransport>,
) -> Vec<TargetExecResult> {
    run_targets_inner(targets, command, opts, move |conn, cmd, exec_opts| {
        let transport = Arc::clone(&transport);
        async move { transport.exec_limited(&conn, &cmd, &exec_opts).await }
    })
    .await
}

pub(crate) fn effective_config(config: &AppConfig, opts: &BatchExecOptions) -> AppConfig {
    let mut cfg = config.clone();
    if opts.force_strict_host_key {
        cfg.transport.strict_host_key_checking = HostKeyPolicy::Strict.as_str().to_string();
    }
    cfg
}

async fn run_targets_inner<F, Fut>(
    targets: &[Connection],
    command: &str,
    opts: BatchExecOptions,
    runner: F,
) -> Vec<TargetExecResult>
where
    F: Fn(Connection, String, ExecOptions) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<LimitedOutput, TransportError>> + Send + 'static,
{
    if targets.is_empty() {
        return Vec::new();
    }
    let runner = Arc::new(runner);
    let semaphore = Arc::new(Semaphore::new(opts.max_parallel.max(1)));
    let exec_opts = ExecOptions {
        timeout: opts.timeout,
        connect_timeout: Some(opts.connect_timeout),
        max_output_bytes: Some(opts.max_output_bytes),
        non_interactive: opts.non_interactive,
        ..ExecOptions::default()
    };
    let mut set = JoinSet::new();

    for (idx, conn) in targets.iter().enumerate() {
        let conn = conn.clone();
        let cmd = command.to_string();
        let exec_opts = exec_opts.clone();
        let semaphore = Arc::clone(&semaphore);
        let runner = Arc::clone(&runner);
        set.spawn(async move {
            let _permit = semaphore.acquire_owned().await.ok();
            let started = Instant::now();
            let res = runner(conn.clone(), cmd, exec_opts).await;
            (idx, map_exec_result(&conn, &opts, started.elapsed(), res))
        });
    }

    let mut slots: Vec<Option<TargetExecResult>> = vec![None; targets.len()];
    while let Some(joined) = set.join_next().await {
        if let Ok((idx, result)) = joined
            && let Some(slot) = slots.get_mut(idx)
        {
            *slot = Some(result);
        }
    }
    slots
        .into_iter()
        .enumerate()
        .map(|(i, slot)| {
            slot.unwrap_or_else(|| {
                base_result(
                    &targets[i],
                    BatchExecOutcome::TransportError,
                    0,
                    Some("execution task aborted".to_string()),
                )
            })
        })
        .collect()
}

fn base_result(
    conn: &Connection,
    outcome: BatchExecOutcome,
    duration_ms: i64,
    error_message: Option<String>,
) -> TargetExecResult {
    TargetExecResult {
        connection_id: conn.id,
        target_name: conn.name.clone(),
        outcome,
        exit_code: None,
        duration_ms,
        stdout_text: String::new(),
        stderr_text: String::new(),
        truncated: false,
        error_message,
    }
}

fn map_exec_result(
    conn: &Connection,
    opts: &BatchExecOptions,
    elapsed: Duration,
    res: Result<LimitedOutput, TransportError>,
) -> TargetExecResult {
    let duration_ms = i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX);
    let out = match res {
        Ok(out) => out,
        Err(err) => {
            return base_result(
                conn,
                classify_transport_error(&err),
                duration_ms,
                Some(err.to_string()),
            );
        }
    };
    let (stdout_text, stdout_trunc) = cap_text(&out.stdout, opts.max_output_bytes);
    let (stderr_text, stderr_trunc) = cap_text(&out.stderr, opts.max_output_bytes);
    let (outcome, error_message) = if out.timed_out {
        let msg = match opts.timeout {
            Some(t) => format!("command timed out after {}s", t.as_secs()),
            None => "command timed out".to_string(),
        };
        (BatchExecOutcome::TimedOut, Some(msg))
    } else if out.exit_code == Some(0) {
        (BatchExecOutcome::Succeeded, None)
    } else if out.exit_code == Some(255) && is_ssh_auth_stderr(&stderr_text) {
        (
            BatchExecOutcome::AuthRequired,
            Some("SSH authentication failed".into()),
        )
    } else {
        let msg = match out.exit_code {
            Some(code) => format!("command exited with status {code}"),
            None => "remote command ended without exit status".to_string(),
        };
        (BatchExecOutcome::Failed, Some(msg))
    };

    let mut result = base_result(conn, outcome, duration_ms, error_message);
    result.exit_code = out.exit_code;
    result.stdout_text = stdout_text;
    result.stderr_text = stderr_text;
    result.truncated = out.truncated || stdout_trunc || stderr_trunc;
    result
}

fn cap_text(raw: &[u8], max_bytes: usize) -> (String, bool) {
    let decoded = String::from_utf8_lossy(raw);
    let stripped = strip_ansi_escapes(&decoded);
    if stripped.len() <= max_bytes {
        return (stripped, false);
    }
    let mut end = max_bytes;
    while end > 0 && !stripped.is_char_boundary(end) {
        end -= 1;
    }
    (stripped[..end].to_string(), true)
}

fn classify_transport_error(err: &TransportError) -> BatchExecOutcome {
    let lower = err.to_string().to_ascii_lowercase();
    if lower.contains("timed out") || lower.contains("timeout") {
        return BatchExecOutcome::TimedOut;
    }
    if is_auth_error_message(&lower) {
        return BatchExecOutcome::AuthRequired;
    }
    BatchExecOutcome::TransportError
}

fn is_auth_error_message(lower: &str) -> bool {
    const MARKERS: &str = concat!(
        "authentication|permission denied|needs interactive auth|stored password|",
        "no stored password|credential vault is locked|passphrase|password prompt|",
        "cannot answer prompts|asks for |refused the login|kerberos|kinit|gssapi|",
        "publickey|public key|private key|use a key|key file|key rejected|",
        "ssh-agent|agent identity|unauthorized|login failed"
    );
    MARKERS.split('|').any(|needle| lower.contains(needle))
}

fn is_ssh_auth_stderr(stderr_text: &str) -> bool {
    let lower = stderr_text.to_ascii_lowercase();
    const MARKERS: &str = "permission denied (|authentication failed|needs interactive auth|gssapi|kerberos|publickey";
    MARKERS.split('|').any(|needle| lower.contains(needle))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::transport::{ExecOutput, ForwardHandle, PtyIo, SftpSession, ShellHandle};
    use anyhow::anyhow;
    use async_trait::async_trait;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Responder =
        Box<dyn Fn(&Connection) -> Result<LimitedOutput, TransportError> + Send + Sync>;

    struct FakeTransport {
        delay: Duration,
        recorded_opts: Mutex<Vec<ExecOptions>>,
        in_flight: AtomicUsize,
        max_in_flight: AtomicUsize,
        responder: Responder,
    }

    fn fake_transport<F>(delay: Duration, responder: F) -> Arc<FakeTransport>
    where
        F: Fn(&Connection) -> Result<LimitedOutput, TransportError> + Send + Sync + 'static,
    {
        Arc::new(FakeTransport {
            delay,
            recorded_opts: Mutex::default(),
            in_flight: AtomicUsize::default(),
            max_in_flight: AtomicUsize::default(),
            responder: Box::new(responder),
        })
    }

    fn err<T>(msg: &str) -> Result<T, TransportError> {
        Err(TransportError::permanent(anyhow!("{msg}")))
    }

    #[async_trait]
    impl SshTransport for FakeTransport {
        async fn open_shell(
            &self,
            _: &Connection,
            _: PtyIo,
        ) -> Result<ShellHandle, TransportError> {
            err("unused")
        }
        async fn exec(&self, _: &Connection, _: &str) -> Result<ExecOutput, TransportError> {
            err("unused")
        }
        async fn exec_limited(
            &self,
            conn: &Connection,
            _: &str,
            opts: &ExecOptions,
        ) -> Result<LimitedOutput, TransportError> {
            self.recorded_opts.lock().unwrap().push(opts.clone());
            let active = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_in_flight.fetch_max(active, Ordering::SeqCst);
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            let out = (self.responder)(conn);
            self.in_flight.fetch_sub(1, Ordering::SeqCst);
            out
        }
        async fn open_sftp(&self, _: &Connection) -> Result<Box<dyn SftpSession>, TransportError> {
            err("unused")
        }
        async fn forward_local(
            &self,
            _: &Connection,
            _: &str,
            _: u16,
            _: &str,
            _: u16,
        ) -> Result<ForwardHandle, TransportError> {
            err("unused")
        }
        async fn forward_dynamic(
            &self,
            _: &Connection,
            _: &str,
            _: u16,
        ) -> Result<ForwardHandle, TransportError> {
            err("unused")
        }
        async fn run_interactive(
            &self,
            _: &Connection,
            _: Option<crate::services::recording::SharedRecorder>,
        ) -> Result<i32, TransportError> {
            err("unused")
        }
        fn name(&self) -> &'static str {
            "fake"
        }
    }

    fn conn(name: &str) -> Connection {
        Connection::new(name.into(), format!("{name}.example"), "ops".into(), 22)
    }

    fn ok_out(
        stdout: &[u8],
        stderr: &[u8],
        code: Option<i32>,
        timed_out: bool,
    ) -> Result<LimitedOutput, TransportError> {
        Ok(LimitedOutput {
            stdout: stdout.to_vec(),
            stderr: stderr.to_vec(),
            exit_code: code,
            truncated: false,
            timed_out,
        })
    }

    #[test]
    fn default_options_and_effective_config_enforce_unattended_safety() {
        let mut opts = BatchExecOptions::default();
        assert!(opts.non_interactive && opts.force_strict_host_key);
        assert_eq!(opts.connect_timeout, Duration::from_secs(15));
        assert_eq!(opts.max_output_bytes, 64 * 1024);
        assert_eq!(opts.max_parallel, MAX_PARALLEL_HOSTS);
        let mut cfg = AppConfig::default_for_env("default");
        cfg.transport.strict_host_key_checking = HostKeyPolicy::AcceptNew.as_str().into();
        let strict = effective_config(&cfg, &opts).transport.host_key_policy();
        assert_eq!(strict, HostKeyPolicy::Strict);
        opts.force_strict_host_key = false;
        let kept = effective_config(&cfg, &opts).transport.host_key_policy();
        assert_eq!(kept, HostKeyPolicy::AcceptNew);
    }

    #[tokio::test]
    async fn fake_transport_passes_non_interactive_and_15s_connect_timeout() {
        let transport = fake_transport(Duration::ZERO, |_| {
            ok_out(b"\x1b[32mok\x1b[0m\n", b"", Some(0), false)
        });
        let results = run_on_targets_with_transport(
            &[conn("web-1")],
            "uname -a",
            BatchExecOptions::default(),
            transport.clone(),
        )
        .await;
        assert_eq!(results[0].outcome, BatchExecOutcome::Succeeded);
        assert_eq!(results[0].stdout_text, "ok\n");
        assert_eq!(results[0].exit_code, Some(0));
        assert!(!results[0].truncated);
        let recorded = transport.recorded_opts.lock().unwrap();
        assert!(recorded[0].non_interactive);
        assert_eq!(recorded[0].connect_timeout, Some(Duration::from_secs(15)));
        assert_eq!(recorded[0].max_output_bytes, Some(64 * 1024));
    }

    #[tokio::test]
    async fn classifies_failed_timed_out_and_auth_required() {
        let cases = [
            ("ok", BatchExecOutcome::Succeeded),
            ("fail", BatchExecOutcome::Failed),
            ("to-out", BatchExecOutcome::TimedOut),
            ("to-err", BatchExecOutcome::TimedOut),
            ("perm", BatchExecOutcome::AuthRequired),
            ("key", BatchExecOutcome::AuthRequired),
            ("krb", BatchExecOutcome::AuthRequired),
            ("hostkey", BatchExecOutcome::TransportError),
        ];
        let targets: Vec<Connection> = cases.iter().map(|(n, _)| conn(n)).collect();
        let transport = fake_transport(Duration::ZERO, |c| match c.name.as_str() {
            "ok" => ok_out(b"healthy", b"", Some(0), false),
            "fail" => ok_out(b"", b"\x1b[31mboom\x1b[0m", Some(2), false),
            "to-out" => ok_out(b"partial", b"", None, true),
            "to-err" => err("connect to h:22 timed out after 15s"),
            "perm" => err("Permission denied (publickey,password)."),
            "key" => err("needs interactive auth; use a key or ssh-agent"),
            "krb" => err("no valid Kerberos ticket for h; run kinit"),
            "hostkey" => err("ssh: Host key verification failed."),
            _ => unreachable!(),
        });
        let opts = BatchExecOptions {
            timeout: Some(Duration::from_secs(30)),
            ..BatchExecOptions::default()
        };
        let results = run_on_targets_with_transport(&targets, "check", opts, transport).await;
        for (res, (_, expected)) in results.iter().zip(cases) {
            assert_eq!(res.outcome, expected, "host={}", res.target_name);
        }
        assert_eq!(results[1].exit_code, Some(2));
        assert_eq!(results[1].stderr_text, "boom");
        assert_eq!(results[2].stdout_text, "partial");
    }

    #[tokio::test]
    async fn truncates_output_at_utf8_boundary_and_bounds_parallelism() {
        let targets: Vec<Connection> = (0..5).map(|i| conn(&format!("h-{i}"))).collect();
        let transport = fake_transport(Duration::from_millis(15), |c| {
            ok_out(format!("{}: ééééé", c.name).as_bytes(), b"", Some(0), false)
        });
        let opts = BatchExecOptions {
            max_output_bytes: 7,
            max_parallel: 2,
            ..BatchExecOptions::default()
        };
        let results =
            run_on_targets_with_transport(&targets, "echo", opts, transport.clone()).await;
        for (i, res) in results.iter().enumerate() {
            assert_eq!(res.target_name, format!("h-{i}"));
            assert!(res.truncated && res.stdout_text.len() <= 7);
            assert!(res.stdout_text.starts_with(&format!("h-{i}:")));
        }
        assert!(transport.max_in_flight.load(Ordering::SeqCst) <= 2);
    }
}
