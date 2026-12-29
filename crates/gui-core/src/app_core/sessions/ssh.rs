use anyhow::{Result, anyhow, bail};
use uuid::Uuid;

use crate::app_core::AppCore;
use crate::events::WorkspaceMode;
use crate::transports_live::{TransportProtocol, detect_protocol, mux_attach_command};

impl AppCore {
    /// Connects to a fleet host: spawns a real `ssh` PTY when the host has an SSH address
    /// (honoring `self.settings.mux_mode` and bastion), or opens a live protocol session via
    /// `self.transports` when it only has a console URI (`pve://`, `vsphere://`, `k8s://`,
    /// `docker://`, `ssm://`).
    pub fn connect_fleet_item(&mut self, fleet_id: Uuid) -> Result<Uuid> {
        let Some(item) = self.fleet.iter().find(|f| f.id == fleet_id).cloned() else {
            bail!("fleet host not found");
        };

        let conn = self
            .open_active_db()
            .ok()
            .and_then(|db| db.connection(&item.id.to_string()).ok().flatten());
        let has_ssh = conn.as_ref().map(|c| c.has_ssh_host()).unwrap_or_else(|| {
            item.has_ssh_host || detect_protocol(&item.host_uri) == TransportProtocol::Ssh
        });

        if has_ssh {
            if let Some(existing) = self
                .sessions
                .list_sessions()
                .into_iter()
                .find(|s| s.host_uri == item.host_uri)
            {
                self.active_session = Some(existing.id);
                self.set_mode(WorkspaceMode::Focus);
                return Ok(existing.id);
            }

            let (dest, port) = if let Some(ref c) = conn {
                (format!("{}@{}", c.user, c.host), Some(c.port))
            } else if let Some(rest) = item.host_uri.strip_prefix("ssh://") {
                match rest.rsplit_once(':') {
                    Some((host_part, port_str)) if port_str.parse::<u16>().is_ok() => {
                        (host_part.to_string(), port_str.parse::<u16>().ok())
                    }
                    _ => (rest.to_string(), None),
                }
            } else {
                (item.host_uri.clone(), None)
            };

            let mux_cmd = mux_attach_command(self.settings.mux_mode.as_str(), &item.name);
            self.sessions
                .set_scrollback_lines(self.settings.terminal.scrollback_lines);
            let id = self.sessions.open_ssh_session(
                item.name.clone(),
                item.host_uri.clone(),
                &dest,
                port,
                item.bastion.as_deref(),
                mux_cmd.as_deref(),
                item.pqc.clone(),
                item.is_prod,
                120,
                34,
            )?;
            self.sessions
                .set_session_workspace(id, self.active_workspace.clone());
            if self.settings.terminal.auto_record_sessions && !self.is_session_recording(id) {
                let _ = self.start_session_recording(id);
            }
            self.active_session = Some(id);
            self.set_mode(WorkspaceMode::Focus);
            return Ok(id);
        }

        let console_uri = conn
            .as_ref()
            .and_then(|c| c.effective_console_uri().map(str::to_string))
            .or_else(|| item.console_uri.clone())
            .or_else(|| {
                (detect_protocol(&item.host_uri) != TransportProtocol::Ssh)
                    .then(|| item.host_uri.clone())
            })
            .ok_or_else(|| {
                anyhow!(
                    "host '{}' has neither an SSH address nor a console URI",
                    item.name
                )
            })?;

        self.open_console_uri(
            item.name,
            console_uri,
            item.pqc,
            item.is_prod,
            conn.as_ref(),
        )
    }

    /// Explicitly opens a fleet host's out-of-band console URI (`pve://`, `vsphere://`,
    /// `k8s://`, `docker://`, `ssm://`) via [`ExternalTransportRegistry`], even when the
    /// host also has a reachable SSH address.
    pub fn connect_fleet_item_console(&mut self, fleet_id: Uuid) -> Result<Uuid> {
        let Some(item) = self.fleet.iter().find(|f| f.id == fleet_id).cloned() else {
            bail!("fleet host not found");
        };
        let conn = self
            .open_active_db()
            .ok()
            .and_then(|db| db.connection(&item.id.to_string()).ok().flatten());
        let console_uri = conn
            .as_ref()
            .and_then(|c| c.effective_console_uri().map(str::to_string))
            .or_else(|| item.console_uri.clone())
            .or_else(|| {
                (detect_protocol(&item.host_uri) != TransportProtocol::Ssh)
                    .then(|| item.host_uri.clone())
            })
            .ok_or_else(|| anyhow!("host '{}' does not have a console URI", item.name))?;

        self.open_console_uri(
            item.name,
            console_uri,
            item.pqc,
            item.is_prod,
            conn.as_ref(),
        )
    }

    fn open_console_uri(
        &mut self,
        name: String,
        console_uri: String,
        pqc: crate::events::PqcBadge,
        is_prod: bool,
        conn: Option<&bayesian_ssh::models::Connection>,
    ) -> Result<Uuid> {
        if let Some(existing) = self
            .sessions
            .list_sessions()
            .into_iter()
            .find(|s| s.host_uri == console_uri)
        {
            self.active_session = Some(existing.id);
            self.set_mode(WorkspaceMode::Focus);
            return Ok(existing.id);
        }

        self.sessions
            .set_scrollback_lines(self.settings.terminal.scrollback_lines);
        let id = self.transports.open_protocol_session(
            &self.sessions,
            name,
            console_uri,
            pqc,
            is_prod,
            conn,
            120,
            34,
        )?;
        self.sessions
            .set_session_workspace(id, self.active_workspace.clone());
        if self.settings.terminal.auto_record_sessions && !self.is_session_recording(id) {
            let _ = self.start_session_recording(id);
        }
        self.active_session = Some(id);
        self.set_mode(WorkspaceMode::Focus);
        Ok(id)
    }

    /// Sends raw terminal input bytes either to all unlocked broadcast targets
    /// (when broadcast mode is active) or to the active session. Returns target count.
    pub fn send_input_active(&mut self, bytes: &[u8]) -> usize {
        if bytes.is_empty() {
            return 0;
        }
        if self.broadcast_active {
            let mut sent = 0usize;
            for target_id in self.broadcast.dispatchable_targets() {
                if self.write_session_input(target_id, bytes) {
                    sent += 1;
                }
            }
            sent
        } else if let Some(active_id) = self.active_session {
            usize::from(self.write_session_input(active_id, bytes))
        } else {
            0
        }
    }

    /// Strips ANSI/OSC escape sequences and control characters (preserving `\t`),
    /// collapses newline runs to single spaces, and trims leading/trailing whitespace.
    pub fn sanitize_shell_prefill(cmd: &str) -> String {
        let mut out = String::with_capacity(cmd.len());
        let mut chars = cmd.chars().peekable();
        let mut pending_newline_space = false;

        while let Some(ch) = chars.next() {
            if ch == '\x1b' {
                match chars.peek().copied() {
                    Some('[') => {
                        // CSI sequence: consume until final byte in 0x40..=0x7E.
                        chars.next();
                        for c in chars.by_ref() {
                            if ('@'..='~').contains(&c) {
                                break;
                            }
                        }
                    }
                    Some(']' | 'P' | '^' | '_' | 'X') => {
                        // OSC/DCS/PM/APC/SOS sequence: consume until BEL or ST (ESC \).
                        chars.next();
                        while let Some(c) = chars.next() {
                            if c == '\x07' {
                                break;
                            }
                            if c == '\x1b' && chars.peek() == Some(&'\\') {
                                chars.next();
                                break;
                            }
                        }
                    }
                    Some(_) => {
                        // Consume intermediate bytes (0x20..=0x2F) and final byte (0x30..=0x7E).
                        for c in chars.by_ref() {
                            if !(' '..='/').contains(&c) {
                                break;
                            }
                        }
                    }
                    None => {}
                }
                continue;
            }
            if ch == '\r' || ch == '\n' {
                pending_newline_space = true;
                continue;
            }
            if ch != '\t' && (ch.is_control() || ('\u{0080}'..='\u{009f}').contains(&ch)) {
                continue;
            }
            if pending_newline_space {
                if !out.is_empty() && !out.ends_with(' ') && ch != ' ' {
                    out.push(' ');
                }
                pending_newline_space = false;
            }
            out.push(ch);
        }

        out.trim().to_string()
    }

    /// Pre-fills a sanitized single-line command into the active terminal session WITHOUT
    /// appending a newline (never auto-executes). Returns `true` if written to a live session.
    pub fn prefill_command_safe(&mut self, command: &str) -> bool {
        let Some(active_id) = self.active_session else {
            return false;
        };
        self.prefill_command_to_session(active_id, command)
    }

    /// Pre-fills a sanitized single-line command into the specified session's PTY WITHOUT
    /// appending a newline (never auto-executes, never broadcasts).
    pub fn prefill_command_to_session(&mut self, session_id: Uuid, cmd: &str) -> bool {
        let sanitized = Self::sanitize_shell_prefill(cmd);
        if sanitized.is_empty() {
            return false;
        }
        self.write_session_input(session_id, sanitized.as_bytes())
    }

    /// Sanitizes and sends a single-line command followed by `\n` directly to the
    /// specified session's PTY. Never broadcasts to other sessions.
    pub fn send_agent_command_to_session(&mut self, session_id: Uuid, cmd: &str) -> bool {
        let sanitized = Self::sanitize_shell_prefill(cmd);
        if sanitized.is_empty() {
            return false;
        }
        let mut payload = sanitized;
        payload.push('\n');
        self.write_session_input(session_id, payload.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::AppCore;

    #[test]
    fn sanitize_shell_prefill_strips_escapes_and_controls() {
        assert_eq!(
            AppCore::sanitize_shell_prefill("  \x1b[31mrm\x1b[0m \x1b]0;title\x07file\n  "),
            "rm file"
        );
        assert_eq!(
            AppCore::sanitize_shell_prefill("echo a\r\n\r\nb\nc"),
            "echo a b c"
        );
        assert_eq!(
            AppCore::sanitize_shell_prefill("echo\x00\x03\x07\x7f\tok\x1b]8;;url\x1b\\!"),
            "echo\tok!"
        );
        assert_eq!(
            AppCore::sanitize_shell_prefill("\x1b[200~injected\x1b[201~"),
            "injected"
        );
        assert_eq!(
            AppCore::sanitize_shell_prefill("\x1b[31m\x1b[0m\r\n\x03"),
            ""
        );
    }
}
