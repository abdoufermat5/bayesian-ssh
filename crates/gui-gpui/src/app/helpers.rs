//! Pure helpers, default field builders, policy mappings, and clipboard utilities for `app`.

use bayesian_ssh::services::ai::synthesis::LlmBackend;
use bssh_gui_core::settings_store::PqcPolicySetting;
use gpui::{Context, Keystroke, Modifiers};

use super::BsshWorkspace;
use crate::components::text_input::TextFieldState;
use crate::theme_bridge::PqcPolicy;

pub(super) fn default_add_host_fields() -> [TextFieldState; 8] {
    [
        TextFieldState::new("prod-api-01"),
        TextFieldState::new("10.0.1.42 or host.example.com"),
        TextFieldState::new("ubuntu"),
        TextFieldState::with_value("22", "22"),
        TextFieldState::new("~/.ssh/id_ed25519"),
        TextFieldState::new("ops@bastion.example.com"),
        TextFieldState::new("ops"),
        TextFieldState::new("prod, eu-west, postgres"),
    ]
}

/// Infers the Add/Edit Connection modal route mode index from a stored host and bastion.
pub(super) fn detect_route_mode(host: &str, bastion: Option<&str>) -> usize {
    let h = host.trim().to_ascii_lowercase();
    if h.starts_with("ssm://") {
        2
    } else if h.starts_with("gcp://") || h.starts_with("iap://") {
        3
    } else if h.starts_with("azure://") || h.starts_with("az://") {
        4
    } else if bastion.is_some_and(|b| !b.trim().is_empty()) {
        1
    } else {
        0
    }
}

/// Applies the selected cloud route prefix when the user enters a raw instance or VM name.
pub(super) fn format_host_for_route_mode(raw_host: &str, route_mode: usize) -> String {
    let trimmed = raw_host.trim();
    if trimmed.contains("://") {
        return trimmed.to_string();
    }
    match route_mode {
        2 => format!("ssm://{trimmed}"),
        3 => format!("gcp://{trimmed}"),
        4 => format!("azure://{trimmed}"),
        _ => trimmed.to_string(),
    }
}

pub(super) fn default_tunnel_fields() -> [TextFieldState; 4] {
    [
        TextFieldState::new("Tunnel name (e.g. pg-primary)"),
        TextFieldState::with_value("5432", "5432"),
        TextFieldState::with_value("127.0.0.1", "127.0.0.1"),
        TextFieldState::with_value("5432", "5432"),
    ]
}

pub(super) fn default_snippet_fields() -> [TextFieldState; 3] {
    [
        TextFieldState::new("Snippet name (e.g. Check Disk)"),
        TextFieldState::new("Command (e.g. df -hT)"),
        TextFieldState::new("Tags (comma-separated, optional)"),
    ]
}

pub(super) fn default_pair_fields() -> [TextFieldState; 4] {
    [
        TextFieldState::with_value("wss://relay.bssh.local/pair", "wss://relay.bssh.local/pair"),
        TextFieldState::new("Team UUID (optional for host)"),
        TextFieldState::new("Room UUID (required to join)"),
        TextFieldState::new("Bearer token"),
    ]
}

pub(super) fn pqc_policy_from_setting(setting: PqcPolicySetting) -> PqcPolicy {
    match setting {
        PqcPolicySetting::Prefer => PqcPolicy::Prefer,
        PqcPolicySetting::Require => PqcPolicy::Require,
        PqcPolicySetting::WarnClassical => PqcPolicy::WarnClassical,
    }
}

pub(super) fn pqc_setting_from_policy(policy: PqcPolicy) -> PqcPolicySetting {
    match policy {
        PqcPolicy::Prefer => PqcPolicySetting::Prefer,
        PqcPolicy::Require => PqcPolicySetting::Require,
        PqcPolicy::WarnClassical => PqcPolicySetting::WarnClassical,
    }
}

/// Parses an `ssh://user@host:port` (or raw URI) into `(host, user, port)` for editing.
pub(super) fn parse_ssh_uri_parts(uri: &str) -> (String, String, u16) {
    let trimmed = uri.trim();
    let Some(rest) = trimmed.strip_prefix("ssh://") else {
        return (trimmed.to_string(), String::new(), 22);
    };
    let (user, host_port) = match rest.rsplit_once('@') {
        Some((u, hp)) => (u.to_string(), hp),
        None => (String::new(), rest),
    };
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p_str)) if p_str.parse::<u16>().is_ok() => {
            (h.to_string(), p_str.parse::<u16>().unwrap_or(22))
        }
        _ => (host_port.to_string(), 22),
    };
    (host, user, port)
}

/// Returns `true` only for explicit Ctrl/Cmd+V paste chords.
#[inline]
pub(super) fn is_paste_keystroke(ks: &Keystroke) -> bool {
    (ks.modifiers.control || ks.modifiers.platform)
        && !ks.modifiers.alt
        && ks.key.eq_ignore_ascii_case("v")
}

/// Reads the system clipboard only on explicit Ctrl/Cmd+V paste chords, avoiding
/// a synchronous Wayland/X11 clipboard IPC round-trip on every normal keystroke.
#[inline]
pub(super) fn clipboard_for_paste(ks: &Keystroke, cx: &Context<BsshWorkspace>) -> Option<String> {
    is_paste_keystroke(ks)
        .then(|| cx.read_from_clipboard().and_then(|item| item.text()))
        .flatten()
}

pub(super) fn paste_into_field(field: &mut TextFieldState, text: String) {
    let ks = Keystroke {
        modifiers: Modifiers {
            control: true,
            ..Modifiers::default()
        },
        key: "v".to_string(),
        key_char: None,
    };
    let _ = field.handle_key(&ks, Some(text));
}

pub(super) fn llm_form_from_backend(backend: Option<&LlmBackend>) -> (usize, [TextFieldState; 4]) {
    use bayesian_ssh::services::ai::synthesis::{LlmProviderPreset, strip_secret_ref};

    let preset_idx = |p: LlmProviderPreset| {
        LlmProviderPreset::ALL
            .iter()
            .position(|&x| x == p)
            .unwrap_or(0)
    };

    match backend {
        Some(LlmBackend::Ollama { endpoint, model }) => (
            preset_idx(LlmProviderPreset::Ollama),
            [
                TextFieldState::with_value("http://127.0.0.1:11434", endpoint.clone()),
                TextFieldState::with_value("llama3.2", model.clone()),
                TextFieldState::new("Not used for local Ollama"),
                TextFieldState::new("Not used for local Ollama"),
            ],
        ),
        Some(LlmBackend::OpenAiCompatible {
            endpoint,
            model,
            api_key_env,
        }) => {
            let preset = LlmProviderPreset::infer_from_endpoint(endpoint, false);
            let env_val = if strip_secret_ref(api_key_env).is_some() {
                String::new()
            } else {
                api_key_env.clone()
            };
            let key_placeholder = if strip_secret_ref(api_key_env).is_some() {
                "Key stored securely (leave blank to keep, or paste to replace)"
            } else {
                "Paste API key (stored in OS keyring / vault)"
            };
            (
                preset_idx(preset),
                [
                    TextFieldState::with_value(preset.default_endpoint(), endpoint.clone()),
                    TextFieldState::with_value(preset.default_model(), model.clone()),
                    TextFieldState::new(key_placeholder),
                    TextFieldState::with_value("Optional env var (e.g. OPENAI_API_KEY)", env_val),
                ],
            )
        }
        Some(LlmBackend::Anthropic {
            endpoint,
            model,
            api_key_env,
        }) => {
            let env_val = if strip_secret_ref(api_key_env).is_some() {
                String::new()
            } else {
                api_key_env.clone()
            };
            let key_placeholder = if strip_secret_ref(api_key_env).is_some() {
                "Key stored securely (leave blank to keep, or paste to replace)"
            } else {
                "Paste Anthropic API key (stored in OS keyring / vault)"
            };
            (
                preset_idx(LlmProviderPreset::Anthropic),
                [
                    TextFieldState::with_value("https://api.anthropic.com/v1", endpoint.clone()),
                    TextFieldState::with_value("claude-sonnet-4-5", model.clone()),
                    TextFieldState::new(key_placeholder),
                    TextFieldState::with_value(
                        "Optional env var (e.g. ANTHROPIC_API_KEY)",
                        env_val,
                    ),
                ],
            )
        }
        Some(LlmBackend::LocalMcp { .. }) | None => (
            preset_idx(LlmProviderPreset::Offline),
            [
                TextFieldState::with_value("http://127.0.0.1:11434", "http://127.0.0.1:11434"),
                TextFieldState::with_value("llama3.2", "llama3.2"),
                TextFieldState::new("Paste API key (stored in OS keyring / vault)"),
                TextFieldState::new("Optional env var (e.g. OPENAI_API_KEY)"),
            ],
        ),
    }
}

/// Extracts the most command-like backtick-quoted span from a prose suggestion,
/// skipping bare config/log filenames such as `nginx.conf` or `error.log`.
/// Falls back to the trimmed suggestion string when no command-like span is found.
pub(super) fn extract_inline_command(fix: &str) -> String {
    const FILE_EXTS: &[&str] = &[
        ".conf", ".cfg", ".log", ".yml", ".yaml", ".json", ".toml", ".ini", ".txt", ".md",
        ".service", ".socket", ".env", ".key", ".pem", ".crt",
    ];
    const KNOWN_CMDS: &[&str] = &[
        "sudo",
        "systemctl",
        "journalctl",
        "service",
        "ls",
        "cat",
        "grep",
        "egrep",
        "fgrep",
        "find",
        "ss",
        "netstat",
        "df",
        "du",
        "free",
        "ps",
        "top",
        "htop",
        "kill",
        "pkill",
        "docker",
        "podman",
        "kubectl",
        "helm",
        "git",
        "apt",
        "apt-get",
        "dnf",
        "yum",
        "pacman",
        "brew",
        "pip",
        "pip3",
        "cargo",
        "rustc",
        "npm",
        "npx",
        "pnpm",
        "yarn",
        "bun",
        "curl",
        "wget",
        "ssh",
        "scp",
        "rsync",
        "chmod",
        "chown",
        "mkdir",
        "rm",
        "cp",
        "mv",
        "ln",
        "tar",
        "gzip",
        "gunzip",
        "nginx",
        "caddy",
        "apachectl",
        "ufw",
        "iptables",
        "nft",
        "ip",
        "ping",
        "dig",
        "nslookup",
        "traceroute",
        "tail",
        "head",
        "less",
        "more",
        "awk",
        "sed",
        "cut",
        "sort",
        "uniq",
        "wc",
        "xargs",
        "echo",
        "export",
        "source",
        "which",
        "whereis",
        "uname",
        "uptime",
        "dmesg",
        "lsof",
        "crontab",
        "certbot",
        "openssl",
        "psql",
        "mysql",
        "redis-cli",
        "stat",
        "mount",
        "umount",
        "lsblk",
        "fdisk",
        "env",
        "id",
        "whoami",
        "hostname",
        "date",
    ];

    let mut best: Option<(i32, usize, String)> = None;
    let mut rest = fix;
    while let Some(open) = rest.find('`') {
        let after_open = &rest[open + 1..];
        let Some(close) = after_open.find('`') else {
            break;
        };
        let raw = after_open[..close].trim();
        rest = &after_open[close + 1..];
        if raw.is_empty() || raw.contains('\n') {
            continue;
        }
        let cleaned = raw
            .strip_prefix("$ ")
            .or_else(|| raw.strip_prefix("# "))
            .unwrap_or(raw)
            .trim();
        if cleaned.is_empty() {
            continue;
        }

        let has_ws = cleaned.contains(char::is_whitespace);
        let first_tok = cleaned
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let lower = cleaned.to_ascii_lowercase();
        let looks_like_file = !has_ws && FILE_EXTS.iter().any(|ext| lower.ends_with(ext));
        let starts_known = KNOWN_CMDS.contains(&first_tok.as_str());

        if looks_like_file {
            continue;
        }

        let mut score = 0i32;
        if has_ws {
            score += 50;
        }
        if starts_known {
            score += 40;
        }
        if cleaned.contains('|') || cleaned.contains("&&") || cleaned.contains("--") {
            score += 15;
        }
        // Only consider single-token spans if they are recognizable commands.
        if !has_ws && !starts_known {
            continue;
        }

        let len = cleaned.len();
        let better = match &best {
            None => true,
            Some((b_score, b_len, _)) => (score, len) > (*b_score, *b_len),
        };
        if better {
            best = Some((score, len, cleaned.to_string()));
        }
    }

    best.map(|(_, _, cmd)| cmd)
        .unwrap_or_else(|| fix.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_guard_skips_regular_typing_and_matches_ctrl_or_cmd_v() {
        let regular_a = Keystroke {
            modifiers: Modifiers::default(),
            key: "a".to_string(),
            key_char: Some("a".to_string()),
        };
        assert!(!is_paste_keystroke(&regular_a));

        let regular_v = Keystroke {
            modifiers: Modifiers::default(),
            key: "v".to_string(),
            key_char: Some("v".to_string()),
        };
        assert!(!is_paste_keystroke(&regular_v));

        let ctrl_v = Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
            key: "v".to_string(),
            key_char: None,
        };
        assert!(is_paste_keystroke(&ctrl_v));

        let alt_ctrl_v = Keystroke {
            modifiers: Modifiers {
                control: true,
                alt: true,
                ..Modifiers::default()
            },
            key: "v".to_string(),
            key_char: None,
        };
        assert!(!is_paste_keystroke(&alt_ctrl_v));
    }

    #[test]
    fn extract_inline_command_skips_filenames_and_prefers_commands() {
        assert_eq!(
            extract_inline_command("Check `nginx.conf` then run `sudo systemctl reload nginx`."),
            "sudo systemctl reload nginx"
        );
        assert_eq!(
            extract_inline_command("Inspect `error.log` or run `journalctl -u nginx -n 50`"),
            "journalctl -u nginx -n 50"
        );
        assert_eq!(
            extract_inline_command("Run `uptime` to check system load"),
            "uptime"
        );
        assert_eq!(
            extract_inline_command("Run `$ docker ps -a` to inspect containers"),
            "docker ps -a"
        );
        assert_eq!(
            extract_inline_command("systemctl restart caddy"),
            "systemctl restart caddy"
        );
        assert_eq!(
            extract_inline_command("Edit `app.yaml` and check `config.json`"),
            "Edit `app.yaml` and check `config.json`"
        );
    }
}
