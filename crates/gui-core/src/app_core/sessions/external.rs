use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use bayesian_ssh::services::ai::synthesis::{
    ErrorDiagnosisRequest, ErrorDiagnosisResult, SynthesizedRunbook, diagnose_offline_heuristics,
    parse_asciicast_v2, synthesize_runbook_offline,
};
use uuid::Uuid;

use crate::ai_control::LiveHandoffItem;
use crate::app_core::{AppCore, ReplayEntry};
use crate::events::WorkspaceMode;

impl AppCore {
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

    /// Builds an [`ErrorDiagnosisRequest`] strictly from the specified session's last
    /// OSC 133 error block, falling back to that session's live OSC 7 `cwd` when the
    /// block did not record one. Never falls back to another session's error block.
    pub fn build_diagnosis_request(&self, session_id: Uuid) -> Option<ErrorDiagnosisRequest> {
        let sessions = self.sessions.list_sessions();
        let target = sessions.into_iter().find(|s| s.id == session_id)?;
        let block = target.last_error_block?;
        let cwd = block.cwd.or(target.cwd);
        let host_kind = if target.host_uri.starts_with("k8s://") {
            "kubernetes".to_string()
        } else if target.host_uri.starts_with("local://") {
            "local".to_string()
        } else {
            "ssh".to_string()
        };
        Some(ErrorDiagnosisRequest {
            command: block.command,
            exit_code: block.exit_code.unwrap_or(1),
            cwd,
            host_os: None,
            host_kind: Some(host_kind),
            output_tail: block.output_tail,
        })
    }

    /// Diagnoses the session's last OSC 133 error block synchronously using offline heuristics
    /// with mandatory secret redaction.
    pub fn diagnose_last_error(&self, session_id: Uuid) -> Option<ErrorDiagnosisResult> {
        let req = self.build_diagnosis_request(session_id)?;
        Some(diagnose_offline_heuristics(&req, &[]))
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

    pub(in crate::app_core) fn export_replay_runbook_to_dir(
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

#[cfg(test)]
mod tests {
    use crate::app_core::AppCore;
    use crate::events::PqcBadge;

    #[test]
    fn build_diagnosis_request_is_strictly_scoped_and_uses_live_cwd() {
        let core = AppCore::with_test_fixtures();
        let sess_a = core.sessions.open_virtual_session(
            "host-a".into(),
            "ssh://ops@host-a:22".into(),
            PqcBadge::Unknown,
            false,
            80,
            24,
            "",
        );
        let sess_b = core.sessions.open_virtual_session(
            "host-b".into(),
            "local://shell".into(),
            PqcBadge::Unknown,
            false,
            80,
            24,
            "",
        );
        let sess_c = core.sessions.open_virtual_session(
            "host-c".into(),
            "k8s://pod-0".into(),
            PqcBadge::Unknown,
            false,
            80,
            24,
            "",
        );

        // Session A fails with explicit block cwd.
        core.sessions.feed_output(
            sess_a,
            b"\x1b]7;file://host-a/etc/nginx\x07\x1b]133;B\x07nginx -t\x1b]133;C\x07syntax error\n\x1b]133;D;1\x07",
        );
        // Session C fails before OSC 7 arrives, then emits OSC 7 later.
        core.sessions.feed_output(
            sess_c,
            b"\x1b]133;B\x07false\x1b]133;C\x07boom\n\x1b]133;D;2\x07\x1b]7;file://host-c/srv/live\x07",
        );

        // Session B has no error block — must NOT leak Session A's error.
        assert!(core.build_diagnosis_request(sess_b).is_none());

        // Session C falls back to its own live OSC 7 cwd.
        let req_c = core
            .build_diagnosis_request(sess_c)
            .expect("session C diagnosis request");
        assert_eq!(req_c.command, "false");
        assert_eq!(req_c.exit_code, 2);
        assert_eq!(req_c.cwd.as_deref(), Some("/srv/live"));
        assert_eq!(req_c.host_kind.as_deref(), Some("kubernetes"));

        let req_a = core
            .build_diagnosis_request(sess_a)
            .expect("session A diagnosis request");
        assert_eq!(req_a.cwd.as_deref(), Some("/etc/nginx"));
        assert_eq!(req_a.host_kind.as_deref(), Some("ssh"));
    }
}
