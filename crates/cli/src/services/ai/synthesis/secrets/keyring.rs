//! Platform OS keyring helpers for BYOK LLM API keys.

#[cfg(any(target_os = "linux", target_os = "macos"))]
use super::KEYRING_SERVICE;
use anyhow::Result;
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
use anyhow::bail;
use zeroize::Zeroizing;

#[cfg(target_os = "linux")]
pub(super) fn keyring_set_llm(profile_id: &str, value: &str) -> Result<()> {
    use crate::services::inventory::secrets::keyring::run_keyring_command;
    let out = run_keyring_command(
        "secret-tool",
        &[
            "store",
            "--label=bssh LLM API key",
            "service",
            KEYRING_SERVICE,
            "profile",
            profile_id,
        ],
        Some(value.as_bytes()),
    )?;
    if !out.status.success() {
        anyhow::bail!(
            "secret-tool store failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn keyring_get_llm(profile_id: &str) -> Result<Option<Zeroizing<String>>> {
    use crate::services::inventory::secrets::keyring::run_keyring_command;
    let out = run_keyring_command(
        "secret-tool",
        &["lookup", "service", KEYRING_SERVICE, "profile", profile_id],
        None,
    )?;
    if out.status.success() {
        let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
        while s.ends_with(['\n', '\r']) {
            s.pop();
        }
        return Ok((!s.is_empty()).then(|| Zeroizing::new(s)));
    }
    if out.status.code() == Some(1) && out.stderr.is_empty() {
        return Ok(None);
    }
    anyhow::bail!(
        "secret-tool lookup failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    )
}

#[cfg(target_os = "linux")]
pub(super) fn keyring_delete_llm(profile_id: &str) -> Result<()> {
    use crate::services::inventory::secrets::keyring::run_keyring_command;
    let _ = run_keyring_command(
        "secret-tool",
        &["clear", "service", KEYRING_SERVICE, "profile", profile_id],
        None,
    )?;
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn keyring_set_llm(profile_id: &str, value: &str) -> Result<()> {
    use crate::services::inventory::secrets::keyring::run_keyring_command;
    if value.contains(['\n', '\r', '\0']) {
        anyhow::bail!("API key contains control characters unsupported by security -i");
    }
    let escaped = value.replace('\\', "\\\\").replace('"', "\\\"");
    let script = Zeroizing::new(format!(
        "add-generic-password -U -s \"{KEYRING_SERVICE}\" -a \"{profile_id}\" -w \"{escaped}\"\n"
    ));
    let out = run_keyring_command("security", &["-i"], Some(script.as_bytes()))?;
    if !out.status.success() {
        anyhow::bail!(
            "security add-generic-password failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn keyring_get_llm(profile_id: &str) -> Result<Option<Zeroizing<String>>> {
    use crate::services::inventory::secrets::keyring::run_keyring_command;
    let out = run_keyring_command(
        "security",
        &[
            "find-generic-password",
            "-w",
            "-s",
            KEYRING_SERVICE,
            "-a",
            profile_id,
        ],
        None,
    )?;
    if out.status.success() {
        let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
        if s.ends_with('\n') {
            s.pop();
        }
        return Ok((!s.is_empty()).then(|| Zeroizing::new(s)));
    }
    if out.status.code() == Some(44) {
        return Ok(None);
    }
    anyhow::bail!(
        "security find-generic-password failed: {}",
        String::from_utf8_lossy(&out.stderr).trim()
    )
}

#[cfg(target_os = "macos")]
pub(super) fn keyring_delete_llm(profile_id: &str) -> Result<()> {
    use crate::services::inventory::secrets::keyring::run_keyring_command;
    let _ = run_keyring_command(
        "security",
        &[
            "delete-generic-password",
            "-s",
            KEYRING_SERVICE,
            "-a",
            profile_id,
        ],
        None,
    )?;
    Ok(())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn keyring_set_llm(_profile_id: &str, _value: &str) -> Result<()> {
    bail!("OS keyring backend is not supported on this platform")
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn keyring_get_llm(_profile_id: &str) -> Result<Option<Zeroizing<String>>> {
    bail!("OS keyring backend is not supported on this platform")
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(super) fn keyring_delete_llm(_profile_id: &str) -> Result<()> {
    Ok(())
}
