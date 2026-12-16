//! OpenSSH askpass bridge backed by the route-bound credential store.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use zeroize::Zeroizing;

use super::{
    ASKPASS_CONTEXT_ENV, ASKPASS_WRAPPER_NAME, AskpassContext, CREDENTIAL_PASSPHRASE_ENV,
    CredentialRecord, CredentialStore,
};
use crate::config::{AppConfig, atomic_write, enforce_secure_file, ensure_secure_dir};
use crate::models::{Connection, RouteValues, split_bastion};

/// Return the environment variables needed to make a spawned OpenSSH process
/// answer password prompts from the stored credential vault.
///
/// Returns an empty vector when the connection has no usably stored
/// credential (so normal key/agent auth and normal TTY prompting keep
/// working unchanged). The password itself is never placed in the
/// environment; only the wrapper path and non-secret routing context are.
pub fn askpass_env(
    config: &AppConfig,
    connection: &Connection,
    allow_prompt: bool,
) -> Result<Vec<(String, String)>> {
    let Some(context) = askpass_context_for(config, connection, allow_prompt)? else {
        return Ok(Vec::new());
    };
    let store = CredentialStore::new(config);
    let Some(passphrase) = store.known_passphrase()? else {
        return Ok(Vec::new());
    };
    let wrapper = ensure_askpass_wrapper()?;
    let context_json = serde_json::to_string(&context).context("serialize askpass context")?;
    let mut env = vec![
        (
            "SSH_ASKPASS".to_string(),
            wrapper.to_string_lossy().into_owned(),
        ),
        ("SSH_ASKPASS_REQUIRE".to_string(), "force".to_string()),
        (ASKPASS_CONTEXT_ENV.to_string(), context_json),
        (
            CREDENTIAL_PASSPHRASE_ENV.to_string(),
            passphrase.as_str().to_owned(),
        ),
    ];
    if std::env::var_os("DISPLAY").is_none() {
        env.push(("DISPLAY".to_string(), "bssh:0".to_string()));
    }
    Ok(env)
}

fn askpass_context_for(
    config: &AppConfig,
    connection: &Connection,
    allow_prompt: bool,
) -> Result<Option<AskpassContext>> {
    let store = CredentialStore::new(config);
    if !store.has_credential(connection.id) {
        return Ok(None);
    }
    let route = RouteValues::of(connection);
    let Some(record) = store.load_for_route(connection.id, &route, allow_prompt)? else {
        return Ok(None);
    };
    if !record.has_any() {
        return Ok(None);
    }
    Ok(Some(AskpassContext {
        environment: config.environment.clone(),
        connection_id: connection.id,
        route,
    }))
}

/// Resolve a prompt from OpenSSH's askpass helper using the stored credential.
///
/// This is called by the hidden `bssh __askpass` subcommand. It writes only
/// the password line to stdout; diagnostics go to stderr.
pub fn askpass(config: AppConfig, prompt: &str) -> Result<()> {
    let raw_context = std::env::var(ASKPASS_CONTEXT_ENV)
        .with_context(|| format!("{ASKPASS_CONTEXT_ENV} is not set"))?;
    let context: AskpassContext =
        serde_json::from_str(&raw_context).context("parse askpass context")?;
    let config = if context.environment != config.environment {
        AppConfig::load(Some(context.environment.clone()))?
    } else {
        config
    };
    let store = CredentialStore::new(&config);
    let Some(record) = store.load_for_route(context.connection_id, &context.route, false)? else {
        bail!("no stored credential matches this connection route");
    };
    let password = password_for_prompt(prompt, &context.route, &record)?;
    let mut out = std::io::stdout().lock();
    writeln!(out, "{}", password.as_str()).context("write askpass response")?;
    out.flush().context("flush askpass response")?;
    Ok(())
}

fn password_for_prompt(
    prompt: &str,
    route: &RouteValues,
    record: &CredentialRecord,
) -> Result<Zeroizing<String>> {
    let lower = prompt.to_ascii_lowercase();
    // OpenSSH also invokes SSH_ASKPASS for key passphrases (and possibly
    // confirmation prompts). Never answer those with the login password.
    if lower.contains("passphrase")
        || lower.contains("verification code")
        || lower.contains("one-time")
        || lower.contains("passcode")
        || lower.contains("security code")
        || lower.contains("authentication code")
        || lower.contains("otp")
        || lower.contains("2fa")
        || lower.contains("mfa")
        || lower.contains("duo")
    {
        bail!("prompt requires interactive verification, not a stored password");
    }
    if !lower.contains("password") {
        bail!("unsupported askpass prompt");
    }

    let wants_bastion = prompt_is_for_bastion(&lower, route);
    if wants_bastion {
        record
            .bastion_password
            .as_ref()
            .map(|p| Zeroizing::new(p.as_str().to_owned()))
            .context("no stored bastion password for this connection; run `bssh credentials set --bastion`")
    } else {
        record
            .password
            .as_ref()
            .map(|p| Zeroizing::new(p.as_str().to_owned()))
            .context("no stored password for this connection; run `bssh credentials set`")
    }
}

fn prompt_is_for_bastion(prompt_lower: &str, route: &RouteValues) -> bool {
    let Some(bastion) = route.bastion.as_deref() else {
        return false;
    };
    let (bastion_host, _) = split_bastion(bastion);
    let bastion_user = route.bastion_user.as_deref().unwrap_or(&route.user);
    let host_variants = [
        bastion_host.to_ascii_lowercase(),
        bastion_host
            .trim_matches(|c| c == '[' || c == ']')
            .to_ascii_lowercase(),
    ];
    let user_lower = bastion_user.to_ascii_lowercase();
    if host_variants.iter().any(|h| {
        !h.is_empty()
            && (prompt_lower.contains(&format!("{user_lower}@{h}"))
                || prompt_lower.contains(&format!("@{h}")))
    }) {
        return true;
    }
    // "bastion.example's password:" style prompts without the username.
    host_variants
        .iter()
        .any(|h| !h.is_empty() && prompt_lower.contains(&format!("{h}'s password")))
}

/// Directory for bssh runtime helper scripts.
pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .map(|d| d.join("bayesian-ssh"))
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/share/bayesian-ssh")))
        .unwrap_or_else(|| PathBuf::from(".bayesian-ssh"))
}

/// Path to the generated shell wrapper used as OpenSSH's `SSH_ASKPASS`.
pub fn askpass_wrapper_path() -> PathBuf {
    data_dir().join(ASKPASS_WRAPPER_NAME)
}

fn shell_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// Environment variable overriding the CLI executable used by the askpass
/// wrapper (useful for development builds and unusual GUI installs).
pub const ASKPASS_BIN_ENV: &str = "BSSH_ASKPASS_BIN";

fn is_cli_executable_name(name: &str) -> bool {
    matches!(name, "bayesian-ssh" | "bssh")
}

/// Pick an executable that understands the hidden `__askpass` subcommand.
///
/// The desktop app has its own executable (`bayesian-ssh-gui`) that does not
/// implement `__askpass`, so it must point the wrapper at the CLI binary.
fn select_askpass_binary(
    current_exe: &Path,
    override_bin: Option<&Path>,
    path_env: Option<&std::ffi::OsStr>,
) -> Result<PathBuf> {
    if let Some(bin) = override_bin.filter(|p| !p.as_os_str().is_empty()) {
        if bin.is_file() {
            return Ok(bin.to_path_buf());
        }
        bail!(
            "{} points at '{}', which is not an executable file",
            ASKPASS_BIN_ENV,
            bin.display()
        );
    }

    let name = current_exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if is_cli_executable_name(name) {
        return Ok(current_exe.to_path_buf());
    }

    if let Some(parent) = current_exe.parent() {
        for candidate in ["bayesian-ssh", "bssh"] {
            let path = parent.join(candidate);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    if let Some(path_env) = path_env {
        for dir in std::env::split_paths(path_env) {
            for candidate in ["bayesian-ssh", "bssh"] {
                let path = dir.join(candidate);
                if path.is_file() {
                    return Ok(path);
                }
            }
        }
    }

    if name.contains("gui") {
        bail!(
            "could not find the bssh CLI executable for stored-password askpass; \
             install it on PATH or set {}",
            ASKPASS_BIN_ENV
        );
    }
    Ok(current_exe.to_path_buf())
}

fn askpass_binary() -> Result<PathBuf> {
    let current = std::env::current_exe().context("locate current bssh executable")?;
    let override_bin = std::env::var_os(ASKPASS_BIN_ENV).map(PathBuf::from);
    let path_env = std::env::var_os("PATH");
    select_askpass_binary(&current, override_bin.as_deref(), path_env.as_deref())
}

/// Generate (if needed) and return the executable wrapper that forwards
/// OpenSSH's askpass prompt to `bssh __askpass`.
pub fn ensure_askpass_wrapper() -> Result<PathBuf> {
    let exe = askpass_binary()?;
    let content = format!(
        "#!/bin/sh\nexec {} __askpass \"$@\"\n",
        shell_single_quote(&exe.to_string_lossy())
    );
    let path = askpass_wrapper_path();
    if let Ok(existing) = std::fs::read_to_string(&path)
        && existing == content
    {
        set_executable_script(&path)?;
        return Ok(path);
    }
    let parent = path
        .parent()
        .ok_or_else(|| anyhow::anyhow!("askpass wrapper has no parent directory"))?;
    ensure_secure_dir(parent)?;
    atomic_write(&path, &content)
        .with_context(|| format!("write askpass wrapper '{}'", path.display()))?;
    enforce_secure_file(&path);
    set_executable_script(&path)?;
    Ok(path)
}

fn set_executable_script(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("chmod 700 askpass wrapper '{}'", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn route(bastion: Option<&str>) -> RouteValues {
        RouteValues {
            host: "web.example".into(),
            port: 2222,
            user: "alice".into(),
            bastion: bastion.map(Into::into),
            bastion_user: Some("jump".into()),
            use_kerberos: false,
        }
    }

    fn record(bastion: Option<&str>) -> CredentialRecord {
        CredentialRecord {
            route: route(bastion),
            password: Some(Zeroizing::new("target-secret".into())),
            bastion_password: Some(Zeroizing::new("bastion-secret".into())),
        }
    }

    #[test]
    fn prompt_routes_target_and_bastion_passwords() {
        let rec = record(Some("bastion.example"));
        let target =
            password_for_prompt("alice@web.example's password:", &rec.route, &rec).unwrap();
        assert_eq!(target.as_str(), "target-secret");

        let bastion =
            password_for_prompt("jump@bastion.example's password:", &rec.route, &rec).unwrap();
        assert_eq!(bastion.as_str(), "bastion-secret");
    }

    #[test]
    fn askpass_refuses_unsupported_prompts() {
        let rec = record(None);
        for prompt in [
            "Enter passphrase for key '/home/a/.ssh/id_ed25519':",
            "Verification code:",
            "The authenticity of host 'web' can't be established.",
        ] {
            assert!(
                password_for_prompt(prompt, &rec.route, &rec).is_err(),
                "{prompt}"
            );
        }
    }

    #[test]
    fn prompt_for_missing_bastion_password_is_an_error() {
        let mut rec = record(Some("bastion.example"));
        rec.bastion_password = None;
        assert!(password_for_prompt("jump@bastion.example's password:", &rec.route, &rec).is_err());
        // Target password still works.
        assert!(password_for_prompt("alice@web.example's password:", &rec.route, &rec).is_ok());
    }

    #[test]
    fn wrapper_quotes_paths_with_spaces_and_quotes() {
        assert_eq!(shell_single_quote("/tmp/a b"), "'/tmp/a b'");
        assert_eq!(shell_single_quote("/tmp/a'b"), "'/tmp/a'\\''b'");
    }

    #[test]
    fn askpass_binary_prefers_sibling_cli_for_gui_executable() {
        let dir = tempfile::tempdir().unwrap();
        let gui = dir.path().join("bayesian-ssh-gui");
        let cli = dir.path().join("bayesian-ssh");
        std::fs::write(&gui, b"").unwrap();
        std::fs::write(&cli, b"").unwrap();
        assert_eq!(super::select_askpass_binary(&gui, None, None).unwrap(), cli);
        assert_eq!(super::select_askpass_binary(&cli, None, None).unwrap(), cli);
    }

    #[test]
    fn askpass_binary_honors_override_and_reports_missing_cli() {
        let dir = tempfile::tempdir().unwrap();
        let gui = dir.path().join("bayesian-ssh-gui");
        let custom = dir.path().join("custom-bssh");
        std::fs::write(&gui, b"").unwrap();
        std::fs::write(&custom, b"").unwrap();
        assert_eq!(
            super::select_askpass_binary(&gui, Some(&custom), None).unwrap(),
            custom
        );
        let missing = dir.path().join("missing");
        assert!(super::select_askpass_binary(&gui, Some(&missing), None).is_err());
        assert!(super::select_askpass_binary(&gui, None, None).is_err());
    }
}
