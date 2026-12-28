//! `klist` parsing and `kinit`-backed ticket inspection, renewal, and acquisition.

use super::KerberosStatus;
use super::config::{
    Krb5Config, command_exists, infer_suggested_principal, load_krb5_config, resolve_cache_path,
    resolve_command,
};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use std::io::Write;
use std::process::{Command, Stdio};

fn enrich_status(
    mut status: KerberosStatus,
    config: &Krb5Config,
    klist_output: Option<&str>,
) -> KerberosStatus {
    status.client_configured = config.is_configured();
    status.config_path = config.config_path.clone();
    status.default_realm = config.default_realm.clone();
    status.suggested_principal = infer_suggested_principal(config);
    if status.cache_path.is_none() {
        status.cache_path = resolve_cache_path(config, klist_output);
    }
    if !status.has_ticket && status.principal.is_none() {
        status.principal = status.suggested_principal.clone();
    }
    status
}

fn base_status(
    tools_available: bool,
    config: &Krb5Config,
    klist_output: Option<&str>,
) -> KerberosStatus {
    enrich_status(
        KerberosStatus {
            tools_available,
            has_ticket: false,
            valid: false,
            principal: None,
            expires_at: None,
            renew_until: None,
            renewable: false,
            seconds_remaining: None,
            ..Default::default()
        },
        config,
        klist_output,
    )
}

fn parse_klist_datetime(value: &str) -> Option<DateTime<Local>> {
    let trimmed = value.trim();
    // klist output varies with the client library AND locale. We try a
    // broad set of formats rather than assuming a single one:
    //  - MIT (C locale):      "01/02/2025 12:34:56"
    //  - MIT (year only 2):   "01/02/25  12:34:56"
    //  - ISO-8601 style:      "2025-01-02 12:34:56"
    //  - European order:      "02/01/2025 12:34:56"
    //  - RFC822-ish (kinit):  "2025-01-02T12:34:56"
    //  - Long month name:     "Jan 02 12:34:56 2025", "2 Jan 2025 12:34:56"
    for fmt in [
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%m/%d/%Y %H:%M:%S",
        "%m/%d/%y %H:%M:%S",
        "%d/%m/%Y %H:%M:%S",
        "%d/%m/%y %H:%M:%S",
        "%Y-%m-%d %H:%M:%S%.f",
        "%b %d %H:%M:%S %Y",
        "%d %b %Y %H:%M:%S",
        "%B %d %H:%M:%S %Y",
        "%d %B %Y %H:%M:%S",
        "%F %T",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt)
            && let Some(local) = Local.from_local_datetime(&naive).single()
        {
            return Some(local);
        }
    }
    None
}

pub(super) fn has_ticket_in_output(output: &str) -> bool {
    output.lines().any(|line| {
        let trimmed = line.trim();
        trimmed.starts_with("Default principal:")
            || trimmed.starts_with("Principal:")
            || (trimmed.starts_with("Ticket(s):") && !trimmed.ends_with("Not available"))
    })
}

pub(super) fn is_no_ticket_output(combined: &str, stdout: &str) -> bool {
    if has_ticket_in_output(stdout) {
        return false;
    }

    let lower = combined.to_ascii_lowercase();
    lower.contains("no credentials cache")
        || lower.contains("credentials cache file")
        || lower.contains("cannot find")
        || lower.contains("ticket cache file")
        || lower.contains("did not find")
}

fn parse_klist_output(output: &str, valid: bool, config: &Krb5Config) -> KerberosStatus {
    let mut principal = None;
    let mut cache_path = None;
    let mut expires_at = None;
    let mut renew_until = None;
    let mut renewable = false;
    let mut has_ticket = false;

    for line in output.lines() {
        let trimmed = line.trim();

        if let Some(rest) = trimmed
            .strip_prefix("Ticket cache:")
            .or_else(|| trimmed.strip_prefix("Credentials cache:"))
            .or_else(|| trimmed.strip_prefix("Using cache:"))
        {
            cache_path = Some(rest.trim().to_string());
            continue;
        }

        if let Some(rest) = trimmed
            .strip_prefix("Default principal:")
            .or_else(|| trimmed.strip_prefix("Principal:"))
        {
            principal = Some(rest.trim().to_string());
            has_ticket = true;
            continue;
        }

        if let Some(rest) = trimmed.strip_prefix("renew until") {
            if let Some(dt) = parse_klist_datetime(rest) {
                renew_until = Some(dt.timestamp());
                renewable = true;
            }
            continue;
        }

        if trimmed.starts_with("Valid starting") || trimmed.is_empty() {
            continue;
        }

        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() >= 5 {
            let valid_from = format!("{} {}", parts[0], parts[1]);
            let expires = format!("{} {}", parts[2], parts[3]);
            let service = parts[4..].join(" ");

            if let Some(expiry) = parse_klist_datetime(&expires) {
                has_ticket = true;
                if service.starts_with("krbtgt/") {
                    expires_at = Some(expiry.timestamp());
                }
            }

            let _ = parse_klist_datetime(&valid_from);
        }
    }

    let seconds_remaining = expires_at.map(|exp| exp - Local::now().timestamp());

    enrich_status(
        KerberosStatus {
            tools_available: true,
            has_ticket,
            valid,
            principal,
            cache_path,
            expires_at,
            renew_until,
            renewable,
            seconds_remaining,
            ..Default::default()
        },
        config,
        Some(output),
    )
}

fn run_kinit(args: &[&str], password: Option<&str>) -> Result<(), String> {
    let kinit_path =
        resolve_command("kinit").ok_or_else(|| "kinit command not found".to_string())?;
    let mut command = Command::new(kinit_path);
    command.args(args);
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());

    let mut child = command
        .spawn()
        .map_err(|e| format!("Failed to run kinit: {e}"))?;

    if let Some(password) = password
        && let Some(mut stdin) = child.stdin.take()
    {
        stdin
            .write_all(format!("{password}\n").as_bytes())
            .map_err(|e| format!("Failed to send password to kinit: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("Failed to wait for kinit: {e}"))?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if stderr.is_empty() { stdout } else { stderr })
    }
}

/// Probe the local Kerberos client and report ticket/tooling state.
pub fn status() -> Result<KerberosStatus, String> {
    let config = load_krb5_config();

    let klist_path = match resolve_command("klist") {
        Some(path) => path,
        None => return Ok(base_status(false, &config, None)),
    };

    if !command_exists("kinit") {
        return Ok(base_status(false, &config, None));
    }

    let valid = Command::new(&klist_path)
        .arg("-s")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);

    let list_output = Command::new(&klist_path)
        .output()
        .map_err(|e| format!("Failed to run klist: {e}"))?;

    let stdout = String::from_utf8_lossy(&list_output.stdout);
    let stderr = String::from_utf8_lossy(&list_output.stderr);
    let combined = format!("{stdout}{stderr}");

    if is_no_ticket_output(&combined, &stdout) {
        return Ok(base_status(true, &config, Some(&combined)));
    }

    Ok(parse_klist_output(&stdout, valid, &config))
}

/// Renew the current Kerberos ticket, falling back to a forwardable re-acquire
/// when `password` is provided and renewal fails.
pub fn renew_ticket(password: Option<String>) -> Result<KerberosStatus, String> {
    if !command_exists("kinit") {
        return Err("kinit is not installed".to_string());
    }

    let renew = run_kinit(&["-R"], None);
    if renew.is_ok() {
        return status();
    }

    if let Some(password) = password.filter(|value| !value.is_empty()) {
        run_kinit(&["-f"], Some(&password))?;
        return status();
    }

    Err(renew.unwrap_err())
}

/// Acquire a fresh Kerberos ticket with the given options.
pub fn acquire_ticket(
    principal: Option<String>,
    password: String,
    forwardable: Option<bool>,
    proxiable: Option<bool>,
    lifetime: Option<String>,
    renew_lifetime: Option<String>,
) -> Result<KerberosStatus, String> {
    if !command_exists("kinit") {
        return Err("kinit is not installed".to_string());
    }

    if password.trim().is_empty() {
        return Err("Password is required".to_string());
    }

    let forwardable = forwardable.unwrap_or(true);
    let proxiable = proxiable.unwrap_or(false);
    let principal_value = principal
        .filter(|value| !value.trim().is_empty())
        .or_else(|| infer_suggested_principal(&load_krb5_config()))
        .map(|value| value.trim().to_string());

    let mut args: Vec<String> = Vec::new();
    if forwardable {
        args.push("-f".to_string());
    } else {
        args.push("-F".to_string());
    }
    if proxiable {
        args.push("-p".to_string());
    }
    if let Some(lt) = lifetime.filter(|l| !l.trim().is_empty()) {
        args.push("-l".to_string());
        args.push(lt);
    }
    if let Some(rt) = renew_lifetime.filter(|r| !r.trim().is_empty()) {
        args.push("-r".to_string());
        args.push(rt);
    }
    if let Some(principal) = principal_value {
        // Positional argument: a leading `-` would be parsed by kinit as an
        // option (e.g. `-c <cache>` / `-t <keytab>`).
        if principal.starts_with('-') {
            return Err("Invalid principal: must not start with '-'".to_string());
        }
        args.push(principal);
    }

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_kinit(&arg_refs, Some(password.trim()))?;
    status()
}
