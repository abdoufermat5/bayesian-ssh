//! The [`SshTransport`] implementation over the `ssh`/`scp` binaries.

//! Subprocess transport — shells out to `ssh`/`scp`/`sftp`.
//!
//! This is the existing behavior extracted behind the `SshTransport` trait.

use crate::models::Connection;
use async_trait::async_trait;
use std::io::IsTerminal;
use std::process::Stdio;

use super::SubprocessTransport;
use super::argv::{ArgvExtras, prepare_ssh_command_with_env};
use super::interactive::{
    cert_through_kerberos_bastion, needs_tty, prepare_control_dir, require_kerberos_ticket,
};
use super::process::{classify_ssh_failure, run_argv_limited_with_env, write_cert_files};
use crate::services::transport::types::{
    CappedBuf, ExecOptions, ExecOutput, ForwardHandle, LimitedOutput, PtyIo, SftpSession,
    ShellHandle, SshTransport, TransportError,
};

const FORWARD_STDERR_CAP_BYTES: usize = 16 * 1024;
const FORWARD_STDERR_SUMMARY_MAX_CHARS: usize = 1024;

/// Collapse piped `ssh` stderr into a bounded single-line diagnostic summary.
pub(super) fn summarize_ssh_stderr(stderr: &str) -> String {
    let mut out = String::new();
    for line in stderr.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !out.is_empty() {
            out.push_str(" | ");
        }
        if out.len() + line.len() > FORWARD_STDERR_SUMMARY_MAX_CHARS {
            let remain = FORWARD_STDERR_SUMMARY_MAX_CHARS.saturating_sub(out.len());
            let truncated: String = line.chars().take(remain).collect();
            out.push_str(&truncated);
            break;
        }
        out.push_str(line);
    }
    out
}

/// Spawn an `ssh -N` forwarding child, continuously drain stderr without blocking,
/// and return a [`ForwardHandle`] that kills+reaps the child on cancel and reports
/// exit diagnostics when the child terminates unexpectedly.
fn spawn_forward_child(
    argv: &[String],
    agent_socket: Option<&std::path::Path>,
    extra_env: &[(String, String)],
) -> Result<ForwardHandle, TransportError> {
    let (cmd_name, args) = argv
        .split_first()
        .ok_or_else(|| TransportError::Permanent(anyhow::anyhow!("empty argv")))?;

    let mut child = prepare_ssh_command_with_env(cmd_name, agent_socket, extra_env)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| TransportError::Permanent(anyhow::anyhow!("spawn {cmd_name}: {e}")))?;

    let stderr_pipe = child.stderr.take();
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
    let (exit_tx, exit_rx) = tokio::sync::oneshot::channel::<Result<(), TransportError>>();

    let task = tokio::spawn(async move {
        let stderr_task = tokio::spawn(async move {
            let mut buf = CappedBuf::new(Some(FORWARD_STDERR_CAP_BYTES));
            if let Some(mut reader) = stderr_pipe {
                let mut chunk = [0u8; 4096];
                loop {
                    match tokio::io::AsyncReadExt::read(&mut reader, &mut chunk).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.push(&chunk[..n]),
                    }
                }
            }
            buf.into_vec()
        });

        let outcome = tokio::select! {
            biased;
            _ = cancel_rx => {
                let _ = child.kill().await;
                let _ = child.wait().await;
                stderr_task.abort();
                Ok(())
            }
            wait_res = child.wait() => {
                let stderr_bytes = stderr_task.await.unwrap_or_default();
                let stderr_text = String::from_utf8_lossy(&stderr_bytes);
                let summary = summarize_ssh_stderr(&stderr_text);
                match wait_res {
                    Ok(status) => {
                        let code = status.code().unwrap_or(-1);
                        if summary.is_empty() {
                            Err(TransportError::Permanent(anyhow::anyhow!(
                                "ssh tunnel exited with status {code}"
                            )))
                        } else {
                            Err(TransportError::Permanent(anyhow::anyhow!(
                                "ssh tunnel exited with status {code}: {summary}"
                            )))
                        }
                    }
                    Err(e) => Err(TransportError::Permanent(anyhow::anyhow!(
                        "ssh tunnel wait failed: {e}"
                    ))),
                }
            }
        };

        let _ = exit_tx.send(outcome);
    });

    Ok(ForwardHandle::with_exit(task, cancel_tx, exit_rx))
}

impl SubprocessTransport {
    fn credential_env(
        &self,
        conn: &Connection,
        allow_prompt: bool,
    ) -> Result<Vec<(String, String)>, TransportError> {
        crate::services::credentials::askpass_env(&self.config, conn, allow_prompt)
            .map_err(TransportError::permanent)
    }
}

#[async_trait]
impl SshTransport for SubprocessTransport {
    async fn open_shell(
        &self,
        _conn: &Connection,
        _io: PtyIo,
    ) -> Result<ShellHandle, TransportError> {
        // Subprocess transport does not expose structured PTY IO; it takes
        // over the terminal directly (see `run_interactive`). Callers that
        // need a structured PTY must use a transport whose backend supports it.
        Err(TransportError::fallback(anyhow::anyhow!(
            "subprocess transport does not provide structured PTY IO"
        )))
    }

    async fn exec(&self, conn: &Connection, command: &str) -> Result<ExecOutput, TransportError> {
        // Interactive bastions (Kerberos + bastion) cannot pass a remote command in the SSH argv.
        if conn.use_kerberos && conn.bastion.is_some() {
            return self.run_interactive_exec(conn, command).await;
        }

        let allow_prompt = std::io::stdin().is_terminal();
        let extra_env = self.credential_env(conn, allow_prompt)?;
        let allow_password = !extra_env.is_empty();
        let argv = Self::build_exec_argv_with_auth(
            conn,
            command,
            &self.config.transport.strict_host_key_checking,
            &ArgvExtras::default(),
            allow_password,
        );
        let (cmd_name, args) = argv
            .split_first()
            .ok_or_else(|| TransportError::permanent(anyhow::anyhow!("empty argv")))?;

        let output = prepare_ssh_command_with_env(
            cmd_name,
            self.config.auth.agent_socket.as_deref(),
            &extra_env,
        )
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await
        .map_err(|e| TransportError::permanent(anyhow::Error::from(e)))?;

        let stdout_str = String::from_utf8_lossy(&output.stdout);
        let stderr_str = String::from_utf8_lossy(&output.stderr);

        // Fallback to interactive execution if server complains about missing TTY
        if stdout_str.contains("option -t")
            || stderr_str.contains("option -t")
            || stdout_str.contains("l'option -t")
            || stderr_str.contains("l'option -t")
            || stdout_str.contains("pseudo-terminal")
            || stderr_str.contains("pseudo-terminal")
        {
            return self.run_interactive_exec(conn, command).await;
        }

        Ok(ExecOutput {
            stdout: output.stdout,
            stderr: output.stderr,
            exit_code: output.status.code().unwrap_or(-1),
        })
    }

    async fn exec_limited(
        &self,
        conn: &Connection,
        command: &str,
        opts: &ExecOptions,
    ) -> Result<LimitedOutput, TransportError> {
        let interactive_bastion = conn.use_kerberos && conn.bastion.is_some();
        if opts.is_plain() {
            let out = self.exec(conn, command).await?;
            return Ok(LimitedOutput::from_output(out, None));
        }
        if interactive_bastion && opts.cert_auth.is_some() {
            return Err(cert_through_kerberos_bastion(conn));
        }
        if opts.non_interactive && opts.cert_auth.is_none() && conn.use_kerberos {
            require_kerberos_ticket(conn).await?;
        }
        if interactive_bastion {
            // With Kerberos but no certificate: PTY scraping works for an agent too,
            // now that the hop is BatchMode and a login prompt fails fast.
            return self.limited_interactive(conn, command, opts).await;
        }

        // Keep the key and certificate on disk only for the life of this call.
        let cert_files = match &opts.cert_auth {
            Some(cert) => Some(write_cert_files(cert).map_err(TransportError::permanent)?),
            None => None,
        };
        if opts.non_interactive
            && cert_files.is_none()
            && let Some(dir) = &opts.control_dir
        {
            prepare_control_dir(dir)?;
        }
        let extras = ArgvExtras {
            non_interactive: opts.non_interactive,
            connect_timeout_secs: opts.connect_timeout.map(|t| t.as_secs().max(1)),
            cert: cert_files
                .as_ref()
                .map(|(_, key, cert)| (key.clone(), cert.clone())),
            control_dir: opts.control_dir.clone(),
        };
        let allow_prompt = !opts.non_interactive && std::io::stdin().is_terminal();
        let extra_env = self.credential_env(conn, allow_prompt)?;
        let allow_password = !extra_env.is_empty();
        let argv = Self::build_exec_argv_with_auth(
            conn,
            command,
            &self.config.transport.strict_host_key_checking,
            &extras,
            allow_password,
        );
        let (cmd_name, args) = argv
            .split_first()
            .ok_or_else(|| TransportError::permanent(anyhow::anyhow!("empty argv")))?;
        let out = run_argv_limited_with_env(
            cmd_name,
            args,
            opts,
            self.config.auth.agent_socket.as_deref(),
            &extra_env,
        )
        .await?;
        drop(cert_files);

        if opts.non_interactive {
            if let Some(err) = classify_ssh_failure(&out, Some(conn)) {
                return Err(err);
            }
        } else if !out.timed_out && needs_tty(&out.stdout, &out.stderr) {
            // Same fallback as plain `exec`: the server wants a PTY.
            return self.limited_interactive(conn, command, opts).await;
        }
        Ok(out)
    }

    async fn open_sftp(&self, _conn: &Connection) -> Result<Box<dyn SftpSession>, TransportError> {
        Err(TransportError::fallback(anyhow::anyhow!(
            "subprocess transport does not provide structured SFTP"
        )))
    }

    async fn forward_local(
        &self,
        conn: &Connection,
        bind_host: &str,
        bind_port: u16,
        remote_host: &str,
        remote_port: u16,
    ) -> Result<ForwardHandle, TransportError> {
        let extra_env = self.credential_env(conn, std::io::stdin().is_terminal())?;
        let argv = Self::build_forward_argv(
            conn,
            bind_host,
            bind_port,
            remote_host,
            remote_port,
            &self.config.transport.strict_host_key_checking,
            !extra_env.is_empty(),
        );
        spawn_forward_child(&argv, self.config.auth.agent_socket.as_deref(), &extra_env)
    }

    async fn forward_remote(
        &self,
        conn: &Connection,
        remote_bind_host: &str,
        remote_bind_port: u16,
        local_host: &str,
        local_port: u16,
    ) -> Result<ForwardHandle, TransportError> {
        let extra_env = self.credential_env(conn, std::io::stdin().is_terminal())?;
        let argv = Self::build_remote_forward_argv(
            conn,
            remote_bind_host,
            remote_bind_port,
            local_host,
            local_port,
            &self.config.transport.strict_host_key_checking,
            !extra_env.is_empty(),
        );
        spawn_forward_child(&argv, self.config.auth.agent_socket.as_deref(), &extra_env)
    }

    async fn forward_dynamic(
        &self,
        conn: &Connection,
        bind_host: &str,
        bind_port: u16,
    ) -> Result<ForwardHandle, TransportError> {
        let extra_env = self.credential_env(conn, std::io::stdin().is_terminal())?;
        let argv = Self::build_dynamic_argv(
            conn,
            bind_host,
            bind_port,
            &self.config.transport.strict_host_key_checking,
            !extra_env.is_empty(),
        );
        spawn_forward_child(&argv, self.config.auth.agent_socket.as_deref(), &extra_env)
    }

    async fn run_interactive(
        &self,
        conn: &Connection,
        recorder: Option<crate::services::recording::SharedRecorder>,
    ) -> Result<i32, TransportError> {
        let allow_prompt = std::io::stdin().is_terminal();
        let extra_env = self.credential_env(conn, allow_prompt)?;
        let allow_password = !extra_env.is_empty();
        let argv = Self::build_shell_argv_ext_auth(
            conn,
            self.config.transport.host_key_policy(),
            true,
            &super::argv::ShellExtras::default(),
            allow_password,
        );
        let (cmd_name, args) = argv
            .split_first()
            .ok_or_else(|| TransportError::permanent(anyhow::anyhow!("empty argv")))?;

        let Some(recorder) = recorder else {
            let mut child = prepare_ssh_command_with_env(
                cmd_name,
                self.config.auth.agent_socket.as_deref(),
                &extra_env,
            )
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| TransportError::permanent(anyhow::Error::from(e)))?;

            let status = child
                .wait()
                .await
                .map_err(|e| TransportError::permanent(anyhow::Error::from(e)))?;

            return Ok(status.code().unwrap_or(-1));
        };

        struct RawModeGuard(bool);
        impl RawModeGuard {
            fn enter() -> Self {
                Self(crossterm::terminal::enable_raw_mode().is_ok())
            }
        }
        impl Drop for RawModeGuard {
            fn drop(&mut self) {
                if self.0 {
                    let _ = crossterm::terminal::disable_raw_mode();
                }
            }
        }

        let (cols, rows) = crossterm::terminal::size().unwrap_or((
            crate::services::pty::DEFAULT_COLS,
            crate::services::pty::DEFAULT_ROWS,
        ));
        let spawned = crate::services::pty::spawn(crate::services::pty::PtySpawnOptions {
            cmd_name,
            args,
            rows,
            cols,
            agent_socket: self.config.auth.agent_socket.as_deref(),
            extra_env: &extra_env,
        })
        .map_err(|e| TransportError::permanent(anyhow::anyhow!(e)))?;

        let _raw_guard = RawModeGuard::enter();

        let mut pty_writer = spawned.writer;
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let mut stdin = std::io::stdin();
            let mut buf = [0u8; 4096];
            loop {
                match stdin.read(&mut buf) {
                    Ok(n) if n > 0 => {
                        if pty_writer.write_all(&buf[..n]).is_err() || pty_writer.flush().is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });

        let mut pty_reader = spawned.reader;
        let rec_for_reader = std::sync::Arc::clone(&recorder);
        let reader_handle = std::thread::spawn(move || {
            use std::io::Write;
            let mut stdout = std::io::stdout();
            crate::services::pty::read_loop(&mut pty_reader, |chunk| {
                let _ = stdout.write_all(chunk.as_bytes());
                let _ = stdout.flush();
                if let Ok(mut g) = rec_for_reader.lock() {
                    g.output(&chunk);
                }
            });
        });

        let master = spawned.master;
        let mut child = spawned.child;
        let mut wait_fut = tokio::task::spawn_blocking(move || child.wait());
        #[cfg(unix)]
        let mut sigwinch =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change()).ok();

        let wait_res = loop {
            #[cfg(unix)]
            if let Some(ref mut sig) = sigwinch {
                tokio::select! {
                    res = &mut wait_fut => break res,
                    _ = sig.recv() => {
                        if let Ok((c, r)) = crossterm::terminal::size() {
                            let _ = crate::services::pty::resize(master.as_ref(), c, r);
                            if let Ok(mut g) = recorder.lock() {
                                g.resize(c, r);
                            }
                        }
                    }
                }
            } else {
                break (&mut wait_fut).await;
            }
            #[cfg(not(unix))]
            break (&mut wait_fut).await;
        };

        drop(master);
        let _ = reader_handle.join();
        drop(_raw_guard);

        let status = wait_res
            .map_err(|e| TransportError::permanent(anyhow::Error::from(e)))?
            .map_err(|e| TransportError::permanent(anyhow::Error::from(e)))?;

        Ok(status.exit_code() as i32)
    }

    fn name(&self) -> &'static str {
        "subprocess"
    }
}
