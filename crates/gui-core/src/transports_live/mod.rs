//! Live external interactive protocol transports for `bssh-gui-core`.
//!
//! Bridges non-SSH and cloud-native URIs (`pve://`, `vsphere://`, `k8s://`,
//! `docker://`, `ssm://`) plus SSH/mux auto-reattach helpers into
//! [`SessionManager`] virtual terminal streams.

mod drivers;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::Result;
use bayesian_ssh::models::Connection;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::events::{CoreEvent, EventBus, PqcBadge, ToastLevel};
use crate::terminal::SessionManager;
pub use drivers::{SsmTarget, parse_ssm_target};

fn transport_runtime() -> &'static tokio::runtime::Runtime {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("bssh-transports")
            .build()
            .expect("failed to initialize transport tokio runtime")
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportProtocol {
    Ssh,
    Proxmox,
    Vmware,
    Kubernetes,
    Docker,
    Ssm,
}

/// Detect the target protocol from a connection or host URI.
pub fn detect_protocol(host_uri: &str) -> TransportProtocol {
    let lowered = host_uri.trim().to_ascii_lowercase();
    if lowered.starts_with("pve://") {
        TransportProtocol::Proxmox
    } else if lowered.starts_with("vsphere://") {
        TransportProtocol::Vmware
    } else if lowered.starts_with("k8s://") {
        TransportProtocol::Kubernetes
    } else if lowered.starts_with("docker://") {
        TransportProtocol::Docker
    } else if lowered.starts_with("ssm://") {
        TransportProtocol::Ssm
    } else {
        TransportProtocol::Ssh
    }
}

/// Build a POSIX-safe SSH remote command that attaches or creates a multiplexer session
/// (`tmux` or `bssh-mux`) and falls back gracefully when the binary is unavailable remotely.
pub fn mux_attach_command(mode: &str, session_name: &str) -> Option<String> {
    let safe = sanitize_mux_session_name(session_name);
    let path_setup = r#"PATH="$PATH:$HOME/.local/bin:/usr/local/bin:/opt/homebrew/bin""#;
    match mode.trim().to_ascii_lowercase().as_str() {
        "tmux" => Some(format!(
            "sh -c '{path_setup}; if command -v tmux >/dev/null 2>&1; then exec tmux new-session -A -s {safe}; else printf \"\\033[2m[bssh] tmux not installed on remote host; starting plain shell.\\033[0m\\n\" >&2; exec \"${{SHELL:-/bin/sh}}\" -l; fi'"
        )),
        "bssh-mux" | "bssh_mux" => Some(format!(
            "sh -c '{path_setup}; if command -v bssh-mux >/dev/null 2>&1 && bssh-mux attach-or-new --help >/dev/null 2>&1 && bssh-mux attach-or-new {safe}; then exit 0; fi; if command -v tmux >/dev/null 2>&1; then printf \"\\033[2m[bssh] bssh-mux unavailable on remote host; falling back to tmux.\\033[0m\\n\" >&2; exec tmux new-session -A -s {safe}; elif command -v screen >/dev/null 2>&1; then printf \"\\033[2m[bssh] bssh-mux unavailable on remote host; falling back to screen.\\033[0m\\n\" >&2; exec screen -d -R {safe}; else printf \"\\033[2m[bssh] bssh-mux unavailable on remote host; starting plain shell.\\033[0m\\n\" >&2; exec \"${{SHELL:-/bin/sh}}\" -l; fi'"
        )),
        _ => None,
    }
}

fn sanitize_mux_session_name(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if cleaned.len() >= 64 {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            cleaned.push(ch);
        } else if ch.is_whitespace() || matches!(ch, '/' | ':' | '@') {
            cleaned.push('_');
        }
    }
    let trimmed = cleaned.trim_matches(['-', '_', '.']);
    if trimmed.is_empty() {
        "bssh".to_string()
    } else {
        trimmed.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TransportControl {
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Close,
}

#[derive(Default)]
struct RegistryInner {
    channels: HashMap<Uuid, mpsc::UnboundedSender<TransportControl>>,
    bus: Option<EventBus>,
    workspace: Option<String>,
}

#[derive(Clone, Default)]
pub struct ExternalTransportRegistry {
    inner: Arc<Mutex<RegistryInner>>,
}

impl ExternalTransportRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_bus(bus: EventBus) -> Self {
        Self {
            inner: Arc::new(Mutex::new(RegistryInner {
                channels: HashMap::new(),
                bus: Some(bus),
                workspace: None,
            })),
        }
    }

    pub fn set_bus(&self, bus: EventBus) {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).bus = Some(bus);
    }

    pub fn set_workspace(&self, workspace: String) {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .workspace = Some(workspace);
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "matches gui-core protocol session contract"
    )]
    pub fn open_protocol_session(
        &self,
        sessions: &SessionManager,
        title: String,
        host_uri: String,
        pqc: PqcBadge,
        is_prod: bool,
        conn: Option<&Connection>,
        cols: u16,
        rows: u16,
    ) -> Result<Uuid> {
        let protocol = detect_protocol(&host_uri);
        let safe_cols = cols.max(20);
        let safe_rows = rows.max(5);
        let banner =
            format!("\x1b[2m[bssh] Connecting ({protocol:?}) -> {host_uri} ...\x1b[0m\r\n");
        let session_id = sessions.open_virtual_session(
            title,
            host_uri.clone(),
            pqc,
            is_prod,
            safe_cols,
            safe_rows,
            &banner,
        );

        let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel();
        let (bus, workspace) = {
            let mut guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            guard.channels.insert(session_id, ctrl_tx);
            (guard.bus.clone(), guard.workspace.clone())
        };

        let sessions_clone = sessions.clone();
        let conn_owned = conn.cloned();
        let registry = self.clone();

        transport_runtime().spawn(async move {
            let outcome = drivers::run_protocol_stream(
                protocol,
                &host_uri,
                conn_owned.as_ref(),
                workspace.as_deref(),
                safe_cols,
                safe_rows,
                &sessions_clone,
                session_id,
                ctrl_rx,
            )
            .await;

            if let Err(err) = outcome {
                let msg = format!("\r\n\x1b[31m[bssh] Transport error: {err}\x1b[0m\r\n");
                sessions_clone.feed_output(session_id, msg.as_bytes());
                if let Some(bus) = bus {
                    bus.emit(CoreEvent::Toast {
                        level: ToastLevel::Error,
                        message: format!("{protocol:?} transport failed: {err}"),
                    });
                }
            } else {
                sessions_clone.feed_output(
                    session_id,
                    b"\r\n\x1b[2m[bssh] Remote transport stream closed.\x1b[0m\r\n",
                );
            }

            registry
                .inner
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .channels
                .remove(&session_id);
        });

        Ok(session_id)
    }

    pub fn has_transport(&self, session_id: Uuid) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .channels
            .contains_key(&session_id)
    }

    pub fn write_input(&self, session_id: Uuid, bytes: &[u8]) -> bool {
        let tx = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .channels
            .get(&session_id)
            .cloned();
        tx.is_some_and(|ch| ch.send(TransportControl::Input(bytes.to_vec())).is_ok())
    }

    pub fn resize(&self, session_id: Uuid, cols: u16, rows: u16) -> bool {
        let tx = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .channels
            .get(&session_id)
            .cloned();
        tx.is_some_and(|ch| ch.send(TransportControl::Resize { cols, rows }).is_ok())
    }

    pub fn close(&self, session_id: Uuid) {
        let removed = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .channels
            .remove(&session_id);
        if let Some(tx) = removed {
            let _ = tx.send(TransportControl::Close);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bayesian_ssh::services::transport::docker_exec::DockerExecTarget;
    use bayesian_ssh::services::transport::k8s_exec::K8sExecTarget;
    use bayesian_ssh::services::transport::proxmox_termproxy::ProxmoxConsoleTarget;
    use bayesian_ssh::services::transport::vmware_console::VmwareConsoleTarget;

    #[test]
    fn detects_all_six_protocol_schemes() {
        assert_eq!(detect_protocol("ssh://ops@prod-01"), TransportProtocol::Ssh);
        assert_eq!(detect_protocol("ops@prod-01"), TransportProtocol::Ssh);
        assert_eq!(
            detect_protocol("pve://node01/lxc/104"),
            TransportProtocol::Proxmox
        );
        assert_eq!(
            detect_protocol("vsphere://vc01.local/vm-42"),
            TransportProtocol::Vmware
        );
        assert_eq!(
            detect_protocol("k8s://prod-ctx/default/api/app"),
            TransportProtocol::Kubernetes
        );
        assert_eq!(
            detect_protocol("docker://web-01?shell=/bin/bash"),
            TransportProtocol::Docker
        );
        assert_eq!(
            detect_protocol("ssm://i-0123456789abcdef0?region=eu-west-1"),
            TransportProtocol::Ssm
        );
    }

    #[test]
    fn parses_protocol_target_uris() {
        assert!(ProxmoxConsoleTarget::parse("pve://node01/qemu/201?serial=serial0").is_ok());
        assert!(VmwareConsoleTarget::parse("vsphere://vc01.local/vm-42?mode=serial").is_ok());
        assert!(K8sExecTarget::parse("k8s://default/api-pod").is_ok());
        assert!(DockerExecTarget::parse("docker://prod/api?user=app").is_ok());

        let ssm = parse_ssm_target("ssm://eu-west-1/i-0abcdef?profile=prod", None).unwrap();
        assert_eq!(ssm.instance_id, "i-0abcdef");
        assert_eq!(ssm.region.as_deref(), Some("eu-west-1"));
        assert_eq!(ssm.profile.as_deref(), Some("prod"));

        let ssm_direct = parse_ssm_target("ssm://i-012345?region=us-east-1", None).unwrap();
        assert_eq!(ssm_direct.instance_id, "i-012345");
        assert_eq!(ssm_direct.region.as_deref(), Some("us-east-1"));
    }

    #[test]
    fn builds_sanitized_mux_attach_commands() {
        let tmux_cmd = mux_attach_command("tmux", "prod/web@01; rm -rf /").unwrap();
        assert!(tmux_cmd.starts_with("sh -c '"));
        assert!(tmux_cmd.contains("command -v tmux"));
        assert!(tmux_cmd.contains("exec tmux new-session -A -s prod_web_01_rm_-rf;"));
        assert!(tmux_cmd.contains("exec \"${SHELL:-/bin/sh}\" -l;"));
        assert!(!tmux_cmd.contains("rm -rf /"));

        let bssh_cmd = mux_attach_command("bssh-mux", "api-worker.1").unwrap();
        assert!(bssh_cmd.starts_with("sh -c '"));
        assert!(bssh_cmd.contains("command -v bssh-mux"));
        assert!(bssh_cmd.contains("bssh-mux attach-or-new api-worker.1;"));
        assert!(bssh_cmd.contains("exec tmux new-session -A -s api-worker.1;"));
        assert!(bssh_cmd.contains("exec screen -d -R api-worker.1;"));
        assert!(bssh_cmd.contains("exec \"${SHELL:-/bin/sh}\" -l;"));

        let fallback_name = mux_attach_command("tmux", "///").unwrap();
        assert!(fallback_name.contains("exec tmux new-session -A -s bssh;"));
        assert_eq!(mux_attach_command("none", "main"), None);
    }

    #[cfg(unix)]
    #[test]
    fn mux_attach_command_falls_back_gracefully_without_mux_binaries() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let fake_bin = tmp.path().join("bin");
        std::fs::create_dir_all(&fake_bin).unwrap();
        std::os::unix::fs::symlink("/bin/sh", fake_bin.join("sh")).unwrap();

        let fake_shell = tmp.path().join("fake-shell.sh");
        std::fs::write(&fake_shell, "#!/bin/sh\nprintf 'SHELL_OK:%s\\n' \"$1\"\n").unwrap();
        std::fs::set_permissions(&fake_shell, std::fs::Permissions::from_mode(0o755)).unwrap();

        let cmd = mux_attach_command("bssh-mux", "ipa01").unwrap();

        // 1) Working bssh-mux binary on PATH is used directly.
        let fake_mux = fake_bin.join("bssh-mux");
        std::fs::write(
            &fake_mux,
            "#!/bin/sh\nif [ \"$2\" = \"--help\" ]; then exit 0; fi\nprintf 'MUX_OK:%s:%s\\n' \"$1\" \"$2\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&fake_mux, std::fs::Permissions::from_mode(0o755)).unwrap();

        let out_mux = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(&cmd)
            .env_clear()
            .env("HOME", tmp.path())
            .env("PATH", &fake_bin)
            .env("SHELL", &fake_shell)
            .output()
            .unwrap();
        assert!(
            out_mux.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out_mux.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out_mux.stdout).trim(),
            "MUX_OK:attach-or-new:ipa01"
        );

        // 2) Outdated bssh-mux (lacking attach-or-new) falls back cleanly to tmux without error spam.
        std::fs::write(&fake_mux, "#!/bin/sh\nexit 2\n").unwrap();
        let fake_tmux = fake_bin.join("tmux");
        std::fs::write(&fake_tmux, "#!/bin/sh\nprintf 'TMUX_OK:%s\\n' \"$*\"\n").unwrap();
        std::fs::set_permissions(&fake_tmux, std::fs::Permissions::from_mode(0o755)).unwrap();

        let out_tmux = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(&cmd)
            .env_clear()
            .env("HOME", tmp.path())
            .env("PATH", &fake_bin)
            .env("SHELL", &fake_shell)
            .output()
            .unwrap();
        let stderr_tmux = String::from_utf8_lossy(&out_tmux.stderr);
        assert!(out_tmux.status.success(), "stderr: {stderr_tmux}");
        assert!(
            !stderr_tmux.contains("command not found"),
            "stderr: {stderr_tmux}"
        );
        assert!(
            stderr_tmux.contains("falling back to tmux"),
            "stderr: {stderr_tmux}"
        );
        assert_eq!(
            String::from_utf8_lossy(&out_tmux.stdout).trim(),
            "TMUX_OK:new-session -A -s ipa01"
        );

        // 3) No usable mux binary on PATH falls back cleanly to plain login shell.
        std::fs::remove_file(&fake_tmux).unwrap();
        let out_shell = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(&cmd)
            .env_clear()
            .env("HOME", tmp.path())
            .env("PATH", &fake_bin)
            .env("SHELL", &fake_shell)
            .output()
            .unwrap();
        let stderr_shell = String::from_utf8_lossy(&out_shell.stderr);
        assert!(out_shell.status.success(), "stderr: {stderr_shell}");
        assert!(
            !stderr_shell.contains("command not found"),
            "stderr: {stderr_shell}"
        );
        assert!(
            stderr_shell.contains("starting plain shell"),
            "stderr: {stderr_shell}"
        );
        assert_eq!(
            String::from_utf8_lossy(&out_shell.stdout).trim(),
            "SHELL_OK:-l"
        );
    }

    #[test]
    fn registry_lifecycle_write_resize_close() {
        let registry = ExternalTransportRegistry::new();
        let id = Uuid::new_v4();
        let (tx, mut rx) = mpsc::unbounded_channel();
        registry.inner.lock().unwrap().channels.insert(id, tx);

        assert!(registry.has_transport(id));
        assert!(registry.write_input(id, b"ls\n"));
        assert!(registry.resize(id, 120, 40));

        assert_eq!(
            rx.try_recv().unwrap(),
            TransportControl::Input(b"ls\n".to_vec())
        );
        assert_eq!(
            rx.try_recv().unwrap(),
            TransportControl::Resize {
                cols: 120,
                rows: 40
            }
        );

        registry.close(id);
        assert!(!registry.has_transport(id));
        assert_eq!(rx.try_recv().unwrap(), TransportControl::Close);
        assert!(!registry.write_input(id, b"after-close"));
    }
}
