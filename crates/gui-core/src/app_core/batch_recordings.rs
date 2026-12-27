//! Batch SSH command execution with bounded-timeout stdout/stderr capture,
//! plus on-disk `.cast` recording discovery for the Replay workbench.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use bayesian_ssh::config::AppConfig;
use bayesian_ssh::services::recording::recordings_dir;
use chrono::DateTime;
use uuid::Uuid;

use super::connections::read_cast_preview_lines;
use super::{AppCore, BatchHostOutput, ReplayEntry};
use crate::transports_live::{TransportProtocol, detect_protocol};

const BATCH_SSH_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_BATCH_OUTPUT_BYTES: usize = 4096;

struct SshBatchTarget<'a> {
    host_name: String,
    dest: &'a str,
    port: Option<u16>,
    bastion: Option<&'a str>,
    key_path: Option<&'a str>,
    forward_agent: bool,
}

impl AppCore {
    /// Executes a command across multiple selected fleet hosts, capturing per-host
    /// stdout/stderr in `self.last_batch_results`.
    pub fn run_batch_command(&mut self, fleet_ids: &[Uuid], command: &str) -> Result<String> {
        let trimmed = command.trim();
        if fleet_ids.is_empty() {
            bail!("select at least one host for batch execution");
        }
        if trimmed.is_empty() {
            bail!("batch command cannot be empty");
        }

        let db = self.open_active_db().ok();
        let mut results = Vec::with_capacity(fleet_ids.len());
        let mut succeeded = 0usize;

        for &fleet_id in fleet_ids {
            let Some(item) = self.fleet.iter().find(|f| f.id == fleet_id).cloned() else {
                results.push(BatchHostOutput {
                    host_name: fleet_id.to_string(),
                    success: false,
                    output: "Host not found in active workspace".to_string(),
                });
                continue;
            };

            let protocol = detect_protocol(&item.host_uri);
            let out = if protocol == TransportProtocol::Ssh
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
                let target = SshBatchTarget {
                    host_name: item.name,
                    dest,
                    port,
                    bastion: item.bastion.as_deref(),
                    key_path: conn.as_ref().and_then(|c| c.key_path.as_deref()),
                    forward_agent: conn.as_ref().is_some_and(|c| c.forward_agent),
                };
                run_ssh_batch_host(target, trimmed)
            } else {
                let payload = format!("{trimmed}\r");
                match self.connect_fleet_item(fleet_id) {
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
                }
            };

            if out.success {
                succeeded += 1;
            }
            results.push(out);
        }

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

fn run_ssh_batch_host(target: SshBatchTarget<'_>, command: &str) -> BatchHostOutput {
    let host_name = target.host_name;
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
        .map(str::trim)
        .filter(|j| !j.is_empty() && !j.starts_with('-'))
    {
        cmd.arg("-J").arg(jump);
    }
    if let Some(key) = target
        .key_path
        .map(str::trim)
        .filter(|k| !k.is_empty() && !k.starts_with('-'))
    {
        cmd.arg("-i").arg(key);
    }
    if target.forward_agent {
        cmd.arg("-A");
    }
    cmd.arg(target.dest).arg("--").arg(command);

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
        let (host, ts, duration_secs) = read_cast_metadata(&path);
        let recorded_at = DateTime::from_timestamp(ts, 0)
            .map(|dt| dt.format("%Y-%m-%d %H:%M UTC").to_string())
            .unwrap_or_else(|| "recorded".to_string());
        let pqc_signed = Path::new(&format!("{}.sig", path.display())).exists();
        let preview_lines = read_cast_preview_lines(&path, max_preview_lines);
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

fn read_cast_metadata(path: &Path) -> (String, i64, u64) {
    let fallback_name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session")
        .to_string();
    let Ok(file) = File::open(path) else {
        return (fallback_name, 0, 0);
    };
    let mut lines = BufReader::new(file).lines();
    let mut host = fallback_name;
    let mut ts = 0i64;
    if let Some(Ok(header_line)) = lines.next()
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&header_line)
    {
        if let Some(title) = val.get("title").and_then(|v| v.as_str())
            && !title.trim().is_empty()
        {
            host = title.trim().to_string();
        }
        if let Some(t) = val.get("timestamp").and_then(|v| v.as_i64()) {
            ts = t;
        }
    }
    let mut max_elapsed = 0.0_f64;
    for line in lines.map_while(Result::ok) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line)
            && let Some(elapsed) = val
                .as_array()
                .and_then(|a| a.first())
                .and_then(|v| v.as_f64())
            && elapsed.is_finite()
        {
            max_elapsed = max_elapsed.max(elapsed);
        }
    }
    (host, ts, max_elapsed.round().max(0.0) as u64)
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
