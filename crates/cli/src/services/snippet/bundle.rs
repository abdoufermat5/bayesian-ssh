//! Portable JSON bundle export and import for snippets.

use super::render::validate_snippet;
use super::{SNIPPET_EXPORT_VERSION, SnippetBundle};
use crate::models::{Snippet, SnippetParam, SnippetRisk};
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::HashSet;
use uuid::Uuid;

/// Serialize `snippets` into a pretty-printed portable JSON bundle.
pub fn export_snippets_json(snippets: &[Snippet]) -> Result<String> {
    let bundle = SnippetBundle {
        version: SNIPPET_EXPORT_VERSION,
        exported_at: Utc::now(),
        snippets: snippets.to_vec(),
    };
    serde_json::to_string_pretty(&bundle).context("failed to serialize snippets to JSON")
}

#[derive(Debug, Deserialize)]
struct ImportBundle {
    version: u32,
    snippets: Vec<ImportSnippet>,
}

#[derive(Debug, Deserialize)]
struct ImportSnippet {
    #[serde(default)]
    id: Option<Uuid>,
    name: String,
    #[serde(default)]
    description: Option<String>,
    body: String,
    #[serde(default)]
    params: Vec<SnippetParam>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    risk: SnippetRisk,
    #[serde(default)]
    usage_count: u64,
    #[serde(default)]
    last_used: Option<DateTime<Utc>>,
    #[serde(default)]
    created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    updated_at: Option<DateTime<Utc>>,
}

impl ImportSnippet {
    fn into_snippet(self) -> Snippet {
        let now = Utc::now();
        Snippet {
            id: self.id.unwrap_or_else(Uuid::new_v4),
            name: self.name,
            description: self.description,
            body: self.body,
            params: self.params,
            tags: self.tags,
            risk: self.risk,
            usage_count: self.usage_count,
            last_used: self.last_used,
            created_at: self.created_at.unwrap_or(now),
            updated_at: self.updated_at.unwrap_or(now),
        }
    }
}

/// Deserialize and validate snippets from either a [`SnippetBundle`] JSON object
/// or a plain JSON array of snippet objects.
pub fn import_snippets_json(raw: &str) -> Result<Vec<Snippet>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        bail!("snippet import input is empty");
    }

    let raw_items: Vec<ImportSnippet> = if trimmed.starts_with('[') {
        serde_json::from_str(trimmed).context("failed to parse snippet JSON array")?
    } else {
        let bundle: ImportBundle =
            serde_json::from_str(trimmed).context("failed to parse snippet JSON bundle")?;
        if bundle.version == 0 || bundle.version > SNIPPET_EXPORT_VERSION {
            bail!(
                "unsupported snippet bundle version {} (supported: 1..={})",
                bundle.version,
                SNIPPET_EXPORT_VERSION
            );
        }
        bundle.snippets
    };

    let mut seen_names = HashSet::new();
    let mut snippets = Vec::with_capacity(raw_items.len());
    for item in raw_items {
        let snippet = item.into_snippet();
        validate_snippet(&snippet)
            .with_context(|| format!("invalid imported snippet '{}'", snippet.name))?;
        if !seen_names.insert(snippet.name.clone()) {
            bail!("duplicate snippet name '{}' in import file", snippet.name);
        }
        snippets.push(snippet);
    }

    Ok(snippets)
}
