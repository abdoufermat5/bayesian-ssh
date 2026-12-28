//! Reusable snippet and runbook template engine, validation, rendering, and JSON portability.

use crate::models::{Snippet, SnippetRisk};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Schema version for portable snippet JSON bundles.
pub const SNIPPET_EXPORT_VERSION: u32 = 1;

/// Fully rendered snippet ready for preview, terminal paste, or remote execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenderedSnippet {
    /// Complete rendered shell command text.
    pub command: String,
    /// Non-empty, non-comment logical execution steps extracted from the template.
    pub steps: Vec<String>,
    /// Parameter names that bypassed POSIX quoting via `raw: true`.
    pub raw_params_used: Vec<String>,
    /// Risk classification copied from the source snippet.
    pub risk: SnippetRisk,
}

/// Portable JSON export/import envelope for dotfile sharing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetBundle {
    pub version: u32,
    pub exported_at: DateTime<Utc>,
    pub snippets: Vec<Snippet>,
}

mod bundle;
mod parse;
mod render;

pub use bundle::{export_snippets_json, import_snippets_json};
pub use parse::{
    extract_placeholders, is_valid_param_name, parse_param_spec, split_steps, sync_params_with_body,
};
pub use render::{filter_snippets, render_snippet, shell_quote, validate_snippet};

#[cfg(test)]
mod tests;
