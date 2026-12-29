//! Local-first, BYOK, and MCP AI synthesis & replay-to-runbook engine.
//!
//! Layers on top of [`SecretRedactor`](crate::services::ai::redact::SecretRedactor) with additional
//! hypervisor/infrastructure patterns so zero raw credentials ever leave the host in any LLM or
//! MCP prompt.

#[cfg(test)]
mod byok_tests;
mod diagnosis;
mod llm;
mod providers;
mod redact;
mod runbook;
mod secrets;
mod stream;
mod synth_cmd;
#[cfg(test)]
mod tests;

pub use diagnosis::{
    ErrorDiagnosisRequest, ErrorDiagnosisResult, build_diagnosis_prompt, diagnose_command_error,
    diagnose_offline_heuristics,
};
pub use llm::{
    LlmBackend, LlmProfile, backend_display_label, complete_prompt, complete_prompt_with_options,
    complete_prompt_with_store, list_llm_models, make_profile_id, test_llm_backend,
};
pub use providers::{
    CompletionOptions, LlmProviderPreset, extract_anthropic_text, extract_json_object,
    extract_ollama_text, extract_openai_text, format_http_error, genai_base_url,
    infer_openai_compatible_adapter, is_local_no_key_endpoint, is_reasoning_model,
    normalize_anthropic_messages_url, normalize_ollama_url, normalize_openai_chat_url,
    normalize_openai_models_url, validate_endpoint_url,
};
pub use redact::{RedactedPayload, redact_for_llm};
pub use runbook::{
    AsciicastRecording, CastEvent, CastEventKind, CastMetadata, ExtractedSnippet,
    SynthesizedRunbook, parse_asciicast_v2, strip_ansi_escapes, synthesize_runbook_offline,
    synthesize_runbook_with_llm,
};
pub use secrets::{
    ApiKeyStatus, LlmSecretStore, inspect_api_key_spec, is_valid_env_var_name,
    looks_like_raw_api_key, provider_secret_id, resolve_api_key_spec, strip_secret_ref,
    validate_api_key_spec,
};
pub use stream::{
    AgentMessage, AgentRole, AgentStreamEvent, AgentToolCall, AgentToolSpec,
    stream_chat_with_tools, stream_chat_with_tools_with_store,
};
pub use synth_cmd::{
    CommandSynthRequest, CommandSynthResult, synthesize_command_offline, synthesize_shell_command,
};

pub(super) const MAX_OUTPUT_CONTEXT_CHARS: usize = 8_000;

pub(super) fn classify_command_risk(cmd: &str) -> &'static str {
    let lower = cmd.to_ascii_lowercase();
    let high_markers = [
        "rm -rf",
        "mkfs",
        "dd ",
        "shutdown",
        "reboot",
        "drop table",
        "drop database",
        "iptables -f",
        "chmod 777",
    ];
    if high_markers.iter().any(|m| lower.contains(m)) {
        return "high";
    }
    let medium_markers = [
        "systemctl",
        "service ",
        "apt ",
        "apt-get ",
        "yum ",
        "dnf ",
        "docker ",
        "podman ",
        "kubectl ",
        "chmod ",
        "chown ",
        "mv ",
        "cp ",
        "tee ",
        "sed -i",
        "sudo ",
    ];
    if medium_markers.iter().any(|m| lower.contains(m)) {
        return "medium";
    }
    "low"
}

pub(super) fn truncate_tail_chars(text: &str, max_chars: usize) -> &str {
    let count = text.chars().count();
    if count <= max_chars {
        return text;
    }
    let skip = count - max_chars;
    let byte_idx = text
        .char_indices()
        .nth(skip)
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    &text[byte_idx..]
}
