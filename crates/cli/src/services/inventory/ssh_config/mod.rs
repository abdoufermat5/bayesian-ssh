mod parse;
mod resolve;

pub(crate) use self::parse::{ParsedHost, parse_ssh_config};
#[cfg(test)]
pub(super) use self::resolve::ResolvedBastion;
pub(crate) use self::resolve::{
    BastionRoute, index_hosts, resolve_bastion, resolve_bastion_with_index,
};

use super::{InventoryProvider, config_str, expand_tilde};
use crate::models::{DiscoveredHost, ProviderMeta, Source};
use anyhow::{Context, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use tracing::warn;

const MAX_INCLUDE_DEPTH: usize = 8;

pub struct SshConfigProvider;

impl InventoryProvider for SshConfigProvider {
    fn fetch(&self, source: &Source) -> Result<Vec<DiscoveredHost>> {
        let path = config_str(&source.config, "path")
            .map(|p| expand_tilde(&p))
            .or_else(|| dirs::home_dir().map(|h| h.join(".ssh/config")))
            .unwrap_or_else(|| PathBuf::from("~/.ssh/config"));

        let parsed = load_ssh_config_with_includes(&path)?;
        let index = index_hosts(&parsed);
        Ok(parsed
            .iter()
            .map(|host| {
                let jump = resolve_bastion_with_index(&index, host);
                for message in &jump.warnings {
                    warn!("ssh config host '{}': {}", host.alias, message);
                }
                let (bastion, bastion_user) = match jump.route {
                    BastionRoute::Hop { bastion, user } => (Some(bastion), user),
                    _ => (None, None),
                };
                DiscoveredHost {
                    external_id: host.alias.clone(),
                    name: host.alias.clone(),
                    host: host.hostname.clone().unwrap_or_else(|| host.alias.clone()),
                    user: host.user.clone(),
                    port: host.port,
                    key_path: host.identity_file.clone(),
                    tags: vec!["ssh-config".to_string()],
                    bastion,
                    bastion_user,
                    provider_meta: Some(ProviderMeta {
                        provider: Some("ssh-config".to_string()),
                        resource_kind: Some("host".to_string()),
                        ..Default::default()
                    }),
                    ..Default::default()
                }
            })
            .collect())
    }
}

/// Read an OpenSSH config file and recursively follow `Include` directives
/// with cycle protection and a depth cap of [`MAX_INCLUDE_DEPTH`].
pub(crate) fn load_ssh_config_with_includes(path: &Path) -> Result<Vec<ParsedHost>> {
    let mut visited = HashSet::new();
    let mut out = Vec::new();
    load_ssh_config_recursive(path, 0, &mut visited, &mut out, true)?;
    Ok(out)
}

fn load_ssh_config_recursive(
    path: &Path,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<ParsedHost>,
    is_root: bool,
) -> Result<()> {
    if depth > MAX_INCLUDE_DEPTH {
        warn!(
            "ssh config Include depth limit ({MAX_INCLUDE_DEPTH}) reached at {}",
            path.display()
        );
        return Ok(());
    }

    let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(key) {
        return Ok(());
    }

    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(err) if is_root => {
            return Err(err)
                .with_context(|| format!("failed to read SSH config {}", path.display()));
        }
        Err(err) => {
            warn!(
                "failed to read included SSH config {}: {err}",
                path.display()
            );
            return Ok(());
        }
    };

    let base_dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .or_else(|| dirs::home_dir().map(|h| h.join(".ssh")));

    let mut chunk = String::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = strip_include_directive(trimmed) {
            if !chunk.is_empty() {
                out.extend(parse_ssh_config(&chunk));
                chunk.clear();
            }
            for pattern in split_include_patterns(rest) {
                for target in expand_include_pattern(&pattern, base_dir.as_deref()) {
                    load_ssh_config_recursive(&target, depth + 1, visited, out, false)?;
                }
            }
        } else {
            chunk.push_str(line);
            chunk.push('\n');
        }
    }
    if !chunk.is_empty() {
        out.extend(parse_ssh_config(&chunk));
    }

    Ok(())
}

fn strip_include_directive(trimmed: &str) -> Option<&str> {
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let (keyword, value) = {
        let i = trimmed.find(|c: char| c.is_whitespace() || c == '=')?;
        let rest = trimmed[i..].trim_start();
        let rest = rest.strip_prefix('=').unwrap_or(rest).trim();
        (&trimmed[..i], rest)
    };
    keyword.eq_ignore_ascii_case("include").then_some(value)
}

fn split_include_patterns(value: &str) -> Vec<String> {
    let mut patterns = Vec::new();
    let mut chars = value.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        if ch == '"' {
            chars.next();
            let mut pat = String::new();
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                pat.push(c);
            }
            if !pat.is_empty() {
                patterns.push(pat);
            }
        } else {
            let mut pat = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                pat.push(c);
                chars.next();
            }
            if !pat.is_empty() {
                patterns.push(pat);
            }
        }
    }
    patterns
}

fn expand_include_pattern(pattern: &str, current_dir: Option<&Path>) -> Vec<PathBuf> {
    let expanded = expand_tilde(pattern);
    let candidate = if expanded.is_absolute() {
        expanded
    } else if let Some(base) = current_dir {
        let local = base.join(&expanded);
        if has_glob_meta(pattern) || local.exists() {
            local
        } else if let Some(home) = dirs::home_dir() {
            home.join(".ssh").join(&expanded)
        } else {
            local
        }
    } else if let Some(home) = dirs::home_dir() {
        home.join(".ssh").join(&expanded)
    } else {
        expanded
    };

    let candidate_str = candidate.to_string_lossy();
    if !has_glob_meta(&candidate_str) {
        return if candidate.is_file() {
            vec![candidate]
        } else {
            Vec::new()
        };
    }

    let Some(file_pat) = candidate.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let Some(parent) = candidate.parent() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };

    let mut matches: Vec<PathBuf> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| simple_glob_match(file_pat, name))
        })
        .collect();
    matches.sort();
    matches
}

fn has_glob_meta(s: &str) -> bool {
    s.contains('*') || s.contains('?')
}

fn simple_glob_match(pattern: &str, text: &str) -> bool {
    let p = pattern.as_bytes();
    let t = text.as_bytes();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(star) = star_idx {
            pi = star + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests;
