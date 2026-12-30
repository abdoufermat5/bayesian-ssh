//! OpenSSH askpass bridge backed by the route-bound credential store.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use zeroize::Zeroizing;

use super::{
    ASKPASS_CONTEXT_ENV, ASKPASS_WRAPPER_NAME, AskpassContext, CREDENTIAL_PASSPHRASE_ENV,
    CredentialRecord, CredentialStore, MISSING_STORED_PASSWORD_ERROR, VAULT_LOCKED_ERROR,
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
///
/// # Errors
///
/// Returns [`VAULT_LOCKED_ERROR`] when a credential file exists for this
/// connection and the vault passphrase is not available.
pub fn askpass_env(
    config: &AppConfig,
    connection: &Connection,
    allow_prompt: bool,
) -> Result<Vec<(String, String)>> {
    let store = CredentialStore::new(config);
    askpass_env_for_store(&store, config, connection, allow_prompt)
}

fn askpass_env_for_store(
    store: &CredentialStore,
    config: &AppConfig,
    connection: &Connection,
    allow_prompt: bool,
) -> Result<Vec<(String, String)>> {
    let Some(context) = askpass_context_for(store, config, connection, allow_prompt)? else {
        return Ok(Vec::new());
    };
    let Some(passphrase) = store.known_passphrase()? else {
        bail!("{VAULT_LOCKED_ERROR}");
    };
    let wrapper = ensure_askpass_wrapper()?;
    askpass_env_from_context(&wrapper, &context, passphrase.as_str())
}

fn askpass_env_from_context(
    wrapper: &Path,
    context: &AskpassContext,
    passphrase: &str,
) -> Result<Vec<(String, String)>> {
    let context_json = serde_json::to_string(context).context("serialize askpass context")?;
    let mut env = vec![
        (
            "SSH_ASKPASS".to_string(),
            wrapper.to_string_lossy().into_owned(),
        ),
        ("SSH_ASKPASS_REQUIRE".to_string(), "force".to_string()),
        (ASKPASS_CONTEXT_ENV.to_string(), context_json),
        (CREDENTIAL_PASSPHRASE_ENV.to_string(), passphrase.to_owned()),
    ];
    if std::env::var_os("DISPLAY").is_none() {
        env.push(("DISPLAY".to_string(), "bssh:0".to_string()));
    }
    Ok(env)
}

fn askpass_context_for(
    store: &CredentialStore,
    config: &AppConfig,
    connection: &Connection,
    allow_prompt: bool,
) -> Result<Option<AskpassContext>> {
    if !store.has_credential(connection.id) {
        return Ok(None);
    }
    if store.known_passphrase()?.is_none() && !(allow_prompt && std::io::stdin().is_terminal()) {
        bail!("{VAULT_LOCKED_ERROR}");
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

/// Splice `-o NumberOfPasswordPrompts=1` into OpenSSH argv when `enabled`.
///
/// Inserts before `--` when that separator is present, and skips the option
/// when it is already in `argv`.
pub fn add_single_password_prompt(argv: &mut Vec<String>, enabled: bool) {
    if !enabled {
        return;
    }
    const OPT: &str = "NumberOfPasswordPrompts=1";
    if argv.iter().any(|a| a == OPT) {
        return;
    }
    let mut insert_at = argv.len();
    if let Some(pos) = argv.iter().position(|a| a == "--") {
        insert_at = pos;
    }
    argv.splice(insert_at..insert_at, ["-o".into(), OPT.into()]);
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
            .context(MISSING_STORED_PASSWORD_ERROR)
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

/// Generate (if needed) and return the executable wrapper that forwards
/// OpenSSH's askpass prompt to `bssh __askpass`.
pub fn ensure_askpass_wrapper() -> Result<PathBuf> {
    let exe = super::discovery::askpass_binary()?;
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
        if let Ok(meta) = std::fs::metadata(path)
            && (meta.permissions().mode() & 0o7777) == 0o700
        {
            return Ok(());
        }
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
    fn credentials_askpass_missing_password_uses_frozen_message() {
        let mut rec = record(None);
        rec.password = None;
        let err = password_for_prompt("alice@web.example's password:", &rec.route, &rec)
            .unwrap_err()
            .to_string();
        assert_eq!(err, MISSING_STORED_PASSWORD_ERROR);
    }

    #[test]
    fn credentials_add_single_password_prompt_splices_before_separator() {
        let mut argv = vec!["ssh".into(), "alice@web".into(), "--".into(), "true".into()];
        add_single_password_prompt(&mut argv, true);
        assert_eq!(
            argv,
            vec![
                "ssh",
                "alice@web",
                "-o",
                "NumberOfPasswordPrompts=1",
                "--",
                "true"
            ]
        );
        add_single_password_prompt(&mut argv, true);
        assert_eq!(
            argv.iter()
                .filter(|a| *a == "NumberOfPasswordPrompts=1")
                .count(),
            1
        );
        let mut unchanged = vec!["ssh".into(), "host".into()];
        add_single_password_prompt(&mut unchanged, false);
        assert_eq!(unchanged, vec!["ssh", "host"]);
    }

    #[test]
    fn credentials_askpass_env_distinguishes_locked_and_missing() {
        use crate::config::AppConfig;
        use crate::models::Connection;
        use crate::services::credentials::CredentialStore;
        use zeroize::Zeroizing;

        let temp = tempfile::tempdir().unwrap();
        let store = CredentialStore {
            dir: temp.path().join("credentials"),
        };
        let config = AppConfig::default();
        let conn = Connection::new("web".into(), "web.example".into(), "alice".into(), 22);

        let missing = askpass_context_for(&store, &config, &conn, false).unwrap();
        assert!(missing.is_none());

        super::super::vault::cache_passphrase(&store.dir, "vault-pass");
        store
            .set_password(&conn, Zeroizing::new("s3cret-target".into()))
            .unwrap();
        store.lock();

        if super::super::vault::env_passphrase().is_some() {
            return;
        }

        let err = askpass_context_for(&store, &config, &conn, false)
            .unwrap_err()
            .to_string();
        assert_eq!(err, VAULT_LOCKED_ERROR);

        store.unlock("vault-pass").unwrap();
        let context = askpass_context_for(&store, &config, &conn, false)
            .unwrap()
            .unwrap();
        assert_eq!(context.connection_id, conn.id);
        let env =
            askpass_env_from_context(Path::new("/tmp/askpass.sh"), &context, "vault-pass").unwrap();
        assert!(env.iter().any(|(k, _)| k == "SSH_ASKPASS"));
        assert!(
            env.iter()
                .all(|(k, v)| k != "SSH_PASSWORD" && v != "s3cret-target")
        );
        assert!(
            env.iter()
                .any(|(k, v)| k == CREDENTIAL_PASSPHRASE_ENV && v == "vault-pass")
        );
    }
}
