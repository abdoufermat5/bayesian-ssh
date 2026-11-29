use anyhow::{Result, anyhow};
use russh::ChannelMsg;

use super::RusshTransport;
use crate::models::Connection;
use crate::services::recording::SharedRecorder;
use crate::services::transport::types::{PtyIo, ShellHandle, TransportError};

impl RusshTransport {
    /// Open an interactive shell, bridging PtyIo channels to the SSH channel.
    pub(super) async fn open_shell_impl(
        &self,
        conn: &Connection,
        io: PtyIo,
    ) -> Result<ShellHandle, TransportError> {
        let mut handle = self.connect(conn).await?;
        self.authenticate(&mut handle, conn).await.and_then(|ok| {
            if ok {
                Ok(())
            } else {
                Err(TransportError::Permanent(anyhow!("Authentication failed")))
            }
        })?;

        let mut channel = handle
            .channel_open_session()
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("channel open: {e}")))?;

        let term = std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".into());
        channel
            .request_pty(true, &term, io.cols as u32, io.rows as u32, 0, 0, &[])
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("PTY request: {e}")))?;

        channel
            .request_shell(true)
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("shell request: {e}")))?;

        let (exit_tx, exit_rx) = tokio::sync::oneshot::channel::<i32>();
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();

        let PtyIo {
            mut stdin_rx,
            output_tx,
            mut resize_rx,
            ..
        } = io;

        // Use channel.wait() for incoming data and channel.data() for outgoing,
        // following the official russh pattern (no make_reader/make_writer).
        tokio::spawn(async move {
            let mut exit_code = 0i32;
            let mut stdin_closed = false;
            let mut resize_closed = false;

            loop {
                tokio::select! {
                    // Local keystrokes → remote
                    data = stdin_rx.recv(), if !stdin_closed => {
                        match data {
                            None => {
                                stdin_closed = true;
                                let _ = channel.eof().await;
                            }
                            Some(d) => { let _ = channel.data(d.as_slice()).await; }
                        }
                    }
                    // Terminal resize. Once the sender is gone `recv()` resolves
                    // immediately forever — disable the branch or the select
                    // loop spins at 100% CPU.
                    dims = resize_rx.recv(), if !resize_closed => {
                        match dims {
                            Some((cols, rows)) => {
                                let _ = channel.window_change(cols as u32, rows as u32, 0, 0).await;
                            }
                            None => resize_closed = true,
                        }
                    }
                    // Data from remote and control messages
                    msg = channel.wait() => {
                        match msg {
                            None => break,
                            Some(ChannelMsg::Data { ref data }) => {
                                let _ = output_tx.send(data.to_vec()).await;
                            }
                            Some(ChannelMsg::ExitStatus { exit_status }) => {
                                exit_code = exit_status as i32;
                                if !stdin_closed {
                                    let _ = channel.eof().await;
                                }
                                break;
                            }
                            // EOF may precede exit-status; wait for it or Close.
                            Some(ChannelMsg::Close) => break,
                            _ => {}
                        }
                    }
                    // External cancel signal
                    _ = &mut cancel_rx => break,
                }
            }
            let _ = handle
                .disconnect(russh::Disconnect::ByApplication, "", "en")
                .await;
            let _ = exit_tx.send(exit_code);
        });

        Ok(ShellHandle {
            exit_rx,
            cancel: Some(cancel_tx),
        })
    }

    pub(super) async fn run_interactive_impl(
        &self,
        conn: &Connection,
        recorder: Option<SharedRecorder>,
    ) -> Result<i32, TransportError> {
        use crossterm::terminal::{disable_raw_mode, enable_raw_mode, size};
        use tokio::io::AsyncWriteExt;

        let mut handle = self.connect(conn).await?;
        self.authenticate(&mut handle, conn).await.and_then(|ok| {
            if ok {
                Ok(())
            } else {
                Err(TransportError::Permanent(anyhow!("Authentication failed")))
            }
        })?;

        let mut channel = handle
            .channel_open_session()
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("channel open: {e}")))?;

        let (cols, rows) =
            size().map_err(|e| TransportError::Permanent(anyhow!("terminal size: {e}")))?;
        let term = std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".into());
        channel
            .request_pty(true, &term, cols as u32, rows as u32, 0, 0, &[])
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("PTY request: {e}")))?;
        channel
            .request_shell(true)
            .await
            .map_err(|e| TransportError::Permanent(anyhow!("shell request: {e}")))?;

        enable_raw_mode().map_err(|e| TransportError::Permanent(anyhow!("raw mode: {e}")))?;

        // Keystrokes come from a plain thread, not `tokio::io::stdin()`: Tokio reads stdin
        // on its blocking pool, and the read still pending when the remote shell exits kept
        // the runtime, and so the process, alive until the next key press.
        let (stdin_tx, mut stdin_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(32);
        std::thread::spawn(move || {
            use std::io::Read;
            let mut stdin = std::io::stdin();
            let mut buf = [0u8; 4096];
            loop {
                match stdin.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if stdin_tx.blocking_send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let mut stdout = tokio::io::stdout();
        let mut stdin_closed = false;
        let mut exit_code = 0i32;
        let mut carry = crate::services::pty::Utf8Carry::default();
        let mut dec_buf = String::new();
        #[cfg(unix)]
        let mut sigwinch =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change()).ok();

        loop {
            tokio::select! {
                data = stdin_rx.recv(), if !stdin_closed => {
                    match data {
                        None => { stdin_closed = true; let _ = channel.eof().await; }
                        Some(d) => { let _ = channel.data(d.as_slice()).await; }
                    }
                }
                _ = async {
                    #[cfg(unix)]
                    if let Some(ref mut sig) = sigwinch {
                        let _ = sig.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                    #[cfg(not(unix))]
                    std::future::pending::<()>().await;
                } => {
                    if let Ok((c, r)) = size() {
                        let _ = channel.window_change(c as u32, r as u32, 0, 0).await;
                        if let Some(ref rec) = recorder
                            && let Ok(mut g) = rec.lock() {
                                g.resize(c, r);
                            }
                    }
                }
                msg = channel.wait() => {
                    match msg {
                        None => break,
                        Some(ChannelMsg::Data { ref data }) => {
                            let _ = stdout.write_all(data).await;
                            let _ = stdout.flush().await;
                            if let Some(ref rec) = recorder {
                                dec_buf.clear();
                                carry.decode_into(data, &mut dec_buf);
                                if !dec_buf.is_empty()
                                    && let Ok(mut g) = rec.lock() {
                                        g.output(&dec_buf);
                                    }
                            }
                        }
                        Some(ChannelMsg::ExitStatus { exit_status }) => {
                            exit_code = exit_status as i32;
                            if !stdin_closed { let _ = channel.eof().await; }
                            break;
                        }
                        Some(ChannelMsg::Close) => break,
                        _ => {}
                    }
                }
            }
        }

        if let Some(ref rec) = recorder {
            dec_buf.clear();
            carry.finish_into(&mut dec_buf);
            if !dec_buf.is_empty()
                && let Ok(mut g) = rec.lock()
            {
                g.output(&dec_buf);
            }
        }

        let _ = disable_raw_mode();
        let _ = handle
            .disconnect(russh::Disconnect::ByApplication, "", "en")
            .await;
        Ok(exit_code)
    }
}
