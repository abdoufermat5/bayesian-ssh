//! Interactive PTY-backed `ls` execution for Kerberos+bastion sessions.

use super::OP_TIMEOUT;
use super::listing::build_ls_command;
use crate::services::auth::SSH_AUTH_SOCK;
use std::process::Output;

/// Remove ANSI escape sequences (CSI such as `\x1b[01;34m`, charset
/// designators such as `\x1b(B`, and other two-byte escapes) that a
/// colorizing remote `ls` may still emit.
pub(super) fn strip_ansi(line: &str) -> std::borrow::Cow<'_, str> {
    if !line.contains('\x1b') {
        return std::borrow::Cow::Borrowed(line);
    }
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // CSI: parameters/intermediates up to a final byte in '@'..='~'.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // Charset designator: ESC ( X / ESC ) X.
            Some('(' | ')') => {
                chars.next();
            }
            // Other two-byte escapes (ESC =, ESC >, ...).
            Some(_) | None => {}
        }
    }
    std::borrow::Cow::Owned(out)
}

/// Run ls on an interactive bastion (kerberos+bastion) using the marker technique.
///
/// Interactive bastions (Kerberos + bastion) only accept `target@host` as
/// an argument — they do NOT relay extra argv as a remote command.  We open
/// the SSH connection, wait for the initial banner/prompt to settle (drain
/// phase), then send our ls command wrapped between unique markers so we
/// can reliably extract the output.
pub(super) fn run_interactive_ls(
    argv: &[String],
    path: &str,
    agent: Option<&std::path::Path>,
    extra_env: &[(String, String)],
) -> Result<Output, String> {
    use std::io::{Read, Write};
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::Duration;

    let (cmd_name, args) = argv.split_first().ok_or("empty argv")?;

    let marker = format!("BSSH_SFTP_{:016x}", rand_marker());
    let marker_start = format!("{marker}_START");
    let marker_end = format!("{marker}_END");

    let ls_cmd = build_ls_command(path);

    let payload = format!(
        "stty cols 300 rows 50 2>/dev/null\necho '{marker_start}'\n{ls_cmd}\necho '{marker_end}'\nexit\n"
    );

    let mut command = std::process::Command::new(cmd_name);
    if let Some(sock) = agent {
        command.env(SSH_AUTH_SOCK, sock);
    }
    for (key, value) in extra_env {
        command.env(key, value);
    }
    let mut child = command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to spawn SSH: {e}"))?;

    let mut stdin = child.stdin.take().ok_or("no stdin pipe")?;
    let mut stdout_pipe = child.stdout.take().ok_or("no stdout pipe")?;
    let mut stderr_pipe = child.stderr.take().ok_or("no stderr pipe")?;
    let deadline = std::time::Instant::now() + OP_TIMEOUT;

    // Drain stderr concurrently so a full stderr pipe buffer can never deadlock the child.
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stderr_pipe.read_to_end(&mut buf);
        buf
    });

    // ── Phase 1: drain initial noise (banner, MOTD, prompt) ──────────────────
    // Read in a background thread and relay chunks over a channel.
    // We stop draining after 1.5 s of silence (connection is ready).
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    // The thread reads until EOF, so every byte (drain phase and command
    // output alike) arrives through the channel.
    let drain_handle = std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        loop {
            match stdout_pipe.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let _ = tx.send(buf[..n].to_vec());
                }
                Err(_) => break,
            }
        }
    });

    // Drain for up to 8 s total but stop after 1.5 s of silence.
    let drain_timeout = Duration::from_secs(8);
    let silence_timeout = Duration::from_millis(1500);
    let start = std::time::Instant::now();
    let mut drained: Vec<u8> = Vec::new();
    while let Ok(chunk) = rx.recv_timeout(silence_timeout) {
        drained.extend_from_slice(&chunk);
        if start.elapsed() > drain_timeout || std::time::Instant::now() >= deadline {
            break;
        }
    }

    // ── Phase 2: send markers + command ───────────────────────────────────────
    if let Err(e) = stdin.write_all(payload.as_bytes()) {
        let _ = child.kill();
        let _ = child.wait();
        let _ = drain_handle.join();
        let _ = stderr_handle.join();
        return Err(format!("Failed to write to SSH stdin: {e}"));
    }
    drop(stdin);

    // ── Phase 3: collect remaining output and extract between markers ─────────
    let mut raw_stdout = drained;
    loop {
        let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) else {
            let _ = child.kill();
            let _ = child.wait();
            let _ = drain_handle.join();
            let _ = stderr_handle.join();
            return Err("Remote directory listing timed out.".to_string());
        };
        match rx.recv_timeout(remaining) {
            Ok(chunk) => raw_stdout.extend_from_slice(&chunk),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = drain_handle.join();
                let _ = stderr_handle.join();
                return Err("Remote directory listing timed out.".to_string());
            }
        }
    }

    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = drain_handle.join();
                    let _ = stderr_handle.join();
                    return Err("Remote directory listing timed out.".to_string());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = drain_handle.join();
                let _ = stderr_handle.join();
                return Err(format!("Wait failed: {e}"));
            }
        }
    };

    drain_handle.join().map_err(|_| "drain thread panicked")?;
    let raw_stderr = stderr_handle.join().map_err(|_| "stderr thread panicked")?;

    // Extract lines between markers
    let raw = String::from_utf8_lossy(&raw_stdout);
    let mut capture = false;
    let mut clean_lines: Vec<&str> = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == marker_start || trimmed.ends_with(&marker_start) {
            capture = true;
            continue;
        }
        if trimmed == marker_end || trimmed.ends_with(&marker_end) {
            capture = false;
            continue;
        }
        if capture {
            // Skip PTY-echoed control commands (they have a shell prompt prefix)
            let has_prompt =
                trimmed.contains("% ") || trimmed.contains("$ ") || trimmed.contains("# ");
            let is_echo = has_prompt
                && (trimmed.contains("stty cols")
                    || trimmed.contains(&marker_start)
                    || trimmed.contains(&marker_end)
                    || trimmed.contains(&ls_cmd));
            if !is_echo {
                clean_lines.push(line.trim_end_matches('\r'));
            }
        }
    }

    let stdout_bytes = if clean_lines.is_empty() {
        // If no markers found, fall back to raw output (useful for debugging)
        raw_stdout
    } else {
        let mut joined = clean_lines.join("\n");
        joined.push('\n');
        joined.into_bytes()
    };

    Ok(Output {
        status,
        stdout: stdout_bytes,
        stderr: raw_stderr,
    })
}

/// Simple non-cryptographic random u64 from /dev/urandom for marker generation.
fn rand_marker() -> u64 {
    use std::io::Read;
    let mut buf = [0u8; 8];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut buf);
    } else {
        // fallback: use time + pid
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .subsec_nanos() as u64;
        let p = std::process::id() as u64;
        return t ^ (p << 32);
    }
    u64::from_ne_bytes(buf)
}
