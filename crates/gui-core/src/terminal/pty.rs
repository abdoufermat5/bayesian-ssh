use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use alacritty_terminal::Term;
use alacritty_terminal::term::{Config, Osc52};
use alacritty_terminal::vte::ansi::Processor;
use anyhow::{Context, Result, anyhow};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use uuid::Uuid;

use super::listener::SessionEventListener;
use super::{
    MAX_SCROLLBACK_LINES, MIN_SCROLLBACK_LINES, SessionEntry, SessionManager, SessionState,
    SharedPtyChild, TermSize,
};
use crate::events::{CoreEvent, PqcBadge};
use crate::osc::OscTracker;

impl SessionManager {
    pub fn set_scrollback_lines(&self, lines: u32) {
        let clamped = (lines as usize).clamp(MIN_SCROLLBACK_LINES, MAX_SCROLLBACK_LINES);
        self.inner
            .default_scrollback
            .store(clamped, Ordering::Relaxed);
    }

    fn current_scrollback_config(&self) -> Config {
        let scrolling_history = self.default_scrollback_lines();
        Config {
            scrolling_history,
            // Forward OSC 52 reads as CoreEvent::TerminalClipboardReadRequest so the UI can gate them.
            osc52: Osc52::CopyPaste,
            ..Config::default()
        }
    }

    fn spawn_pty_reader_thread(
        &self,
        id: Uuid,
        thread_name: String,
        mut reader: Box<dyn Read + Send>,
        pty_child: SharedPtyChild,
    ) -> Result<()> {
        let manager = self.clone();
        let bus = self.inner.bus.clone();
        thread::Builder::new()
            .name(thread_name)
            .spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => manager.feed_output(id, &buf[..n]),
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                // Wait for child exit WITHOUT holding registry or SessionState locks.
                let child_opt = pty_child
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .take();
                let exit_code = child_opt
                    .and_then(|mut child| child.wait().ok())
                    .map(|status| status.exit_code() as i32);
                let _ = manager.recorder().stop(id);
                bus.emit(CoreEvent::SessionExited {
                    session_id: id,
                    exit_code,
                });
            })
            .context("failed to spawn PTY reader thread")?;
        Ok(())
    }

    pub fn open_local_shell(&self, title: String, cols: u16, rows: u16) -> Result<Uuid> {
        let safe_cols = cols.max(20);
        let safe_rows = rows.max(5);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: safe_rows,
                cols: safe_cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open local PTY")?;

        let shell = std::env::var("SHELL").unwrap_or_else(|_| {
            if cfg!(windows) {
                "powershell.exe".to_string()
            } else {
                "/bin/sh".to_string()
            }
        });
        let mut cmd = CommandBuilder::new(shell);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let child = pair
            .slave
            .spawn_command(cmd)
            .context("failed to spawn shell inside PTY")?;
        drop(pair.slave);

        let reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone PTY reader")?;
        let writer = pair
            .master
            .take_writer()
            .context("failed to acquire PTY writer")?;

        let id = Uuid::new_v4();
        let size = TermSize {
            columns: safe_cols as usize,
            screen_lines: safe_rows as usize,
        };
        let side_effects = Arc::new(Mutex::new(Vec::new()));
        let config = self.current_scrollback_config();
        let pty_child: SharedPtyChild = Arc::new(Mutex::new(Some(child)));
        let entry = Arc::new(SessionEntry {
            state: Mutex::new(SessionState {
                id,
                title,
                host_uri: "local://shell".to_string(),
                workspace: "default".to_string(),
                pqc: PqcBadge::PostQuantum {
                    algorithm: "local-pty".to_string(),
                },
                is_prod: false,
                popped_out: false,
                mux_attached: false,
                term: Term::new(
                    config,
                    &size,
                    SessionEventListener::new(Arc::clone(&side_effects)),
                ),
                side_effects,
                parser: Processor::new(),
                osc: OscTracker::new(),
                generation: 1,
                cached_snapshot: None,
            }),
            pty_writer: Some(Arc::new(Mutex::new(writer))),
            pty_master: Some(Arc::new(Mutex::new(pair.master))),
            pty_child: Some(Arc::clone(&pty_child)),
            output_pending: AtomicBool::new(false),
        });

        {
            let mut guard = self
                .inner
                .registry
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.order.push(id);
            guard.sessions.insert(id, entry);
        }

        self.spawn_pty_reader_thread(id, format!("bssh-pty-{id}"), reader, pty_child)?;
        Ok(id)
    }

    /// Spawns a local PTY running `ssh` to a remote target (`user@host`, optional port,
    /// jump host, and interactive remote command executed with `-t`).
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors open_virtual_session parameters for direct SSH launch"
    )]
    pub fn open_ssh_session(
        &self,
        title: String,
        host_uri: String,
        ssh_destination: &str,
        port: Option<u16>,
        jump_host: Option<&str>,
        remote_command: Option<&str>,
        pqc: PqcBadge,
        is_prod: bool,
        cols: u16,
        rows: u16,
    ) -> Result<Uuid> {
        let safe_cols = cols.max(20);
        let safe_rows = rows.max(5);
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: safe_rows,
                cols: safe_cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .context("failed to open SSH PTY")?;

        let mut cmd = CommandBuilder::new("ssh");
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        let remote_cmd = remote_command.map(str::trim).filter(|c| !c.is_empty());
        if remote_cmd.is_some() {
            cmd.arg("-t");
        }
        if let Some(p) = port {
            cmd.arg("-p");
            cmd.arg(p.to_string());
        }
        if let Some(jump) = jump_host.map(str::trim).filter(|j| !j.is_empty()) {
            cmd.arg("-J");
            cmd.arg(jump);
        }
        cmd.arg(ssh_destination);
        if let Some(rc) = remote_cmd {
            cmd.arg(rc);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .context("failed to spawn ssh inside PTY")?;
        drop(pair.slave);

        let reader = pair
            .master
            .try_clone_reader()
            .context("failed to clone SSH PTY reader")?;
        let writer = pair
            .master
            .take_writer()
            .context("failed to acquire SSH PTY writer")?;

        let id = Uuid::new_v4();
        let size = TermSize {
            columns: safe_cols as usize,
            screen_lines: safe_rows as usize,
        };
        let side_effects = Arc::new(Mutex::new(Vec::new()));
        let config = self.current_scrollback_config();
        let pty_child: SharedPtyChild = Arc::new(Mutex::new(Some(child)));
        let entry = Arc::new(SessionEntry {
            state: Mutex::new(SessionState {
                id,
                title,
                host_uri,
                workspace: "default".to_string(),
                pqc,
                is_prod,
                popped_out: false,
                mux_attached: false,
                term: Term::new(
                    config,
                    &size,
                    SessionEventListener::new(Arc::clone(&side_effects)),
                ),
                side_effects,
                parser: Processor::new(),
                osc: OscTracker::new(),
                generation: 1,
                cached_snapshot: None,
            }),
            pty_writer: Some(Arc::new(Mutex::new(writer))),
            pty_master: Some(Arc::new(Mutex::new(pair.master))),
            pty_child: Some(Arc::clone(&pty_child)),
            output_pending: AtomicBool::new(false),
        });

        {
            let mut guard = self
                .inner
                .registry
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.order.push(id);
            guard.sessions.insert(id, entry);
        }

        self.spawn_pty_reader_thread(id, format!("bssh-ssh-pty-{id}"), reader, pty_child)
            .context("failed to spawn SSH PTY reader thread")?;
        Ok(id)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "public contract signature shared with gui-gpui"
    )]
    pub fn open_virtual_session(
        &self,
        title: String,
        host_uri: String,
        pqc: PqcBadge,
        is_prod: bool,
        cols: u16,
        rows: u16,
        initial_banner: &str,
    ) -> Uuid {
        let id = Uuid::new_v4();
        let size = TermSize {
            columns: cols.max(20) as usize,
            screen_lines: rows.max(5) as usize,
        };
        let side_effects = Arc::new(Mutex::new(Vec::new()));
        let config = self.current_scrollback_config();
        let mut state = SessionState {
            id,
            title,
            host_uri,
            workspace: "default".to_string(),
            pqc,
            is_prod,
            popped_out: false,
            mux_attached: true,
            term: Term::new(
                config,
                &size,
                SessionEventListener::new(Arc::clone(&side_effects)),
            ),
            side_effects,
            parser: Processor::new(),
            osc: OscTracker::new(),
            generation: 1,
            cached_snapshot: None,
        };
        if !initial_banner.is_empty() {
            let bytes = initial_banner.as_bytes();
            let _ = state.osc.feed_bytes(bytes);
            state.parser.advance(&mut state.term, bytes);
        }

        let entry = Arc::new(SessionEntry {
            state: Mutex::new(state),
            pty_writer: None,
            pty_master: None,
            pty_child: None,
            output_pending: AtomicBool::new(false),
        });
        let mut guard = self
            .inner
            .registry
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.order.push(id);
        guard.sessions.insert(id, entry);
        id
    }

    pub fn write_input(&self, id: Uuid, bytes: &[u8]) -> Result<()> {
        let entry = self
            .get_entry(id)
            .ok_or_else(|| anyhow!("session {id} not found"))?;
        if let Some(ref pty_writer) = entry.pty_writer {
            // Never hold registry or SessionState locks across blocking PTY writes.
            let mut writer = pty_writer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            writer.write_all(bytes)?;
            writer.flush()?;
        } else {
            self.feed_output(id, bytes);
        }
        Ok(())
    }

    pub fn close_session(&self, id: Uuid) {
        let removed = {
            let mut guard = self
                .inner
                .registry
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.order.retain(|sid| *sid != id);
            guard.sessions.remove(&id)
        };
        let _ = self.recorder().stop(id);
        if let Some(entry) = removed
            && let Some(ref pty_child) = entry.pty_child
        {
            let mut child_guard = pty_child
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(ref mut child) = *child_guard {
                let _ = child.kill();
            }
        }
    }
}
