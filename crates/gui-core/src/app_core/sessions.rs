use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::ai::synthesis::{
    ErrorDiagnosisRequest, ErrorDiagnosisResult, SynthesizedRunbook, diagnose_offline_heuristics,
    parse_asciicast_v2, synthesize_runbook_offline,
};
use bayesian_ssh::services::recording::recordings_dir;
use uuid::Uuid;

use super::{AppCore, ReplayEntry};
use crate::ai_control::LiveHandoffItem;
use crate::events::WorkspaceMode;
use crate::osc::CommandBlock;
use crate::transports_live::{TransportProtocol, detect_protocol, mux_attach_command};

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

    /// Accepts an AI `handoff_session` payload: opens or focuses the target host session,
    /// switches to Canvas mode, and pre-fills any `cwd`/`suggested_command` WITHOUT ever
    /// appending a newline (never auto-executes).
    pub fn accept_ai_handoff(&mut self, handoff: &LiveHandoffItem) -> Result<String> {
        let existing_id = self.sessions.list_sessions().into_iter().find_map(|s| {
            if s.title.eq_ignore_ascii_case(&handoff.host) || s.host_uri.contains(&handoff.host) {
                Some(s.id)
            } else {
                None
            }
        });

        let session_id = if let Some(id) = existing_id {
            self.active_session = Some(id);
            id
        } else if let Some(item) = self.fleet.iter().find(|f| {
            f.name.eq_ignore_ascii_case(&handoff.host) || f.host_uri.contains(&handoff.host)
        }) {
            let id = item.id;
            self.connect_fleet_item(id)?
        } else {
            bail!(
                "handoff target '{}' was not found in active workspace '{}'",
                handoff.host,
                self.active_workspace
            );
        };

        self.set_mode(WorkspaceMode::Canvas);

        let clean_cwd = handoff
            .cwd
            .as_deref()
            .map(|s| s.replace(['\r', '\n'], " "))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let clean_cmd = handoff
            .suggested_command
            .as_deref()
            .map(|s| s.replace(['\r', '\n'], " "))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let prefill = match (clean_cwd, clean_cmd) {
            (Some(cwd), Some(cmd)) => {
                let escaped = cwd.replace('\'', "'\\''");
                format!("cd '{escaped}' && {cmd}")
            }
            (None, Some(cmd)) => cmd,
            (Some(cwd), None) => {
                let escaped = cwd.replace('\'', "'\\''");
                format!("cd '{escaped}'")
            }
            (None, None) => String::new(),
        };

        if !prefill.is_empty() {
            let _ = self.write_session_input(session_id, prefill.as_bytes());
        }
        self.ai_control.dismiss_handoff(&handoff.handoff_id);

        if prefill.is_empty() {
            Ok(format!("Focused handoff session on {}", handoff.host))
        } else {
            Ok(format!(
                "Opened {} and pre-filled command (not auto-executed)",
                handoff.host
            ))
        }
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

    /// Builds an [`ErrorDiagnosisRequest`] from the session's last OSC 133 error block
    /// (falling back to any session's latest error block).
    pub fn build_diagnosis_request(&self, session_id: Uuid) -> Option<ErrorDiagnosisRequest> {
        let sessions = self.sessions.list_sessions();
        let target = sessions.iter().find(|s| s.id == session_id);
        let block = target
            .and_then(|s| s.last_error_block.clone())
            .or_else(|| sessions.iter().find_map(|s| s.last_error_block.clone()))?;
        let host_kind = target.map(|s| {
            if s.host_uri.starts_with("k8s://") {
                "kubernetes".to_string()
            } else if s.host_uri.starts_with("local://") {
                "local".to_string()
            } else {
                "ssh".to_string()
            }
        });
        Some(ErrorDiagnosisRequest {
            command: block.command,
            exit_code: block.exit_code.unwrap_or(1),
            cwd: block.cwd,
            host_os: None,
            host_kind,
            output_tail: block.output_tail,
        })
    }

    /// Diagnoses the session's last OSC 133 error block synchronously using offline heuristics
    /// with mandatory secret redaction.
    pub fn diagnose_last_error(&self, session_id: Uuid) -> Option<ErrorDiagnosisResult> {
        let req = self.build_diagnosis_request(session_id)?;
        Some(diagnose_offline_heuristics(&req, &[]))
    }

    /// Pre-fills a single-line command into the active terminal session WITHOUT appending
    /// a newline (never auto-executes). Returns `true` if written to a live session.
    pub fn prefill_command_safe(&mut self, command: &str) -> bool {
        let single_line = command.replace(['\r', '\n'], " ");
        let trimmed = single_line.trim();
        if trimmed.is_empty() {
            return false;
        }
        if let Some(active_id) = self.active_session {
            self.write_session_input(active_id, trimmed.as_bytes())
        } else {
            false
        }
    }

    /// Loads the selected replay entry's `.cast` recording (or preview fallback) into `self.replay_player`.
    pub fn load_replay_into_player(&mut self, replay_idx: usize) -> Result<()> {
        let entry = self
            .replays
            .get(replay_idx)
            .ok_or_else(|| anyhow!("replay index {replay_idx} out of bounds"))?
            .clone();
        if let Some(ref path) = entry.cast_path
            && path.exists()
        {
            return self.replay_player.load_cast(path);
        }
        let synthetic = synthesize_cast_from_entry(&entry);
        self.replay_player.load_cast_str(&synthetic)
    }

    /// Synthesizes a redacted Markdown runbook from the selected replay entry and writes it
    /// to `~/.local/share/bayesian-ssh/runbooks/<safe-slug>.md`.
    pub fn export_replay_runbook(
        &self,
        replay_idx: usize,
    ) -> Result<(PathBuf, SynthesizedRunbook)> {
        let data_dir = dirs::data_local_dir()
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .ok_or_else(|| anyhow!("unable to locate local data directory for runbook export"))?;
        let runbooks_dir = data_dir.join("bayesian-ssh").join("runbooks");
        self.export_replay_runbook_to_dir(replay_idx, &runbooks_dir)
    }

    pub(super) fn export_replay_runbook_to_dir(
        &self,
        replay_idx: usize,
        runbooks_dir: &Path,
    ) -> Result<(PathBuf, SynthesizedRunbook)> {
        let entry = self
            .replays
            .get(replay_idx)
            .ok_or_else(|| anyhow!("replay index {replay_idx} out of bounds"))?;

        let cast_doc = entry
            .cast_path
            .as_deref()
            .filter(|p| p.exists())
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_else(|| synthesize_cast_from_entry(entry));

        let cast = parse_asciicast_v2(&cast_doc).context("parsing asciicast v2 recording")?;
        let runbook = synthesize_runbook_offline(&cast, &[]);

        std::fs::create_dir_all(runbooks_dir).with_context(|| {
            format!(
                "failed to create runbooks directory {}",
                runbooks_dir.display()
            )
        })?;
        let slug = slugify_filename(&format!("{}-{}", entry.host, entry.recorded_at));
        let path = runbooks_dir.join(format!("{slug}.md"));
        std::fs::write(&path, &runbook.markdown)
            .with_context(|| format!("failed to write runbook {}", path.display()))?;

        Ok((path, runbook))
    }
}

fn synthesize_cast_from_entry(entry: &ReplayEntry) -> String {
    let header = serde_json::json!({
        "version": 2,
        "width": 100,
        "height": 28,
        "title": format!("{} ({})", entry.host, entry.recorded_at),
    });
    let mut cast_doc = format!("{header}\n");
    let mut ts = 0.2_f64;
    for line in &entry.preview_lines {
        let payload = if line.ends_with('\n') {
            line.clone()
        } else {
            format!("{line}\r\n")
        };
        let ev = serde_json::json!([ts, "o", payload]);
        cast_doc.push_str(&format!("{ev}\n"));
        ts += 0.5;
    }
    if entry.preview_lines.is_empty() {
        let ev = serde_json::json!([0.1, "o", format!("$ # replay for {}\r\n", entry.host)]);
        cast_doc.push_str(&format!("{ev}\n"));
    }
    cast_doc
}

fn slugify_filename(raw: &str) -> String {
    let mut slug = String::with_capacity(raw.len());
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "replay".to_string()
    } else {
        trimmed.to_string()
    }
}
