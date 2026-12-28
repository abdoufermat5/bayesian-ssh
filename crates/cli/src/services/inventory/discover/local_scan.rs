use super::local_scan_infra::{
    discover_digitalocean, discover_docker, discover_hetzner, discover_kubernetes,
    discover_proxmox_env, discover_vmware_env,
};
use super::local_scan_providers::{discover_aws, discover_azure, discover_gcp};
use super::types::DetectedSource;
use crate::models::{Source, SourceKind};
use crate::services::inventory::config_str;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Discover candidate inventory sources from the current user's local machine.
///
/// Performs zero network calls and spawns zero subprocesses.
pub fn discover_local_sources(existing: &[Source]) -> Vec<DetectedSource> {
    let home = dirs::home_dir();
    discover_local_sources_in(
        home.as_deref(),
        existing,
        |key| std::env::var(key).ok(),
        which_in_path,
    )
}

/// Pure, deterministic version of [`discover_local_sources`] for hermetic tests.
pub fn discover_local_sources_in(
    home: Option<&Path>,
    existing: &[Source],
    env_lookup: impl Fn(&str) -> Option<String>,
    path_bins: impl Fn(&str) -> bool,
) -> Vec<DetectedSource> {
    let mut detected = Vec::new();

    if let Some(home) = home
        && let Some(item) = discover_ssh_config(home, existing)
    {
        detected.push(item);
    }

    detected.extend(discover_aws(home, existing, &path_bins));

    if let Some(item) = discover_gcp(home, existing, &env_lookup, &path_bins) {
        detected.push(item);
    }

    if let Some(item) = discover_azure(home, existing, &path_bins) {
        detected.push(item);
    }

    if let Some(item) = discover_kubernetes(home, existing, &env_lookup, &path_bins) {
        detected.push(item);
    }

    if let Some(item) = discover_hetzner(home, existing, &path_bins) {
        detected.push(item);
    }

    if let Some(item) = discover_digitalocean(home, existing, &path_bins) {
        detected.push(item);
    }

    detected.extend(discover_docker(existing, &env_lookup));

    if let Some(item) = discover_proxmox_env(existing, &env_lookup) {
        detected.push(item);
    }

    if let Some(item) = discover_vmware_env(existing, &env_lookup) {
        detected.push(item);
    }

    if path_bins("tailscale") {
        detected.push(DetectedSource {
            kind: SourceKind::Tailscale,
            suggested_name: "tailscale".into(),
            summary: "Tailscale CLI available".into(),
            detail: "Found `tailscale` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Tailscale),
            cli_available: true,
        });
    }

    if path_bins("ansible-inventory") {
        detected.push(DetectedSource {
            kind: SourceKind::Ansible,
            suggested_name: "ansible".into(),
            summary: "Ansible CLI available".into(),
            detail: "Found `ansible-inventory` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Ansible),
            cli_available: true,
        });
    }

    if path_bins("terraform") {
        detected.push(DetectedSource {
            kind: SourceKind::Terraform,
            suggested_name: "terraform".into(),
            summary: "Terraform CLI available".into(),
            detail: "Found `terraform` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Terraform),
            cli_available: true,
        });
    }

    detected
}

/// Fast `$PATH` executable check that does not spawn any subprocess.
pub fn which_in_path(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };

    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if is_executable_file(&candidate) {
            return true;
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{bin}.exe"));
            if is_executable_file(&exe) {
                return true;
            }
        }
    }

    false
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_file())
        .unwrap_or(false)
}

fn discover_ssh_config(home: &Path, existing: &[Source]) -> Option<DetectedSource> {
    let config_path = home.join(".ssh").join("config");
    let content = fs::read_to_string(&config_path).ok()?;
    let host_count = count_ssh_config_hosts(&content);
    let label = if host_count == 1 { "host" } else { "hosts" };
    let default_target = normalize_path("~/.ssh/config", Some(home));
    let already_configured = existing.iter().any(|src| {
        if src.kind != SourceKind::SshConfig {
            return false;
        }
        let configured = config_str(&src.config, "path").unwrap_or_else(|| "~/.ssh/config".into());
        normalize_path(&configured, Some(home)) == default_target
    });

    let mut config = Map::new();
    config.insert("path".into(), Value::String("~/.ssh/config".into()));

    Some(DetectedSource {
        kind: SourceKind::SshConfig,
        suggested_name: "ssh-config".into(),
        summary: format!("~/.ssh/config ({host_count} {label})"),
        detail: config_path.display().to_string(),
        config: Value::Object(config),
        already_configured,
        cli_available: true,
    })
}

pub(super) fn count_ssh_config_hosts(content: &str) -> usize {
    let mut seen = HashSet::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((keyword, rest)) = split_ssh_directive(trimmed) else {
            continue;
        };
        if !keyword.eq_ignore_ascii_case("host") {
            continue;
        }
        for alias in rest.split_whitespace() {
            if alias.starts_with('!') || alias.contains('*') || alias.contains('?') {
                continue;
            }
            seen.insert(alias.to_string());
        }
    }
    seen.len()
}

pub(super) fn split_ssh_directive(line: &str) -> Option<(&str, &str)> {
    let idx = line.find(|ch: char| ch.is_whitespace() || ch == '=')?;
    let sep = line[idx..].chars().next()?;
    let keyword = &line[..idx];
    let rest =
        line[idx + sep.len_utf8()..].trim_start_matches(|ch: char| ch.is_whitespace() || ch == '=');
    if rest.is_empty() {
        None
    } else {
        Some((keyword, rest))
    }
}

pub(super) fn parse_toml_string_key(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == key
        {
            let value = v.trim().trim_matches(|c| c == '"' || c == '\'');
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

pub(super) fn non_empty_env(
    env_lookup: &impl Fn(&str) -> Option<String>,
    key: &str,
) -> Option<String> {
    env_lookup(key)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

pub(super) fn has_kind(existing: &[Source], kind: SourceKind) -> bool {
    existing.iter().any(|src| src.kind == kind)
}

pub(super) fn trim_slash(s: &str) -> &str {
    s.trim().trim_end_matches('/')
}

pub(super) fn normalize_path(raw: &str, home: Option<&Path>) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}
