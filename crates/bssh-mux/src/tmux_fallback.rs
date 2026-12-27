//! Tier-1 zero-install remote session multiplexer adapter (`tmux` / `screen` fallback).
//!
//! Probes a remote host for `bssh-mux`, `tmux`, or `screen` in priority order
//! and builds safe, POSIX shell-quoted attach-or-create commands.

use serde::{Deserialize, Serialize};

/// Prefix applied to managed remote multiplexer session names.
pub const SESSION_PREFIX: &str = "bssh-";

/// Maximum length of the sanitized slug portion of a session name.
const MAX_SLUG_LEN: usize = 48;

/// Multiplexer capability detected on a remote host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RemoteMuxCapability {
    BsshMux { version: String },
    Tmux { version: String },
    Screen,
    None,
}

/// Sanitize arbitrary input into a shell-safe session slug containing only `[a-z0-9_-]`.
pub fn sanitize_session_slug(raw: &str) -> String {
    let stripped = raw
        .trim()
        .strip_prefix(SESSION_PREFIX)
        .unwrap_or(raw.trim());
    let mut slug = String::with_capacity(stripped.len().min(MAX_SLUG_LEN));
    let mut prev_dash = false;

    for ch in stripped.chars() {
        if slug.len() >= MAX_SLUG_LEN {
            break;
        }
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if ch == '_' {
            slug.push('_');
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }

    let trimmed = slug.trim_matches(|c| c == '-' || c == '_');
    if trimmed.is_empty() {
        "default".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Full managed session name (`bssh-<slug>`).
pub fn format_session_name(raw_slug: &str) -> String {
    format!("{SESSION_PREFIX}{}", sanitize_session_slug(raw_slug))
}

/// Strictly single-quote a string for safe POSIX shell interpolation.
pub fn shell_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('\'');
    for ch in value.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// POSIX shell snippet probing remote hosts for `bssh-mux`, `tmux`, then `screen`.
pub fn detect_mux_probe_command() -> &'static str {
    concat!(
        "if command -v bssh-mux >/dev/null 2>&1; then ",
        "printf 'BSSH_MUX:%s\\n' \"$(bssh-mux version 2>/dev/null | head -n 1)\"; ",
        "elif command -v tmux >/dev/null 2>&1; then ",
        "printf 'TMUX:%s\\n' \"$(tmux -V 2>/dev/null | head -n 1)\"; ",
        "elif command -v screen >/dev/null 2>&1; then ",
        "printf 'SCREEN\\n'; ",
        "else printf 'NONE\\n'; fi"
    )
}

/// Parse stdout returned by [`detect_mux_probe_command`] into a [`RemoteMuxCapability`].
pub fn parse_mux_probe_output(output: &str) -> RemoteMuxCapability {
    let mut found_tmux: Option<String> = None;
    let mut found_screen = false;

    for raw_line in output.lines() {
        let line = raw_line.trim();
        if let Some(version) = line.strip_prefix("BSSH_MUX:") {
            return RemoteMuxCapability::BsshMux {
                version: normalize_version(version, "bssh-mux"),
            };
        }
        if let Some(version) = line.strip_prefix("TMUX:") {
            if found_tmux.is_none() {
                found_tmux = Some(normalize_version(version, "tmux"));
            }
        } else if line == "SCREEN" {
            found_screen = true;
        }
    }

    if let Some(version) = found_tmux {
        RemoteMuxCapability::Tmux { version }
    } else if found_screen {
        RemoteMuxCapability::Screen
    } else {
        RemoteMuxCapability::None
    }
}

fn normalize_version(raw: &str, prefix: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix(prefix)
        .map(str::trim)
        .unwrap_or(trimmed);
    if stripped.is_empty() {
        "unknown".to_string()
    } else {
        stripped.to_string()
    }
}

/// Generate a safe, shell-quoted remote command to attach or create `bssh-<session_slug>`.
///
/// Returns `None` when no multiplexer is available on the remote host.
pub fn build_attach_or_create_command(
    capability: &RemoteMuxCapability,
    session_slug: &str,
    shell: Option<&str>,
) -> Option<String> {
    let session_name = shell_quote(&format_session_name(session_slug));
    let shell_arg = shell
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(shell_quote);

    match capability {
        RemoteMuxCapability::BsshMux { .. } => Some(format!("bssh-mux attach {session_name}")),
        RemoteMuxCapability::Tmux { .. } => match shell_arg {
            Some(sh) => Some(format!("tmux new-session -A -s {session_name} {sh}")),
            None => Some(format!("tmux new-session -A -s {session_name}")),
        },
        RemoteMuxCapability::Screen => match shell_arg {
            Some(sh) => Some(format!("screen -d -R {session_name} {sh}")),
            None => Some(format!("screen -d -R {session_name}")),
        },
        RemoteMuxCapability::None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_shell_injection_attempts_in_session_slug() {
        assert_eq!(sanitize_session_slug("prod; rm -rf /"), "prod-rm-rf");
        assert_eq!(sanitize_session_slug("$(whoami)`id`"), "whoami-id");
        assert_eq!(sanitize_session_slug("web\n01'\"\\&|"), "web-01");
        assert_eq!(sanitize_session_slug("bssh-Staging_App"), "staging_app");
        assert_eq!(sanitize_session_slug("   !!!   "), "default");
        assert_eq!(sanitize_session_slug(""), "default");

        let long = "a".repeat(80);
        assert_eq!(sanitize_session_slug(&long).len(), MAX_SLUG_LEN);
        assert_eq!(format_session_name("bssh-Prod Web!"), "bssh-prod-web");
    }

    #[test]
    fn shell_quote_neutralizes_single_quotes_and_metachars() {
        assert_eq!(shell_quote("simple"), "'simple'");
        assert_eq!(shell_quote("it's $(id)"), "'it'\\''s $(id)'");
    }

    #[test]
    fn parses_probe_output_with_priority_and_banner_noise() {
        let noisy_bssh = "Welcome to Ubuntu\nBSSH_MUX:bssh-mux 0.1.0\n";
        assert_eq!(
            parse_mux_probe_output(noisy_bssh),
            RemoteMuxCapability::BsshMux {
                version: "0.1.0".into()
            }
        );

        assert_eq!(
            parse_mux_probe_output("TMUX:tmux 3.4\n"),
            RemoteMuxCapability::Tmux {
                version: "3.4".into()
            }
        );
        assert_eq!(
            parse_mux_probe_output("SCREEN\n"),
            RemoteMuxCapability::Screen
        );
        assert_eq!(parse_mux_probe_output("NONE\n"), RemoteMuxCapability::None);
        assert_eq!(parse_mux_probe_output(""), RemoteMuxCapability::None);
        assert_eq!(
            parse_mux_probe_output("SCREEN\nBSSH_MUX:0.2.0\n"),
            RemoteMuxCapability::BsshMux {
                version: "0.2.0".into()
            }
        );
    }

    #[test]
    fn builds_safe_attach_or_create_commands() {
        let tmux = RemoteMuxCapability::Tmux {
            version: "3.4".into(),
        };
        assert_eq!(
            build_attach_or_create_command(&tmux, "ops; evil", None),
            Some("tmux new-session -A -s 'bssh-ops-evil'".into())
        );
        assert_eq!(
            build_attach_or_create_command(&tmux, "ops", Some("/bin/zsh")),
            Some("tmux new-session -A -s 'bssh-ops' '/bin/zsh'".into())
        );
        assert_eq!(
            build_attach_or_create_command(&RemoteMuxCapability::Screen, "db", None),
            Some("screen -d -R 'bssh-db'".into())
        );
        assert_eq!(
            build_attach_or_create_command(
                &RemoteMuxCapability::BsshMux {
                    version: "0.1.0".into()
                },
                "app",
                None
            ),
            Some("bssh-mux attach 'bssh-app'".into())
        );
        assert_eq!(
            build_attach_or_create_command(&RemoteMuxCapability::None, "app", None),
            None
        );
    }
}
