//! Local-first, BYOK, and MCP AI synthesis & replay-to-runbook engine.
//!
//! Layers on top of [`SecretRedactor`](crate::services::ai::redact::SecretRedactor) with additional
//! hypervisor/infrastructure patterns so zero raw credentials ever leave the host in any LLM or
//! MCP prompt.

mod diagnosis;
mod llm;
mod redact;
mod runbook;
#[cfg(test)]
mod tests;

pub use diagnosis::{
    ErrorDiagnosisRequest, ErrorDiagnosisResult, build_diagnosis_prompt, diagnose_command_error,
    diagnose_offline_heuristics,
};
pub use llm::{
    CommandSynthRequest, CommandSynthResult, LlmBackend, complete_prompt,
    synthesize_command_offline, synthesize_shell_command, test_llm_backend,
};
pub use redact::{RedactedPayload, redact_for_llm};
pub use runbook::{
    AsciicastRecording, CastEvent, CastEventKind, CastMetadata, ExtractedSnippet,
    SynthesizedRunbook, parse_asciicast_v2, strip_ansi_escapes, synthesize_runbook_offline,
    synthesize_runbook_with_llm,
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

pub(super) fn strip_code_fences(raw: &str) -> &str {
    let trimmed = raw.trim();
    let Some(rest) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let after_lang = rest.find('\n').map(|i| &rest[i + 1..]).unwrap_or(rest);
    after_lang.strip_suffix("```").unwrap_or(after_lang).trim()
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
