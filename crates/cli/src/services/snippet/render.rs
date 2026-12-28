//! Snippet validation, safe shell-quoted rendering, and filtering.

use super::RenderedSnippet;
use super::parse::{Token, extract_placeholders, is_valid_param_name, split_steps, tokenize};
use crate::models::{Snippet, SnippetParam};
use anyhow::{Result, anyhow, bail};
use std::collections::{HashMap, HashSet};

/// POSIX single-quote `value`. Always wraps in single quotes; any embedded `'`
/// becomes `'\''` so metacharacters (`$()`, `` ` ``, `;`, `|`, newlines, etc.)
/// cannot be interpreted by a remote POSIX shell.
pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// Validate snippet metadata, template syntax, parameter declarations, and
/// default values against `choices`.
pub fn validate_snippet(snippet: &Snippet) -> Result<()> {
    let name = snippet.name.trim();
    if name.is_empty() {
        bail!("snippet name cannot be empty");
    }
    if name.chars().any(|c| c.is_control()) {
        bail!("snippet name cannot contain control characters");
    }

    if snippet.body.trim().is_empty() {
        bail!("snippet body cannot be empty");
    }
    if split_steps(&snippet.body).is_empty() {
        bail!("snippet body must contain at least one executable command");
    }

    // Validate placeholder syntax and names across the entire body.
    let _ = extract_placeholders(&snippet.body)?;

    // Validate parameter declarations.
    let mut seen_params = HashSet::new();
    for param in &snippet.params {
        if !is_valid_param_name(&param.name) {
            bail!(
                "invalid parameter name '{}': expected [a-zA-Z_][a-zA-Z0-9_-]*",
                param.name
            );
        }
        if !seen_params.insert(param.name.as_str()) {
            bail!("duplicate parameter declaration '{}'", param.name);
        }
        if let Some(default) = &param.default {
            if default.contains('\0') {
                bail!(
                    "default value for parameter '{}' contains a NUL byte",
                    param.name
                );
            }
            if !param.choices.is_empty() && !param.choices.iter().any(|c| c == default) {
                bail!(
                    "default value '{}' for parameter '{}' is not in allowed choices [{}]",
                    default,
                    param.name,
                    param.choices.join(", ")
                );
            }
        }
    }

    Ok(())
}

/// Render `snippet` using `supplied` parameter values.
///
/// Resolution order per placeholder:
/// 1. `supplied` value
/// 2. Declared `param.default`
/// 3. Error when required (or undeclared), otherwise `""`
///
/// Security invariant: every substituted value is POSIX single-quoted with
/// [`shell_quote`] unless the declared parameter explicitly sets `raw: true`.
pub fn render_snippet(
    snippet: &Snippet,
    supplied: &HashMap<String, String>,
) -> Result<RenderedSnippet> {
    validate_snippet(snippet)?;

    let param_map: HashMap<&str, &SnippetParam> = snippet
        .params
        .iter()
        .map(|p| (p.name.as_str(), p))
        .collect();

    let placeholders = extract_placeholders(&snippet.body)?;
    let mut resolved: HashMap<String, String> = HashMap::with_capacity(placeholders.len());
    let mut raw_params_used = Vec::new();

    for name in &placeholders {
        let decl = param_map.get(name.as_str()).copied();
        let required = decl.is_none_or(|p| p.required);
        let raw_mode = decl.is_some_and(|p| p.raw);

        let value: &str = if let Some(v) = supplied.get(name) {
            v.as_str()
        } else if let Some(default) = decl.and_then(|p| p.default.as_deref()) {
            default
        } else if required {
            bail!("missing required parameter '{name}'");
        } else {
            ""
        };

        if value.contains('\0') {
            bail!("parameter '{name}' contains a NUL byte");
        }

        if let Some(param) = decl
            && !param.choices.is_empty()
            && !param.choices.iter().any(|c| c == value)
        {
            bail!(
                "invalid value '{}' for parameter '{}': expected one of [{}]",
                value,
                name,
                param.choices.join(", ")
            );
        }

        let substituted = if raw_mode {
            raw_params_used.push(name.clone());
            value.to_string()
        } else {
            shell_quote(value)
        };
        resolved.insert(name.clone(), substituted);
    }

    let command = substitute_template(&snippet.body, &resolved)?;
    let step_templates = split_steps(&snippet.body);
    let mut steps = Vec::with_capacity(step_templates.len());
    for step_tpl in &step_templates {
        steps.push(substitute_template(step_tpl, &resolved)?);
    }

    Ok(RenderedSnippet {
        command,
        steps,
        raw_params_used,
        risk: snippet.risk,
    })
}

fn substitute_template(template: &str, resolved: &HashMap<String, String>) -> Result<String> {
    let tokens = tokenize(template)?;
    let mut out = String::with_capacity(template.len());
    for token in tokens {
        match token {
            Token::Literal(text) => out.push_str(text),
            Token::Placeholder(name) => {
                let value = resolved
                    .get(name)
                    .ok_or_else(|| anyhow!("missing resolved value for parameter '{name}'"))?;
                out.push_str(value);
            }
        }
    }
    Ok(out)
}

/// Filter snippets by optional tag (case-insensitive) and optional substring
/// query matching name, description, body, or tags.
pub fn filter_snippets(
    snippets: Vec<Snippet>,
    tag: Option<&str>,
    query: Option<&str>,
) -> Vec<Snippet> {
    let tag_lc = tag.map(str::to_ascii_lowercase);
    let query_lc = query.map(str::to_ascii_lowercase);

    snippets
        .into_iter()
        .filter(|s| {
            if let Some(ref t) = tag_lc
                && !s.tags.iter().any(|st| st.to_ascii_lowercase() == *t)
            {
                return false;
            }
            if let Some(ref q) = query_lc {
                let in_name = s.name.to_ascii_lowercase().contains(q);
                let in_body = s.body.to_ascii_lowercase().contains(q);
                let in_desc = s
                    .description
                    .as_deref()
                    .is_some_and(|d| d.to_ascii_lowercase().contains(q));
                let in_tags = s.tags.iter().any(|st| st.to_ascii_lowercase().contains(q));
                if !(in_name || in_body || in_desc || in_tags) {
                    return false;
                }
            }
            true
        })
        .collect()
}
