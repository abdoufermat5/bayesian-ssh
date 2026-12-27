//! Asciicast v2 parsing, ANSI stripping, and Markdown runbook synthesis.

use super::llm::{LlmBackend, complete_prompt};
use super::redact::redact_for_llm;
use super::{MAX_OUTPUT_CONTEXT_CHARS, classify_command_risk, truncate_tail_chars};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Metadata header line from an asciicast v2 `.cast` recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CastMetadata {
    pub version: u8,
    pub width: u16,
    pub height: u16,
    pub timestamp: Option<i64>,
    pub title: Option<String>,
}

/// Event stream type in an asciicast v2 recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CastEventKind {
    Output,
    Input,
    Other(String),
}

/// A single timestamped event line from an asciicast v2 recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CastEvent {
    pub timestamp: f64,
    pub kind: CastEventKind,
    pub data: String,
}

/// Parsed asciicast v2 recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsciicastRecording {
    pub header: CastMetadata,
    pub events: Vec<CastEvent>,
}

/// Reusable command snippet extracted from a session recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractedSnippet {
    pub name: String,
    pub command: String,
    pub description: String,
    pub risk: String,
}

/// Generated Markdown runbook plus extracted snippets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SynthesizedRunbook {
    pub title: String,
    pub markdown: String,
    pub snippets: Vec<ExtractedSnippet>,
    pub redactions_applied: usize,
}

/// Parse an asciicast v2 document (JSON header line + `[time, kind, data]` lines).
pub fn parse_asciicast_v2(input: &str) -> Result<AsciicastRecording> {
    let mut lines = input
        .lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty());

    let Some((header_idx, header_line)) = lines.next() else {
        bail!("asciicast input is empty");
    };
    let header_val: serde_json::Value = serde_json::from_str(header_line)
        .with_context(|| format!("invalid asciicast header JSON on line {}", header_idx + 1))?;

    let version = header_val
        .get("version")
        .and_then(|v| v.as_u64())
        .context("asciicast header missing integer `version`")?;
    if version != 2 {
        bail!("unsupported asciicast version {version}; expected 2");
    }

    let width = header_val
        .get("width")
        .and_then(|v| v.as_u64())
        .unwrap_or(80)
        .min(u16::MAX as u64) as u16;
    let height = header_val
        .get("height")
        .and_then(|v| v.as_u64())
        .unwrap_or(24)
        .min(u16::MAX as u64) as u16;
    let timestamp = header_val.get("timestamp").and_then(|v| v.as_i64());
    let title = header_val
        .get("title")
        .and_then(|v| v.as_str())
        .map(str::to_string);

    let mut events = Vec::new();
    for (idx, line) in lines {
        let arr: serde_json::Value = serde_json::from_str(line)
            .with_context(|| format!("invalid asciicast event JSON on line {}", idx + 1))?;
        let Some(items) = arr.as_array() else {
            bail!("asciicast event on line {} is not a JSON array", idx + 1);
        };
        if items.len() != 3 {
            bail!(
                "asciicast event on line {} must have 3 elements, found {}",
                idx + 1,
                items.len()
            );
        }
        let ts = items[0]
            .as_f64()
            .with_context(|| format!("invalid timestamp on line {}", idx + 1))?;
        let kind = match items[1].as_str() {
            Some("o") => CastEventKind::Output,
            Some("i") => CastEventKind::Input,
            Some(other) => CastEventKind::Other(other.to_string()),
            None => bail!("invalid event kind on line {}", idx + 1),
        };
        let data = items[2]
            .as_str()
            .with_context(|| format!("invalid event payload string on line {}", idx + 1))?
            .to_string();
        events.push(CastEvent {
            timestamp: ts,
            kind,
            data,
        });
    }

    Ok(AsciicastRecording {
        header: CastMetadata {
            version: 2,
            width,
            height,
            timestamp,
            title,
        },
        events,
    })
}

/// Strip ANSI CSI, OSC, DCS/APC/PM/SOS escape sequences and control characters.
pub fn strip_ansi_escapes(input: &str) -> String {
    #[derive(Clone, Copy)]
    enum State {
        Normal,
        Esc,
        Csi,
        Osc,
        OscEsc,
        StrSeq,
        StrSeqEsc,
    }

    let mut state = State::Normal;
    let mut out = String::with_capacity(input.len());
    let mut last_was_cr = false;

    for ch in input.chars() {
        match state {
            State::Normal => match ch {
                '\x1b' => {
                    last_was_cr = false;
                    state = State::Esc;
                }
                '\r' => {
                    last_was_cr = true;
                    out.push('\n');
                }
                '\n' => {
                    if !last_was_cr {
                        out.push('\n');
                    }
                    last_was_cr = false;
                }
                '\t' => {
                    last_was_cr = false;
                    out.push('\t');
                }
                c if c < '\x20' || c == '\x7f' => {
                    last_was_cr = false;
                }
                c => {
                    last_was_cr = false;
                    out.push(c);
                }
            },
            State::Esc => match ch {
                '[' => state = State::Csi,
                ']' => state = State::Osc,
                'P' | '_' | '^' | 'X' => state = State::StrSeq,
                _ => state = State::Normal,
            },
            State::Csi => match ch {
                '\x1b' => state = State::Esc,
                '\x40'..='\x7e' => state = State::Normal,
                _ => {}
            },
            State::Osc => match ch {
                '\x07' => state = State::Normal,
                '\x1b' => state = State::OscEsc,
                _ => {}
            },
            State::OscEsc => match ch {
                '\\' | '\x07' => state = State::Normal,
                '\x1b' => state = State::OscEsc,
                '[' => state = State::Csi,
                ']' => state = State::Osc,
                _ => state = State::Normal,
            },
            State::StrSeq => {
                if ch == '\x1b' {
                    state = State::StrSeqEsc;
                }
            }
            State::StrSeqEsc => match ch {
                '\\' => state = State::Normal,
                '\x1b' => state = State::StrSeqEsc,
                _ => state = State::StrSeq,
            },
        }
    }

    out
}

/// Generate a deterministic redacted Markdown runbook and snippets without an LLM.
pub fn synthesize_runbook_offline(
    recording: &AsciicastRecording,
    vault_secrets: &[String],
) -> SynthesizedRunbook {
    let raw_title = recording
        .header
        .title
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Recorded Session");
    let title_redacted = redact_for_llm(raw_title, vault_secrets);
    let mut redactions_applied = title_redacted.total_redactions();

    let (commands, cmd_redactions) = extract_command_steps(recording, vault_secrets);
    redactions_applied += cmd_redactions;

    let mut markdown = String::new();
    markdown.push_str(&format!("# Runbook: {}\n\n", title_redacted.text));
    markdown.push_str("## Prerequisites\n");
    markdown.push_str("- SSH access to the target host\n");
    markdown.push_str("- Confirm required permissions before running elevated commands\n");
    if redactions_applied > 0 {
        markdown.push_str(&format!(
            "- Provide required secrets externally ({redactions_applied} value(s) redacted during synthesis)\n"
        ));
    }
    markdown.push('\n');

    markdown.push_str("## Step-by-Step Commands\n");
    let mut snippets = Vec::with_capacity(commands.len());
    if commands.is_empty() {
        markdown.push_str("_No interactive commands were detected in this recording._\n\n");
    } else {
        for (i, cmd) in commands.iter().enumerate() {
            let risk = classify_command_risk(cmd).to_string();
            let description = format!("Step {} extracted from session replay", i + 1);
            let name = build_snippet_name(i + 1, cmd);

            markdown.push_str(&format!("{}. **{}** (risk: `{risk}`)\n", i + 1, name));
            markdown.push_str("```sh\n");
            markdown.push_str(cmd);
            markdown.push_str("\n```\n");

            snippets.push(ExtractedSnippet {
                name,
                command: cmd.clone(),
                description,
                risk,
            });
        }
        markdown.push('\n');
    }

    markdown.push_str("## Verification\n");
    markdown.push_str("- Verify each command exits with status `0`.\n");
    markdown.push_str("- Confirm target service health and logs after applying changes.\n");

    SynthesizedRunbook {
        title: title_redacted.text,
        markdown,
        snippets,
        redactions_applied,
    }
}

/// Synthesize a Markdown runbook using `backend` after full secret redaction.
pub async fn synthesize_runbook_with_llm(
    backend: &LlmBackend,
    recording: &AsciicastRecording,
    vault_secrets: &[String],
) -> Result<SynthesizedRunbook> {
    let baseline = synthesize_runbook_offline(recording, vault_secrets);

    let mut raw_output = String::new();
    for event in &recording.events {
        if event.kind == CastEventKind::Output {
            raw_output.push_str(&event.data);
        }
    }
    let stripped = strip_ansi_escapes(&raw_output);
    let redacted_output = redact_for_llm(&stripped, vault_secrets);
    let output_tail = truncate_tail_chars(&redacted_output.text, MAX_OUTPUT_CONTEXT_CHARS);

    let system = "You are a technical writer turning redacted terminal session replays into \
                  concise Markdown runbooks. Include `# Runbook: <title>`, `## Prerequisites`, \
                  `## Step-by-Step Commands`, and `## Verification`. Never expose secrets.";
    let prompt = format!(
        "Title: {}\n\nExtracted commands:\n{}\n\nRedacted terminal output:\n```\n{}\n```",
        baseline.title,
        if baseline.snippets.is_empty() {
            "(none)".to_string()
        } else {
            baseline
                .snippets
                .iter()
                .enumerate()
                .map(|(i, s)| format!("{}. {}", i + 1, s.command))
                .collect::<Vec<_>>()
                .join("\n")
        },
        output_tail,
    );

    let markdown = complete_prompt(backend, system, &prompt).await?;
    Ok(SynthesizedRunbook {
        title: baseline.title,
        markdown: markdown.trim().to_string(),
        snippets: baseline.snippets,
        redactions_applied: baseline.redactions_applied + redacted_output.total_redactions(),
    })
}

fn extract_command_steps(
    recording: &AsciicastRecording,
    vault_secrets: &[String],
) -> (Vec<String>, usize) {
    let mut commands = Vec::new();
    let mut redactions = 0usize;

    // 1. Prefer explicit input ("i") events when present.
    let mut current = String::new();
    for event in &recording.events {
        if event.kind != CastEventKind::Input {
            continue;
        }
        for ch in event.data.chars() {
            match ch {
                '\r' | '\n' => {
                    let trimmed = current.trim();
                    if !trimmed.is_empty() {
                        let r = redact_for_llm(trimmed, vault_secrets);
                        redactions += r.total_redactions();
                        push_dedup(&mut commands, r.text);
                    }
                    current.clear();
                }
                '\x7f' | '\x08' => {
                    current.pop();
                }
                c if c >= ' ' || c == '\t' => current.push(c),
                _ => {}
            }
        }
    }
    if !current.trim().is_empty() {
        let r = redact_for_llm(current.trim(), vault_secrets);
        redactions += r.total_redactions();
        push_dedup(&mut commands, r.text);
    }

    if !commands.is_empty() {
        return (commands, redactions);
    }

    // 2. Fallback: extract prompt-prefixed commands from ANSI-stripped output.
    let mut combined_output = String::new();
    for event in &recording.events {
        if event.kind == CastEventKind::Output {
            combined_output.push_str(&event.data);
        }
    }
    let clean = strip_ansi_escapes(&combined_output);
    for line in clean.lines() {
        if let Some(cmd) = extract_prompt_command(line) {
            let r = redact_for_llm(cmd, vault_secrets);
            redactions += r.total_redactions();
            push_dedup(&mut commands, r.text);
        }
    }

    (commands, redactions)
}

fn extract_prompt_command(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    for marker in ["$ ", "# "] {
        if let Some(pos) = trimmed.find(marker) {
            let candidate = trimmed[pos + marker.len()..].trim();
            if !candidate.is_empty() && !candidate.starts_with(marker.trim()) {
                return Some(candidate);
            }
        }
    }
    None
}

fn push_dedup(out: &mut Vec<String>, cmd: String) {
    if out.last().map(String::as_str) != Some(cmd.as_str()) {
        out.push(cmd);
    }
}

fn build_snippet_name(step: usize, command: &str) -> String {
    let prog = command
        .split_whitespace()
        .find(|tok| *tok != "sudo" && !tok.contains('='))
        .unwrap_or("command");
    let clean: String = prog
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let label = if clean.is_empty() { "command" } else { &clean };
    format!("step-{step}-{label}")
}
