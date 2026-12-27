//! Pure helpers, default field builders, policy mappings, and clipboard utilities for `app`.

use bayesian_ssh::services::ai::synthesis::LlmBackend;
use bssh_gui_core::settings_store::PqcPolicySetting;
use gpui::{Context, Keystroke, Modifiers};

use super::BsshWorkspace;
use crate::components::text_input::TextFieldState;
use crate::theme_bridge::PqcPolicy;

pub(super) fn default_add_host_fields() -> [TextFieldState; 6] {
    [
        TextFieldState::new("prod-api-01"),
        TextFieldState::new("10.0.1.42 or host.example.com"),
        TextFieldState::new("ubuntu"),
        TextFieldState::with_value("22", "22"),
        TextFieldState::new("ops@bastion.example.com"),
        TextFieldState::new("prod, eu-west, postgres"),
    ]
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

pub(super) fn llm_form_from_backend(backend: Option<&LlmBackend>) -> (usize, [TextFieldState; 3]) {
    match backend {
        Some(LlmBackend::Ollama { endpoint, model }) => (
            1,
            [
                TextFieldState::with_value("http://127.0.0.1:11434", endpoint.clone()),
                TextFieldState::with_value("llama3.2", model.clone()),
                TextFieldState::new("Not used for local Ollama"),
            ],
        ),
        Some(LlmBackend::OpenAiCompatible {
            endpoint,
            model,
            api_key_env,
        }) => (
            2,
            [
                TextFieldState::with_value("https://api.openai.com", endpoint.clone()),
                TextFieldState::with_value("gpt-4o-mini", model.clone()),
                TextFieldState::with_value("OPENAI_API_KEY", api_key_env.clone()),
            ],
        ),
        Some(LlmBackend::Anthropic {
            endpoint,
            model,
            api_key_env,
        }) => (
            3,
            [
                TextFieldState::with_value("https://api.anthropic.com", endpoint.clone()),
                TextFieldState::with_value("claude-sonnet-4-20250514", model.clone()),
                TextFieldState::with_value("ANTHROPIC_API_KEY", api_key_env.clone()),
            ],
        ),
        _ => (
            0,
            [
                TextFieldState::with_value("http://127.0.0.1:11434", "http://127.0.0.1:11434"),
                TextFieldState::with_value("llama3.2", "llama3.2"),
                TextFieldState::with_value("OPENAI_API_KEY", "OPENAI_API_KEY"),
            ],
        ),
    }
}

/// Extracts the first backtick-quoted command from a prose suggestion if present,
/// otherwise returns the trimmed suggestion string directly.
pub(super) fn extract_inline_command(fix: &str) -> String {
    if let Some(start) = fix.find('`')
        && let Some(end_rel) = fix[start + 1..].find('`')
    {
        let inner = fix[start + 1..start + 1 + end_rel].trim();
        if !inner.is_empty() {
            return inner.to_string();
        }
    }
    fix.trim().to_string()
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
}
