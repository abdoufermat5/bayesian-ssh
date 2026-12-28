//! `krb5.conf` parsing, safe binary resolution, and cache path discovery.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[derive(Clone, Debug, Default)]
pub(super) struct Krb5Config {
    pub(super) config_path: Option<String>,
    pub(super) default_realm: Option<String>,
    default_principal: Option<String>,
    default_ccache_name: Option<String>,
}

impl Krb5Config {
    pub(super) fn is_configured(&self) -> bool {
        self.default_realm.as_ref().is_some_and(|r| !r.is_empty())
    }
}

/// System directories that must NOT contain user-writable `klist`/`kinit`
/// binaries. If a command resolves to anything under these roots, we refuse
/// to use it (an attacker who can write to `$PATH` could otherwise plant a
/// credential-harvesting binary that gets run before the real `/usr/bin`).
pub(super) fn resolve_command(name: &str) -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                // Keep only system-owned binaries found via PATH.
                let path_str = candidate.to_string_lossy();
                if !path_str.starts_with("/home/")
                    && !path_str.starts_with("/Users/")
                    && !path_str.starts_with("/tmp")
                    && !path_str.starts_with("/var/tmp")
                    && !path_str.starts_with("/run")
                    && !path_str.starts_with("/usr/local/bin")
                    && !path_str.starts_with("/opt/")
                {
                    return Some(candidate);
                }
            }
        }
    }

    for path in [
        "/usr/bin",
        "/usr/sbin",
        "/usr/local/sbin",
        "/usr/lib/mit/bin",
        "/usr/lib/mit/sbin",
        "/usr/libexec/krb5/bin",
        "/usr/heimdal/bin",
        "/usr/heimdal/sbin",
        "/opt/local/sbin",
    ] {
        let full_path = PathBuf::from(path).join(name);
        if full_path.is_file() {
            return Some(full_path);
        }
    }

    None
}

pub(super) fn command_exists(name: &str) -> bool {
    resolve_command(name).is_some()
}

fn resolve_krb5_config_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("KRB5_CONFIG") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    for candidate in ["/etc/krb5.conf", "/etc/krb5/krb5.conf"] {
        let path = PathBuf::from(candidate);
        if path.is_file() {
            return Some(path);
        }
    }

    None
}

pub(super) fn parse_krb5_libdefaults(
    content: &str,
) -> (Option<String>, Option<String>, Option<String>) {
    let mut in_libdefaults = false;
    let mut default_realm = None;
    let mut default_principal = None;
    let mut default_ccache = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_libdefaults = trimmed.eq_ignore_ascii_case("[libdefaults]");
            continue;
        }
        if !in_libdefaults
            || trimmed.is_empty()
            || trimmed.starts_with('#')
            || trimmed.starts_with(';')
        {
            continue;
        }

        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value
            .split('#')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"')
            .trim_matches('\'')
            .to_string();
        if value.is_empty() {
            continue;
        }

        match key.as_str() {
            "default_realm" => default_realm = Some(value),
            "default_principal" => default_principal = Some(value),
            "default_ccache_name" => default_ccache = Some(value),
            _ => {}
        }
    }

    (default_realm, default_principal, default_ccache)
}

pub(super) fn load_krb5_config() -> Krb5Config {
    let Some(path) = resolve_krb5_config_path() else {
        return Krb5Config::default();
    };

    let Ok(content) = fs::read_to_string(&path) else {
        return Krb5Config {
            config_path: Some(path.display().to_string()),
            ..Default::default()
        };
    };

    let (default_realm, default_principal, default_ccache_name) = parse_krb5_libdefaults(&content);
    Krb5Config {
        config_path: Some(path.display().to_string()),
        default_realm,
        default_principal,
        default_ccache_name,
    }
}

fn login_name() -> Option<String> {
    for key in ["USER", "LOGNAME", "USERNAME"] {
        if let Ok(value) = std::env::var(key) {
            let trimmed = value.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn current_uid_string() -> Option<String> {
    if let Ok(uid) = std::env::var("UID") {
        let trimmed = uid.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }

    #[cfg(unix)]
    {
        let status_output = Command::new("id").arg("-u").output().ok()?;
        if status_output.status.success() {
            let uid = String::from_utf8_lossy(&status_output.stdout)
                .trim()
                .to_string();
            if !uid.is_empty() {
                return Some(uid);
            }
        }
    }

    None
}

fn expand_ccache_template(template: &str) -> String {
    let uid = current_uid_string().unwrap_or_else(|| "0".to_string());
    template.replace("%{uid}", &uid).replace("%{euid}", &uid)
}

pub(super) fn resolve_cache_path(
    config: &Krb5Config,
    klist_output: Option<&str>,
) -> Option<String> {
    if let Ok(path) = std::env::var("KRB5CCNAME") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }

    if let Some(output) = klist_output
        && let Some(path) = parse_cache_path_from_klist(output)
    {
        return Some(path);
    }

    if let Some(template) = config.default_ccache_name.as_ref() {
        return Some(expand_ccache_template(template));
    }

    current_uid_string().map(|uid| format!("FILE:/tmp/krb5cc_{uid}"))
}

pub(super) fn parse_cache_path_from_klist(output: &str) -> Option<String> {
    for line in output.lines() {
        let trimmed = line.trim();
        for prefix in ["Ticket cache:", "Credentials cache:", "Using cache:"] {
            if let Some(rest) = trimmed.strip_prefix(prefix) {
                let path = rest.trim();
                if !path.is_empty() {
                    return Some(path.to_string());
                }
            }
        }
    }

    if let Some(start) = output.find("(filename:") {
        let rest = &output[start + "(filename:".len()..];
        let end = rest.find(')')?;
        let path = rest[..end].trim();
        if !path.is_empty() {
            return Some(path.to_string());
        }
    }

    if let Some(start) = output.find("(ticket cache ") {
        let rest = &output[start + "(ticket cache ".len()..];
        let end = rest.find(')')?;
        let path = rest[..end].trim();
        if !path.is_empty() {
            return Some(path.to_string());
        }
    }

    None
}

pub(super) fn infer_suggested_principal(config: &Krb5Config) -> Option<String> {
    if let Some(principal) = config.default_principal.as_ref() {
        let trimmed = principal.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }

    let realm = config.default_realm.as_ref()?.trim();
    if realm.is_empty() {
        return None;
    }

    let user = login_name()?;
    Some(format!("{user}@{realm}"))
}
