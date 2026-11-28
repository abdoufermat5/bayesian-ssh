//! `list_snippets`: read-only discovery of operator-saved snippets with secret redaction.

use super::convert::{reds, to_value};
use super::inputs::ListSnippetsArgs;
use super::outputs::{SnippetEntryOut, SnippetListOut, SnippetParamOut};
use crate::database::Database;
use crate::services::ai::mcp::context::{RunContext, ToolError, ToolResult, merge_redactions};
use crate::services::ai::mcp::util::sha256_hex;
use crate::services::ai::types::{HostFacts, Redaction, ToolName};
use serde_json::json;
use std::sync::Arc;

pub(super) async fn list_snippets(ctx: &Arc<RunContext>, a: ListSnippetsArgs) -> ToolResult {
    let call = ctx.new_call(
        ToolName::ListSnippets,
        None,
        None,
        None,
        json!({ "tag": a.tag, "query": a.query }),
    );
    ctx.authorize(&call, None, &HostFacts::default()).await?;

    let db = Database::new(&ctx.config)
        .map_err(|e| ToolError::Failed(format!("open database: {e:#}")))?;
    let all = db
        .list_snippets()
        .map_err(|e| ToolError::Failed(format!("list snippets: {e:#}")))?;

    let tag_filter = a.tag.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let query_filter = a
        .query
        .as_deref()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty());

    let mut all_redactions: Vec<Vec<Redaction>> = Vec::new();
    let mut redact_str = |text: &str| -> String {
        let (clean, r) = ctx.deps.redactor.redact(text);
        if !r.is_empty() {
            all_redactions.push(r);
        }
        clean
    };

    let mut snippets = Vec::new();
    for s in all {
        if let Some(tag) = tag_filter
            && !s.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
        {
            continue;
        }
        if let Some(q) = query_filter.as_deref() {
            let matched = s.name.to_lowercase().contains(q)
                || s.description
                    .as_deref()
                    .is_some_and(|d| d.to_lowercase().contains(q))
                || s.body.to_lowercase().contains(q)
                || s.tags.iter().any(|t| t.to_lowercase().contains(q));
            if !matched {
                continue;
            }
        }
        let name = redact_str(&s.name);
        let description = s.description.as_deref().map(&mut redact_str);
        let body = redact_str(&s.body);
        let params = s
            .params
            .into_iter()
            .map(|p| SnippetParamOut {
                name: p.name,
                description: p.description.as_deref().map(&mut redact_str),
                default: p.default.as_deref().map(&mut redact_str),
                required: p.required,
                choices: p.choices.iter().map(|c| redact_str(c)).collect(),
                raw: p.raw,
            })
            .collect();
        snippets.push(SnippetEntryOut {
            id: s.id.to_string(),
            name,
            description,
            body,
            params,
            tags: s.tags,
            risk: s.risk.as_str().to_string(),
            usage_count: s.usage_count,
        });
    }

    let merged = merge_redactions(all_redactions);
    let count = snippets.len();
    let out = SnippetListOut {
        snippets,
        count,
        redactions: reds(&merged),
    };
    let digest = sha256_hex(serde_json::to_string(&out).unwrap_or_default().as_bytes());
    ctx.emit_result(&call, None, digest, merged, None);
    to_value(out)
}
