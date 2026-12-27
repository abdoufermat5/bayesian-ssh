//! Remote session multiplexer helpers (`bssh mux`).
//!
//! Self-contained POSIX shell probe snippet, slug sanitization, single-quote
//! escaping, and attach-or-create command generation matching `bssh-mux`
//! conventions without adding a crate dependency on `bssh-mux`.

use anyhow::{Result, bail};
use clap::Subcommand;

/// Prefix applied to managed remote multiplexer session names.
pub const SESSION_PREFIX: &str = "bssh-";

/// Maximum length of the sanitized slug portion of a session name.
const MAX_SLUG_LEN: usize = 48;

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum MuxCommands {
    /// Print the POSIX shell probe snippet checking bssh-mux, tmux, then screen
    #[command(name = "probe")]
    ProbeCmd,
    /// Print a shell-safe attach-or-create command for a managed `bssh-<slug>` session
    #[command(name = "attach")]
    AttachCmd {
        /// Raw session name or identifier (sanitized to `bssh-<slug>`)
        session: String,
        /// Multiplexer backend: bssh-mux, tmux, or screen
        #[arg(long, default_value = "tmux", value_name = "BACKEND")]
        backend: String,
    },
}

/// Sanitize arbitrary input into a shell-safe session slug containing only `[a-z0-9_-]`.
pub fn sanitize_session_slug(raw: &str) -> String {
    let trimmed_raw = raw.trim();
    let stripped = trimmed_raw
        .strip_prefix(SESSION_PREFIX)
        .unwrap_or(trimmed_raw);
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

/// Build a POSIX shell-quoted attach-or-create command for the given backend and session.
pub fn build_attach_command(backend: &str, session: &str) -> Result<String> {
    let quoted = shell_quote(&format_session_name(session));
    match backend.trim().to_ascii_lowercase().as_str() {
        "bssh-mux" | "bssh_mux" | "bssh" => Ok(format!("bssh-mux attach {quoted}")),
        "tmux" => Ok(format!("tmux new-session -A -s {quoted}")),
        "screen" => Ok(format!("screen -d -R {quoted}")),
        other => {
            bail!("unsupported multiplexer backend '{other}' (expected bssh-mux, tmux, or screen)")
        }
    }
}

pub async fn execute(command: MuxCommands) -> Result<()> {
    match command {
        MuxCommands::ProbeCmd => {
            println!("{}", detect_mux_probe_command());
            Ok(())
        }
        MuxCommands::AttachCmd { session, backend } => {
            println!("{}", build_attach_command(&backend, &session)?);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_shell_injection_attempts() {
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
    fn shell_quote_escapes_single_quotes() {
        assert_eq!(shell_quote("bssh-ops"), "'bssh-ops'");
        assert_eq!(shell_quote("it's $(id)"), "'it'\\''s $(id)'");
    }

    #[test]
    fn probe_command_checks_priority_order() {
        let cmd = detect_mux_probe_command();
        let bssh_idx = cmd.find("bssh-mux").unwrap();
        let tmux_idx = cmd.find("tmux").unwrap();
        let screen_idx = cmd.find("screen").unwrap();
        assert!(bssh_idx < tmux_idx);
        assert!(tmux_idx < screen_idx);
        assert!(cmd.contains("BSSH_MUX:"));
        assert!(cmd.contains("TMUX:"));
        assert!(cmd.contains("SCREEN"));
        assert!(cmd.contains("NONE"));
    }

    #[test]
    fn builds_attach_commands_and_rejects_unknown_backend() {
        assert_eq!(
            build_attach_command("tmux", "ops; evil").unwrap(),
            "tmux new-session -A -s 'bssh-ops-evil'"
        );
        assert_eq!(
            build_attach_command("screen", "db-01").unwrap(),
            "screen -d -R 'bssh-db-01'"
        );
        assert_eq!(
            build_attach_command("bssh-mux", "app").unwrap(),
            "bssh-mux attach 'bssh-app'"
        );
        assert!(build_attach_command("zellij", "app").is_err());
    }
}
