//! Template tokenization, placeholder extraction, step splitting, and parameter specs.

use crate::models::SnippetParam;
use anyhow::{Result, bail};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Token<'a> {
    Literal(&'a str),
    Placeholder(&'a str),
}

/// Returns `true` when `name` matches `[a-zA-Z_][a-zA-Z0-9_-]*`.
pub fn is_valid_param_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(super) fn tokenize(template: &str) -> Result<Vec<Token<'_>>> {
    let bytes = template.as_bytes();
    let len = bytes.len();
    let mut tokens = Vec::new();
    let mut i = 0;
    let mut lit_start = 0;

    while i < len {
        if i + 1 < len && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if i > lit_start {
                tokens.push(Token::Literal(&template[lit_start..i]));
            }
            let content_start = i + 2;
            let Some(close_rel) = template[content_start..].find("}}") else {
                bail!("unclosed '{{{{' placeholder in snippet template");
            };
            let raw_name = &template[content_start..content_start + close_rel];
            if raw_name.contains("{{") {
                bail!("unbalanced '{{{{' inside placeholder '{raw_name}'");
            }
            if !is_valid_param_name(raw_name) {
                bail!("invalid placeholder name '{raw_name}': expected [a-zA-Z_][a-zA-Z0-9_-]*");
            }
            tokens.push(Token::Placeholder(raw_name));
            i = content_start + close_rel + 2;
            lit_start = i;
        } else if i + 1 < len && bytes[i] == b'}' && bytes[i + 1] == b'}' {
            bail!("unmatched '}}}}' in snippet template");
        } else {
            i += 1;
        }
    }

    if lit_start < len {
        tokens.push(Token::Literal(&template[lit_start..]));
    }
    Ok(tokens)
}

/// Parse `body` and return deduplicated `{{param_name}}` placeholder names in
/// order of first appearance. Rejects unbalanced `{{` / `}}` and invalid names.
pub fn extract_placeholders(body: &str) -> Result<Vec<String>> {
    let tokens = tokenize(body)?;
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for token in tokens {
        if let Token::Placeholder(name) = token
            && seen.insert(name)
        {
            names.push(name.to_string());
        }
    }
    Ok(names)
}

/// Split a snippet template body into logical execution steps, merging
/// backslash line continuations and skipping blank lines and full-line `#`
/// comments.
pub fn split_steps(body: &str) -> Vec<String> {
    let normalized = body.replace("\r\n", "\n");
    let mut steps = Vec::new();
    let mut current = String::new();

    for raw_line in normalized.split('\n') {
        let trimmed = raw_line.trim();
        if current.is_empty() && (trimmed.is_empty() || trimmed.starts_with('#')) {
            continue;
        }

        let trimmed_end = raw_line.trim_end();
        let trailing_backslashes = trimmed_end
            .bytes()
            .rev()
            .take_while(|&b| b == b'\\')
            .count();
        let continues = trailing_backslashes % 2 == 1;

        if continues {
            let without_bs = &trimmed_end[..trimmed_end.len() - 1];
            if current.is_empty() {
                current.push_str(without_bs.trim_start());
            } else {
                current.push('\n');
                current.push_str(without_bs);
            }
        } else {
            if current.is_empty() {
                current.push_str(trimmed);
            } else {
                current.push('\n');
                current.push_str(trimmed_end);
            }
            if !current.trim().is_empty() {
                steps.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
        }
    }

    if !current.trim().is_empty() {
        steps.push(current.trim().to_string());
    }

    steps
}

/// Parse a CLI `--param name[:default][:raw]` specification into a [`SnippetParam`].
///
/// Examples:
/// - `service` -> required, quoted
/// - `lines:100` -> default `"100"`, optional, quoted
/// - `url:http://localhost:8080` -> default `"http://localhost:8080"`, optional, quoted
/// - `flags:raw` or `flags::raw` -> required, raw
/// - `flags:-la:raw` -> default `"-la"`, optional, raw
pub fn parse_param_spec(spec: &str) -> Result<SnippetParam> {
    let (name, rest) = match spec.split_once(':') {
        Some((n, r)) => (n, Some(r)),
        None => (spec, None),
    };

    if !is_valid_param_name(name) {
        bail!("invalid parameter name '{name}': expected [a-zA-Z_][a-zA-Z0-9_-]*");
    }

    let (default, raw) = match rest {
        None | Some("") => (None, false),
        Some("raw") => (None, true),
        Some(r) => {
            if let Some(before_raw) = r.strip_suffix(":raw") {
                if before_raw.is_empty() {
                    (None, true)
                } else {
                    (Some(before_raw.to_string()), true)
                }
            } else {
                (Some(r.to_string()), false)
            }
        }
    };

    Ok(SnippetParam {
        name: name.to_string(),
        description: None,
        required: default.is_none(),
        default,
        choices: Vec::new(),
        raw,
    })
}

/// Synchronize parameter declarations with placeholders present in `body`.
///
/// Existing metadata is preserved for placeholders still in `body`, `overrides`
/// replace matching entries, and any newly discovered placeholders are added as
/// required, quoted parameters.
pub fn sync_params_with_body(
    body: &str,
    existing: &[SnippetParam],
    overrides: &[SnippetParam],
) -> Result<Vec<SnippetParam>> {
    let placeholders = extract_placeholders(body)?;
    let mut by_name: HashMap<String, SnippetParam> = existing
        .iter()
        .cloned()
        .map(|p| (p.name.clone(), p))
        .collect();

    let mut override_seen = HashSet::new();
    for ov in overrides {
        if !override_seen.insert(ov.name.as_str()) {
            bail!("duplicate --param '{}'", ov.name);
        }
        by_name.insert(ov.name.clone(), ov.clone());
    }

    let mut out = Vec::new();
    let mut added = HashSet::new();
    for name in placeholders {
        added.insert(name.clone());
        if let Some(param) = by_name.remove(&name) {
            out.push(param);
        } else {
            out.push(SnippetParam {
                name,
                description: None,
                default: None,
                required: true,
                choices: Vec::new(),
                raw: false,
            });
        }
    }

    // Reject explicit overrides that do not correspond to any placeholder in body.
    for ov in overrides {
        if !added.contains(&ov.name) {
            bail!(
                "parameter '{}' is declared via --param but not referenced as '{{{{{}}}}}' in snippet body",
                ov.name,
                ov.name
            );
        }
    }

    Ok(out)
}
