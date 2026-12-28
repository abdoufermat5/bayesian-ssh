mod external;
mod ssh;

use std::path::PathBuf;

use anyhow::Result;
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::recording::recordings_dir;
use uuid::Uuid;

use super::AppCore;
use crate::events::WorkspaceMode;
use crate::osc::CommandBlock;

impl AppCore {
    /// Spawns a real interactive local PTY shell, tags it with the active workspace,
    /// focuses it, and switches to Terminal mode.
    pub fn spawn_local_shell(&mut self, title: impl Into<String>) -> Result<Uuid> {
        self.sessions
            .set_scrollback_lines(self.settings.terminal.scrollback_lines);
        let id = self.sessions.open_local_shell(title.into(), 120, 34)?;
        self.sessions
            .set_session_workspace(id, self.active_workspace.clone());
        if self.settings.terminal.auto_record_sessions && !self.is_session_recording(id) {
            let _ = self.start_session_recording(id);
        }
        self.active_session = Some(id);
        self.set_mode(WorkspaceMode::Focus);
        Ok(id)
    }

    /// Spawns a local PTY shell tagged with the active workspace without changing `self.mode`.
    pub fn spawn_local_shell_in_place(&mut self, title: impl Into<String>) -> Result<Uuid> {
        self.sessions
            .set_scrollback_lines(self.settings.terminal.scrollback_lines);
        let id = self.sessions.open_local_shell(title.into(), 120, 34)?;
        self.sessions
            .set_session_workspace(id, self.active_workspace.clone());
        if self.settings.terminal.auto_record_sessions && !self.is_session_recording(id) {
            let _ = self.start_session_recording(id);
        }
        self.active_session = Some(id);
        Ok(id)
    }

    /// Closes a terminal session (and any active external transport stream) and refocuses the next remaining session.
    pub fn close_session_and_refocus(&mut self, id: Uuid) {
        self.transports.close(id);
        self.sessions.close_session(id);
        if self.active_session == Some(id) {
            self.active_session = self.sessions.list_sessions().first().map(|s| s.id);
        }
    }

    /// Writes input bytes to either an active external protocol transport or the session PTY.
    pub fn write_session_input(&self, id: Uuid, bytes: &[u8]) -> bool {
        if self.transports.has_transport(id) {
            self.transports.write_input(id, bytes)
        } else {
            self.sessions.write_input(id, bytes).is_ok()
        }
    }

    /// Resizes both the terminal grid/PTY and any attached external protocol transport.
    pub fn resize_session(&self, id: Uuid, cols: u16, rows: u16) {
        let _ = self.sessions.resize(id, cols, rows);
        if self.transports.has_transport(id) {
            let _ = self.transports.resize(id, cols, rows);
        }
    }

    pub fn is_session_recording(&self, session_id: Uuid) -> bool {
        self.recorder.is_recording(session_id)
    }

    pub fn start_session_recording(&mut self, session_id: Uuid) -> Result<PathBuf> {
        let dir = AppConfig::load(Some(self.active_workspace.clone()))
            .map(|cfg| recordings_dir(&cfg))
            .unwrap_or_else(|_| {
                dirs::config_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("bayesian-ssh")
                    .join("recordings")
            });
        let host_label = self
            .sessions
            .list_sessions()
            .into_iter()
            .find(|s| s.id == session_id)
            .map(|s| s.title)
            .unwrap_or_else(|| "session".to_string());
        let (cols, rows) = self
            .sessions
            .grid_dimensions(session_id)
            .unwrap_or((120, 34));
        self.recorder
            .start(session_id, &host_label, cols as u16, rows as u16, &dir)
    }

    pub fn stop_session_recording(&mut self, session_id: Uuid) -> Option<PathBuf> {
        let path = self.recorder.stop(session_id)?;
        self.reload_from_db();
        Some(path)
    }

    pub fn search_terminal_lines(&self, session_id: Uuid, query: &str) -> Vec<usize> {
        self.sessions.search_lines(session_id, query)
    }

    pub fn last_command_block(&self, session_id: Uuid) -> Option<CommandBlock> {
        self.sessions.last_command_block(session_id)
    }
}
