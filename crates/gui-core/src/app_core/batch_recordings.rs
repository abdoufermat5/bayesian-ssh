//! Batch SSH command execution with bounded-timeout stdout/stderr capture,
//! plus on-disk `.cast` recording discovery for the Replay workbench.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::recording::recordings_dir;
use chrono::DateTime;
use uuid::Uuid;

use super::{AppCore, BatchHostOutput, ReplayEntry};
use crate::replay_player::probe_cast_file;
use crate::transports_live::{TransportProtocol, detect_protocol};

const BATCH_SSH_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BATCH_OUTPUT_BYTES: usize = 4096;
const MAX_BATCH_CONCURRENCY: usize = 8;

struct OwnedSshBatchTarget {
    slot: usize,
    host_name: String,
    dest: String,
    port: Option<u16>,
    bastion: Option<String>,
    key_path: Option<String>,
    forward_agent: bool,
}

impl AppCore {
    /// Executes a command across multiple selected fleet hosts, capturing per-host
    /// stdout/stderr in `self.last_batch_results`. SSH targets run in parallel across
    /// up to 8 concurrent worker threads while preserving original target ordering.
    pub fn run_batch_command(&mut self, fleet_ids: &[Uuid], command: &str) -> Result<String> {
        let trimmed = command.trim();
        if fleet_ids.is_empty() {
            bail!("select at least one host for batch execution");
        }
        if trimmed.is_empty() {
            bail!("batch command cannot be empty");
        }

        let db = self.open_active_db().ok();
        let mut slots: Vec<Option<BatchHostOutput>> = vec![None; fleet_ids.len()];
        let mut ssh_targets: Vec<OwnedSshBatchTarget> = Vec::new();

        for (slot, &fleet_id) in fleet_ids.iter().enumerate() {
            let Some(item) = self.fleet.iter().find(|f| f.id == fleet_id).cloned() else {
                slots[slot] = Some(BatchHostOutput {
                    host_name: fleet_id.to_string(),
                    success: false,
                    output: "Host not found in active workspace".to_string(),
                });
                continue;
            };

            let protocol = detect_protocol(&item.host_uri);
            if protocol == TransportProtocol::Ssh
                && let Some(rest) = item.host_uri.strip_prefix("ssh://")
            {
                let (dest, port) = match rest.rsplit_once(':') {
                    Some((host_part, port_str)) if port_str.parse::<u16>().is_ok() => {
                        (host_part, port_str.parse::<u16>().ok())
                    }
                    _ => (rest, None),
                };
                let conn = db
                    .as_ref()
                    .and_then(|d| d.connection(&item.id.to_string()).ok().flatten());
                let (key_path, forward_agent) =
                    conn.map_or((None, false), |c| (c.key_path, c.forward_agent));
                ssh_targets.push(OwnedSshBatchTarget {
                    slot,
                    host_name: item.name,
                    dest: dest.to_string(),
                    port,
                    bastion: item.bastion,
                    key_path,
                    forward_agent,
                });
            } else {
                let payload = format!("{trimmed}\r");
                let out = match self.connect_fleet_item(fleet_id) {
                    Ok(session_id) if self.write_session_input(session_id, payload.as_bytes()) => {
                        BatchHostOutput {
                            host_name: item.name,
                            success: true,
                            output: format!("Dispatched to live {} session", item.source_kind),
                        }
                    }
                    Ok(_) => BatchHostOutput {
                        host_name: item.name,
                        success: false,
                        output: "Failed to write command to live session".to_string(),
                    },
                    Err(err) => BatchHostOutput {
                        host_name: item.name,
                        success: false,
                        output: err.to_string(),
                    },
                };
                slots[slot] = Some(out);
            }
        }

        if !ssh_targets.is_empty() {
            let worker_count = ssh_targets.len().min(MAX_BATCH_CONCURRENCY);
            let next_idx = AtomicUsize::new(0);
            let targets_ref = &ssh_targets;
            let cursor_ref = &next_idx;
            let batch_outputs: Vec<(usize, BatchHostOutput)> = std::thread::scope(|scope| {
                let handles: Vec<_> = (0..worker_count)
                    .map(|_| {
                        scope.spawn(move || {
                            let mut local = Vec::new();
                            loop {
                                let idx = cursor_ref.fetch_add(1, Ordering::Relaxed);
                                let Some(target) = targets_ref.get(idx) else {
                                    break;
                                };
                                let out = run_ssh_batch_host(target, trimmed);
                                local.push((target.slot, out));
                            }
                            local
                        })
                    })
                    .collect();
                let mut merged = Vec::with_capacity(targets_ref.len());
                for handle in handles {
                    if let Ok(part) = handle.join() {
                        merged.extend(part);
                    }
                }
                merged
            });
            for (slot, out) in batch_outputs {
                slots[slot] = Some(out);
            }
        }

        let results: Vec<BatchHostOutput> = slots.into_iter().flatten().collect();
        let succeeded = results.iter().filter(|r| r.success).count();
        let total = results.len();
        let failed = total.saturating_sub(succeeded);
        self.last_batch_results = results;

        if succeeded == 0 {
            bail!("{failed}/{total} host(s) failed — inspect output cards for details");
        }
        Ok(format!(
            "{succeeded}/{total} host(s) succeeded{}",
            if failed > 0 {
                format!(" ({failed} failed)")
            } else {
                String::new()
            }
        ))
    }
}

fn run_ssh_batch_host(target: &OwnedSshBatchTarget, command: &str) -> BatchHostOutput {
    let host_name = target.host_name.clone();
    if target.dest.is_empty() || target.dest.starts_with('-') {
        return BatchHostOutput {
            host_name,
            success: false,
            output: "Invalid SSH destination".to_string(),
        };
    }

    let mut cmd = Command::new("ssh");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .args([
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=8",
            "-o",
            "ServerAliveInterval=5",
            "-o",
            "ServerAliveCountMax=2",
        ]);
    if let Some(p) = target.port {
        cmd.arg("-p").arg(p.to_string());
    }
    if let Some(jump) = target
        .bastion
        .as_deref()
        .map(str::trim)
        .filter(|j| !j.is_empty() && !j.starts_with('-'))
    {
        cmd.arg("-J").arg(jump);
    }
    if let Some(key) = target
        .key_path
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty() && !k.starts_with('-'))
    {
        cmd.arg("-i").arg(key);
    }
    if target.forward_agent {
        cmd.arg("-A");
    }
    cmd.arg(&target.dest).arg("--").arg(command);

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return BatchHostOutput {
                host_name,
                success: false,
                output: format!("Failed to launch ssh: {err}"),
            };
        }
    };

    let stdout_handle = child.stdout.take().map(|mut r| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = r.read_to_end(&mut buf);
            buf
        })
    });
    let stderr_handle = child.stderr.take().map(|mut r| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = r.read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + BATCH_SSH_TIMEOUT;
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if Instant::now() >= deadline => {
                timed_out = true;
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(_) => break None,
        }
    };

    let stdout = stdout_handle
        .and_then(|h| h.join().ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let stderr = stderr_handle
        .and_then(|h| h.join().ok())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();

    let combined = match (stdout.trim(), stderr.trim()) {
        ("", "") if timed_out => "Timed out waiting for remote command".to_string(),
        ("", "") => "(no output)".to_string(),
        (out, "") => out.to_string(),
        ("", err) => err.to_string(),
        (out, err) => format!("{out}\n{err}"),
    };
    let output = truncate_utf8(&combined, MAX_BATCH_OUTPUT_BYTES);
    BatchHostOutput {
        host_name,
        success: !timed_out && status.is_some_and(|s| s.success()),
        output,
    }
}

pub(super) fn scan_disk_recordings(
    config: &AppConfig,
    seen_paths: &HashSet<PathBuf>,
    max_preview_lines: usize,
) -> Vec<ReplayEntry> {
    let dir = recordings_dir(config);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut found: Vec<(i64, ReplayEntry)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("cast")
            || !path.is_file()
            || seen_paths.contains(&path)
        {
            continue;
        }
        let (host, ts, duration_secs, preview_lines) = read_cast_metadata(&path, max_preview_lines);
        let recorded_at = DateTime::from_timestamp(ts, 0)
            .map(|dt| dt.format("%Y-%m-%d %H:%M UTC").to_string())
            .unwrap_or_else(|| "recorded".to_string());
        let pqc_signed = Path::new(&format!("{}.sig", path.display())).exists();
        found.push((
            ts,
            ReplayEntry {
                id: Uuid::new_v4(),
                host,
                recorded_at,
                duration_secs,
                pqc_signed,
                preview_lines,
                cast_path: Some(path),
            },
        ));
    }
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    found.into_iter().map(|(_, entry)| entry).collect()
}

fn read_cast_metadata(path: &Path, max_preview_lines: usize) -> (String, i64, u64, Vec<String>) {
    let fallback_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_string();
    let Some(probe) = probe_cast_file(path) else {
        return (fallback_name, 0, 0, Vec::new());
    };
    let duration_secs = probe.duration_secs().round().max(0.0) as u64;
    let host = probe.title.unwrap_or(fallback_name);
    let preview_lines = probe
        .preview_lines
        .into_iter()
        .take(max_preview_lines)
        .collect();
    (host, probe.timestamp, duration_secs, preview_lines)
}

fn truncate_utf8(raw: &str, max_bytes: usize) -> String {
    if raw.len() <= max_bytes {
        return raw.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… (truncated)", &raw[..end])
}
