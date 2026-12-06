use std::time::Duration;

use anyhow::{Result, anyhow};
use russh::ChannelMsg;

use super::RusshTransport;
use crate::models::Connection;
use crate::services::transport::types::{
    CappedBuf, ExecOptions, ExecOutput, LimitedOutput, SftpSession, TransportError,
};

impl RusshTransport {
    pub(super) async fn run_exec(
        &self,
        conn: &Connection,
        command: &str,
    ) -> Result<ExecOutput, TransportError> {
        let out = self
            .run_exec_limited(conn, command, &ExecOptions::default())
            .await?;
        Ok(ExecOutput {
            stdout: out.stdout,
            stderr: out.stderr,
            exit_code: out.exit_code.unwrap_or(0),
        })
    }

    pub(super) async fn run_exec_limited(
        &self,
        conn: &Connection,
        command: &str,
        opts: &ExecOptions,
    ) -> Result<LimitedOutput, TransportError> {
        let mut handle = self
            .connect_with(conn, opts.non_interactive, opts.connect_timeout)
            .await?;

        let auth_phase = async {
            let ok = match &opts.cert_auth {
                Some(cert) => Self::authenticate_cert(&mut handle, &conn.user, cert).await?,
                None => {
                    self.authenticate_with(&mut handle, conn, opts.non_interactive)
                        .await?
                }
            };
            if ok {
                Ok(())
            } else {
                Err(TransportError::Permanent(anyhow!("Authentication failed")))
            }
        };
        match opts.connect_timeout {
            // Only bound the prompt-free paths: a human typing a password is not "slow".
            Some(t) if opts.non_interactive || opts.cert_auth.is_some() => {
                tokio::time::timeout(t, auth_phase).await.map_err(|_| {
                    TransportError::Permanent(anyhow!(
                        "authentication to {} timed out after {}s",
                        conn.host,
                        t.as_secs()
                    ))
                })??
            }
            _ => auth_phase.await?,
        }

        let mut channel = handle
            .channel_open_session()
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("channel open: {e}")))?;

        channel
            .exec(true, command.as_bytes())
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("exec: {e}")))?;

        let mut stdout = CappedBuf::new(opts.max_output_bytes);
        let mut stderr = CappedBuf::new(opts.max_output_bytes);
        let mut exit_code: Option<i32> = None;

        let drain = async {
            loop {
                let Some(msg) = channel.wait().await else {
                    break;
                };
                match msg {
                    ChannelMsg::Data { data } => stdout.push(&data),
                    ChannelMsg::ExtendedData { data, ext: 1 } => stderr.push(&data),
                    ChannelMsg::ExitStatus { exit_status } => exit_code = Some(exit_status as i32),
                    // Servers commonly send EOF *before* exit-status; keep reading
                    // until the channel closes so the exit code isn't lost.
                    ChannelMsg::Close => break,
                    _ => {}
                }
            }
        };
        let timed_out = match opts.timeout {
            Some(t) => tokio::time::timeout(t, drain).await.is_err(),
            None => {
                drain.await;
                false
            }
        };
        if timed_out {
            // Closing the channel makes sshd hang up the command's session.
            let _ = channel.close().await;
        }
        let _ = handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
        Ok(LimitedOutput {
            truncated: stdout.truncated() || stderr.truncated(),
            stdout: stdout.into_vec(),
            stderr: stderr.into_vec(),
            exit_code: if timed_out { None } else { exit_code },
            timed_out,
        })
    }

    /// Connect, authenticate and open the SFTP subsystem.
    ///
    /// `non_interactive` never prompts for a password (the caller has no user at the
    /// keyboard), and `connect_timeout` bounds connect + authentication as a whole.
    pub(super) async fn open_sftp_after(
        &self,
        conn: &Connection,
        non_interactive: bool,
        connect_timeout: Option<Duration>,
    ) -> Result<Box<dyn SftpSession>, TransportError> {
        use crate::services::transport::sftp_impl::RusshSftpSession;

        let mut handle = self
            .connect_with(conn, non_interactive, connect_timeout)
            .await?;
        let auth = self.authenticate_with(&mut handle, conn, non_interactive);
        let ok = match connect_timeout {
            Some(t) if non_interactive => tokio::time::timeout(t, auth).await.map_err(|_| {
                TransportError::Permanent(anyhow!(
                    "authentication to {} timed out after {}s",
                    conn.host,
                    t.as_secs()
                ))
            })??,
            _ => auth.await?,
        };
        if !ok {
            return Err(TransportError::Permanent(anyhow!("Authentication failed")));
        }

        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("channel open: {e}")))?;

        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("sftp subsystem: {e}")))?;

        let sftp = russh_sftp::client::SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("sftp init: {e}")))?;

        Ok(Box::new(RusshSftpSession::new(sftp)))
    }
}
