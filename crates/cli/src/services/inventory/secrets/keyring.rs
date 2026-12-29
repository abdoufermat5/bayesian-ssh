use super::{KEYRING_SERVICE, KEYRING_TIMEOUT};
use anyhow::{Context, Result, bail};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use uuid::Uuid;
use zeroize::Zeroizing;

pub(crate) struct CmdOutput {
    pub(crate) status: std::process::ExitStatus,
    pub(crate) stdout: Zeroizing<Vec<u8>>,
    pub(crate) stderr: Vec<u8>,
}

/// Run an OS keyring helper with a strict timeout, optional stdin payload, and
/// threaded pipe draining so locked daemons or large output never hang.
pub(crate) fn run_keyring_command(
    bin: &str,
    args: &[&str],
    stdin_data: Option<&[u8]>,
) -> Result<CmdOutput> {
    let mut child = Command::new(bin)
        .args(args)
        .stdin(if stdin_data.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawn keyring helper `{bin}`"))?;

    if let (Some(data), Some(mut stdin)) = (stdin_data, child.stdin.take()) {
        // Write secret strictly via stdin (never argv) and close so tool sees EOF.
        let owned = Zeroizing::new(data.to_vec());
        std::thread::spawn(move || {
            let _ = stdin.write_all(&owned);
            let _ = stdin.flush();
        });
    }

    let mut stdout = child.stdout.take().expect("stdout is piped");
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let out_reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Zeroizing::new(Vec::new());
        let _ = stdout.read_to_end(&mut buf);
        buf
    });
    let err_reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = Vec::new();
        let _ = stderr.read_to_end(&mut buf);
        buf
    });

    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= KEYRING_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_reader.join();
            let _ = err_reader.join();
            bail!(
                "keyring helper `{bin}` timed out after {:?}",
                KEYRING_TIMEOUT
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    let stdout = out_reader
        .join()
        .unwrap_or_else(|_| Zeroizing::new(Vec::new()));
    let stderr = err_reader.join().unwrap_or_default();

    Ok(CmdOutput {
        status,
        stdout,
        stderr,
    })
}

#[cfg(target_os = "linux")]
pub(super) fn keyring_set(source_id: Uuid, field: &str, value: &str) -> Result<()> {
    let source_str = source_id.to_string();
    let out = run_keyring_command(
        "secret-tool",
        &[
            "store",
            "--label=bssh source secret",
            "service",
            KEYRING_SERVICE,
            "source",
            &source_str,
            "field",
            field,
        ],
        Some(value.as_bytes()),
    )?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("secret-tool store failed: {}", stderr.trim());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn keyring_get(source_id: Uuid, field: &str) -> Result<Option<Zeroizing<String>>> {
    let source_str = source_id.to_string();
    let out = run_keyring_command(
        "secret-tool",
        &[
            "lookup",
            "service",
            KEYRING_SERVICE,
            "source",
            &source_str,
            "field",
            field,
        ],
        None,
    )?;
    if out.status.success() {
        let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
        if s.ends_with('\n') {
            s.pop();
        }
        if s.ends_with('\r') {
            s.pop();
        }
        return Ok(if s.is_empty() {
            None
        } else {
            Some(Zeroizing::new(s))
        });
    }
    // secret-tool returns exit code 1 with empty stderr when the entry is absent.
    if out.status.code() == Some(1) && out.stderr.is_empty() {
        return Ok(None);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    bail!("secret-tool lookup failed: {}", stderr.trim())
}

#[cfg(target_os = "linux")]
pub(super) fn keyring_clear_source(source_id: Uuid) -> Result<()> {
    let source_str = source_id.to_string();
    let out = run_keyring_command(
        "secret-tool",
        &["clear", "service", KEYRING_SERVICE, "source", &source_str],
        None,
    )?;
    if !out.status.success() && out.status.code() != Some(1) {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("secret-tool clear failed: {}", stderr.trim());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_account(source_id: Uuid, field: &str) -> String {
    format!("source:{source_id}:{field}")
}

#[cfg(target_os = "macos")]
pub(super) fn keyring_set(source_id: Uuid, field: &str, value: &str) -> Result<()> {
    // Use `security -i` so the secret is fed over stdin and never exposed in argv.
    if value.contains(['\n', '\r', '\0']) {
        bail!("secret contains control characters unsupported by security -i");
    }
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    let account = macos_account(source_id, field);
    let script = Zeroizing::new(format!(
        "add-generic-password -U -s \"{KEYRING_SERVICE}\" -a \"{account}\" -w \"{escaped}\"\n"
    ));
    let out = run_keyring_command("security", &["-i"], Some(script.as_bytes()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        bail!("security add-generic-password failed: {}", stderr.trim());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn keyring_get(source_id: Uuid, field: &str) -> Result<Option<Zeroizing<String>>> {
    let account = macos_account(source_id, field);
    let out = run_keyring_command(
        "security",
        &[
            "find-generic-password",
            "-w",
            "-s",
            KEYRING_SERVICE,
            "-a",
            &account,
        ],
        None,
    )?;
    if out.status.success() {
        let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
        if s.ends_with('\n') {
            s.pop();
        }
        return Ok(if s.is_empty() {
            None
        } else {
            Some(Zeroizing::new(s))
        });
    }
    // Exit status 44 is errSecItemNotFound on macOS.
    if out.status.code() == Some(44) {
        return Ok(None);
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    bail!("security find-generic-password failed: {}", stderr.trim())
}

#[cfg(target_os = "macos")]
pub(super) fn keyring_clear_source(source_id: Uuid) -> Result<()> {
    for &field in KNOWN_SECRET_FIELDS {
        let account = macos_account(source_id, field);
        let _ = run_keyring_command(
            "security",
            &[
                "delete-generic-password",
                "-s",
                KEYRING_SERVICE,
                "-a",
                &account,
            ],
            None,
        );
    }
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn keyring_set(_source_id: Uuid, _field: &str, _value: &str) -> Result<()> {
    bail!("OS keyring backend is not supported on this platform")
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn keyring_get(_source_id: Uuid, _field: &str) -> Result<Option<Zeroizing<String>>> {
    bail!("OS keyring backend is not supported on this platform")
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn keyring_clear_source(_source_id: Uuid) -> Result<()> {
    Ok(())
}
