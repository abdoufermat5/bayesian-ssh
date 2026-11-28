use super::{CommandError, open_db_and_config};
use bayesian_ssh::database::Database;
use bayesian_ssh::models::{Snippet, SnippetParam, SnippetRisk};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// Payload accepted by [`save_snippet`] to create (`id: None`) or update (`id: Some(...)`) a snippet.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SaveSnippetInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub body: String,
    #[serde(default)]
    pub params: Vec<SnippetParam>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub risk: SnippetRisk,
}

/// Rendered preview returned by [`render_snippet_preview`] before terminal insertion or fleet execution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetPreview {
    pub snippet_id: String,
    pub snippet_name: String,
    pub rendered: String,
    pub risk: SnippetRisk,
    pub target_count: usize,
    pub requires_confirmation: bool,
    pub raw_params_used: Vec<String>,
}

// ── Standalone POSIX-quoting & template preview helper ──────────────────────
// Track 2A introduces `bayesian_ssh::services::snippet` in parallel. Once both
// tracks merge, the functions in this `preview_engine` module can delegate in
// one line to `bayesian_ssh::services::snippet`.
mod preview_engine {
    use super::{SnippetPreview, normalize_optional};
    use bayesian_ssh::models::{Snippet, SnippetParam};
    use std::collections::{HashMap, HashSet};

    #[derive(Debug, PartialEq, Eq)]
    enum Token<'a> {
        Literal(&'a str),
        Placeholder(&'a str),
    }

    /// POSIX single-quote a value so `sh` treats it as a single literal word.
    ///
    /// Wraps the value in `'...'` and escapes any embedded `'` as `'\''`.
    pub(super) fn shell_quote(value: &str) -> String {
        let mut out = String::with_capacity(value.len() + 2);
        out.push('\'');
        for ch in value.chars() {
            if ch == '\'' {
                out.push_str("'\\''");
            } else {
                out.push(ch);
            }
        }
        out.push('\'');
        out
    }

    pub(super) fn is_valid_param_name(name: &str) -> bool {
        let mut chars = name.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        if !(first.is_ascii_alphabetic() || first == '_') {
            return false;
        }
        chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    }

    fn tokenize(body: &str) -> Result<Vec<Token<'_>>, String> {
        let mut tokens = Vec::new();
        let mut rest = body;

        while !rest.is_empty() {
            let next_open = rest.find("{{");
            let next_close = rest.find("}}");

            match (next_open, next_close) {
                (None, None) => {
                    tokens.push(Token::Literal(rest));
                    break;
                }
                (None, Some(_)) => {
                    return Err("Malformed placeholder: stray '}}' without matching '{{'.".into());
                }
                (Some(open_idx), Some(close_idx)) if close_idx < open_idx => {
                    return Err("Malformed placeholder: stray '}}' before '{{'.".into());
                }
                (Some(open_idx), _) => {
                    if open_idx > 0 {
                        tokens.push(Token::Literal(&rest[..open_idx]));
                    }
                    let after_open = &rest[open_idx + 2..];
                    let Some(close_rel) = after_open.find("}}") else {
                        return Err("Malformed placeholder: unclosed '{{'.".into());
                    };
                    let inner = &after_open[..close_rel];
                    if inner.contains("{{") {
                        return Err("Malformed placeholder: nested '{{' inside placeholder.".into());
                    }
                    let name = inner.trim();
                    if name.is_empty() {
                        return Err("Malformed placeholder: empty '{{}}'.".into());
                    }
                    if !is_valid_param_name(name) {
                        return Err(format!(
                            "Malformed placeholder '{{{{{name}}}}}': parameter names must start with a letter or '_' and contain only letters, digits, '_' or '-'."
                        ));
                    }
                    tokens.push(Token::Placeholder(name));
                    rest = &after_open[close_rel + 2..];
                }
            }
        }

        Ok(tokens)
    }

    pub(super) fn validate_template(
        name: &str,
        body: &str,
        params: &[SnippetParam],
    ) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("Snippet name cannot be empty.".into());
        }
        if body.trim().is_empty() {
            return Err("Snippet command body cannot be empty.".into());
        }
        let _ = tokenize(body)?;

        let mut seen = HashSet::new();
        for param in params {
            let pname = param.name.trim();
            if !is_valid_param_name(pname) {
                return Err(format!(
                    "Invalid parameter name '{pname}': must start with a letter or '_' and contain only letters, digits, '_' or '-'."
                ));
            }
            if !seen.insert(pname.to_string()) {
                return Err(format!("Duplicate parameter definition '{pname}'."));
            }
            if !param.choices.is_empty()
                && let Some(default) = normalize_optional(param.default.as_deref())
                && !param.choices.iter().any(|c| c == &default)
            {
                return Err(format!(
                    "Default value '{default}' for parameter '{pname}' is not in its allowed choices."
                ));
            }
        }
        Ok(())
    }

    pub(super) fn render_preview(
        snippet: &Snippet,
        params_map: &HashMap<String, String>,
        target_count: usize,
    ) -> Result<SnippetPreview, String> {
        let tokens = tokenize(&snippet.body)?;
        let param_defs: HashMap<&str, &SnippetParam> = snippet
            .params
            .iter()
            .map(|p| (p.name.as_str(), p))
            .collect();

        let mut missing_required: Vec<String> = Vec::new();
        let mut missing_seen: HashSet<String> = HashSet::new();
        let mut raw_params_used: Vec<String> = Vec::new();
        let mut raw_seen: HashSet<String> = HashSet::new();
        let mut rendered = String::with_capacity(snippet.body.len());

        for token in tokens {
            match token {
                Token::Literal(lit) => rendered.push_str(lit),
                Token::Placeholder(name) => {
                    let def = param_defs.get(name).copied();
                    let required = def.is_none_or(|p| p.required);
                    let supplied = params_map
                        .get(name)
                        .map(String::as_str)
                        .filter(|s| !s.is_empty());
                    let fallback = def
                        .and_then(|p| p.default.as_deref())
                        .filter(|s| !s.is_empty());

                    let resolved = match supplied.or(fallback) {
                        Some(val) => val,
                        None if required => {
                            if missing_seen.insert(name.to_string()) {
                                missing_required.push(name.to_string());
                            }
                            continue;
                        }
                        None => "",
                    };

                    if let Some(p) = def
                        && !p.choices.is_empty()
                        && (!resolved.is_empty() || required)
                        && !p.choices.iter().any(|c| c == resolved)
                    {
                        return Err(format!(
                            "Invalid value '{resolved}' for parameter '{name}'. Allowed choices: {}.",
                            p.choices.join(", ")
                        ));
                    }

                    let is_raw = def.is_some_and(|p| p.raw);
                    if is_raw {
                        if raw_seen.insert(name.to_string()) {
                            raw_params_used.push(name.to_string());
                        }
                        rendered.push_str(resolved);
                    } else {
                        rendered.push_str(&shell_quote(resolved));
                    }
                }
            }
        }

        if !missing_required.is_empty() {
            return Err(format!(
                "Missing required parameter(s): {}.",
                missing_required.join(", ")
            ));
        }

        Ok(SnippetPreview {
            snippet_id: snippet.id.to_string(),
            snippet_name: snippet.name.clone(),
            rendered,
            risk: snippet.risk,
            target_count,
            requires_confirmation: snippet.requires_confirmation(target_count),
            raw_params_used,
        })
    }
}

fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn clean_tags(tags: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for tag in tags {
        let trimmed = tag.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_ascii_lowercase()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn clean_params(params: Vec<SnippetParam>) -> Vec<SnippetParam> {
    params
        .into_iter()
        .map(|p| SnippetParam {
            name: p.name.trim().to_string(),
            description: normalize_optional(p.description.as_deref()),
            default: normalize_optional(p.default.as_deref()),
            required: p.required,
            choices: p
                .choices
                .into_iter()
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .collect(),
            raw: p.raw,
        })
        .collect()
}

fn save_snippet_in_db(db: &Database, input: SaveSnippetInput) -> Result<Snippet, CommandError> {
    let name = input.name.trim().to_string();
    let description = normalize_optional(input.description.as_deref());
    let body = input.body.trim_end_matches(['\r', '\n']).to_string();
    let params = clean_params(input.params);
    let tags = clean_tags(input.tags);

    preview_engine::validate_template(&name, &body, &params).map_err(CommandError::from)?;

    if let Some(id_raw) = normalize_optional(input.id.as_deref()) {
        let id = Uuid::parse_str(&id_raw)?;
        let existing = db
            .snippet(&id.to_string())?
            .ok_or_else(|| CommandError::from(format!("Snippet '{id_raw}' not found.")))?;

        if existing.name != name
            && let Some(conflict) = db.snippet(&name)?
            && conflict.id != id
        {
            return Err(format!("A snippet named '{name}' already exists.").into());
        }

        let updated = Snippet {
            id,
            name,
            description,
            body,
            params,
            tags,
            risk: input.risk,
            usage_count: existing.usage_count,
            last_used: existing.last_used,
            created_at: existing.created_at,
            updated_at: Utc::now(),
        };
        db.update_snippet(&updated)?;
        Ok(db.snippet(&id.to_string())?.unwrap_or(updated))
    } else {
        if db.snippet(&name)?.is_some() {
            return Err(format!("A snippet named '{name}' already exists.").into());
        }
        let snippet = Snippet::new(name, body, description, params, tags, input.risk);
        db.add_snippet(&snippet)?;
        Ok(snippet)
    }
}

fn delete_snippet_in_db(db: &Database, id_or_name: &str) -> Result<bool, CommandError> {
    let key = id_or_name.trim();
    if key.is_empty() {
        return Err("Snippet identifier cannot be empty.".into());
    }
    db.remove_snippet(key).map_err(CommandError::from)
}

fn render_snippet_preview_in_db(
    db: &Database,
    id_or_name: &str,
    params_map: &HashMap<String, String>,
    target_count: usize,
) -> Result<SnippetPreview, CommandError> {
    let key = id_or_name.trim();
    let snippet = db
        .snippet(key)?
        .ok_or_else(|| CommandError::from(format!("Snippet '{key}' not found.")))?;
    preview_engine::render_preview(&snippet, params_map, target_count).map_err(CommandError::from)
}

fn record_snippet_use_in_db(db: &Database, id_or_name: &str) -> Result<(), CommandError> {
    let key = id_or_name.trim();
    if key.is_empty() {
        return Err("Snippet identifier cannot be empty.".into());
    }
    let updated = db.record_snippet_usage(key)?;
    if !updated {
        return Err(format!("Snippet '{key}' not found.").into());
    }
    Ok(())
}

#[tauri::command]
pub async fn list_snippets() -> Result<Vec<Snippet>, CommandError> {
    tokio::task::spawn_blocking(|| {
        let (db, _) = open_db_and_config()?;
        db.list_snippets().map_err(CommandError::from)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn save_snippet(snippet: SaveSnippetInput) -> Result<Snippet, CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, _) = open_db_and_config()?;
        save_snippet_in_db(&db, snippet)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn delete_snippet(id_or_name: String) -> Result<bool, CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, _) = open_db_and_config()?;
        delete_snippet_in_db(&db, &id_or_name)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn render_snippet_preview(
    id_or_name: String,
    params_map: HashMap<String, String>,
    target_count: usize,
) -> Result<SnippetPreview, CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, _) = open_db_and_config()?;
        render_snippet_preview_in_db(&db, &id_or_name, &params_map, target_count)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[tauri::command]
pub async fn record_snippet_use(id_or_name: String) -> Result<(), CommandError> {
    tokio::task::spawn_blocking(move || {
        let (db, _) = open_db_and_config()?;
        record_snippet_use_in_db(&db, &id_or_name)
    })
    .await
    .map_err(|e| CommandError::from(format!("Background task failed: {e}")))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use bayesian_ssh::config::AppConfig;
    use tempfile::tempdir;

    fn temp_db() -> (tempfile::TempDir, Database) {
        let dir = tempdir().expect("create temp dir");
        let config = AppConfig {
            database_path: dir.path().join("snippets-test.db"),
            ..Default::default()
        };
        let db = Database::new(&config).expect("init database");
        (dir, db)
    }

    fn param(name: &str, raw: bool) -> SnippetParam {
        SnippetParam {
            name: name.to_string(),
            description: None,
            default: None,
            required: true,
            choices: Vec::new(),
            raw,
        }
    }

    #[test]
    fn posix_shell_quote_prevents_injection_and_escapes_single_quotes() {
        assert_eq!(preview_engine::shell_quote("nginx"), "'nginx'");
        assert_eq!(
            preview_engine::shell_quote("nginx; rm -rf /"),
            "'nginx; rm -rf /'"
        );
        assert_eq!(preview_engine::shell_quote("$(whoami)"), "'$(whoami)'");
        assert_eq!(preview_engine::shell_quote("it's"), "'it'\\''s'");
        assert_eq!(preview_engine::shell_quote(""), "''");
    }

    #[test]
    fn render_quotes_by_default_and_flags_raw_params() {
        let snippet = Snippet::new(
            "restart-with-flags".into(),
            "systemctl {{action}} {{service}} {{extra_flags}}".into(),
            Some("Restart a systemd unit".into()),
            vec![
                SnippetParam {
                    name: "action".into(),
                    description: None,
                    default: Some("restart".into()),
                    required: true,
                    choices: vec!["status".into(), "restart".into(), "reload".into()],
                    raw: false,
                },
                param("service", false),
                SnippetParam {
                    name: "extra_flags".into(),
                    description: None,
                    default: None,
                    required: false,
                    choices: Vec::new(),
                    raw: true,
                },
            ],
            vec!["systemd".into()],
            SnippetRisk::Mutating,
        );

        let mut values = HashMap::new();
        values.insert("service".into(), "nginx; rm -rf /".into());
        values.insert("extra_flags".into(), "--no-block".into());

        let preview = preview_engine::render_preview(&snippet, &values, 3).expect("render");
        assert_eq!(
            preview.rendered,
            "systemctl 'restart' 'nginx; rm -rf /' --no-block"
        );
        assert_eq!(preview.raw_params_used, vec!["extra_flags"]);
        assert!(preview.requires_confirmation);
        assert_eq!(preview.target_count, 3);
    }

    #[test]
    fn requires_confirmation_follows_risk_and_target_count_matrix() {
        let readonly = Snippet::new(
            "ro".into(),
            "uptime".into(),
            None,
            vec![],
            vec![],
            SnippetRisk::Readonly,
        );
        let mutating = Snippet::new(
            "mut".into(),
            "systemctl reload nginx".into(),
            None,
            vec![],
            vec![],
            SnippetRisk::Mutating,
        );
        let destructive = Snippet::new(
            "dest".into(),
            "rm -rf /tmp/cache".into(),
            None,
            vec![],
            vec![],
            SnippetRisk::Destructive,
        );

        let empty = HashMap::new();
        assert!(
            !preview_engine::render_preview(&readonly, &empty, 1)
                .unwrap()
                .requires_confirmation
        );
        assert!(
            !preview_engine::render_preview(&readonly, &empty, 10)
                .unwrap()
                .requires_confirmation
        );
        assert!(
            !preview_engine::render_preview(&mutating, &empty, 1)
                .unwrap()
                .requires_confirmation
        );
        assert!(
            preview_engine::render_preview(&mutating, &empty, 2)
                .unwrap()
                .requires_confirmation
        );
        assert!(
            preview_engine::render_preview(&destructive, &empty, 1)
                .unwrap()
                .requires_confirmation
        );
        assert!(
            preview_engine::render_preview(&destructive, &empty, 5)
                .unwrap()
                .requires_confirmation
        );
    }

    #[test]
    fn missing_required_and_malformed_placeholders_fail_validation() {
        let snippet = Snippet::new(
            "tail-log".into(),
            "tail -n {{lines}} {{path}}".into(),
            None,
            vec![param("lines", false), param("path", false)],
            vec![],
            SnippetRisk::Readonly,
        );

        let err = preview_engine::render_preview(&snippet, &HashMap::new(), 1).unwrap_err();
        assert!(err.contains("lines"));
        assert!(err.contains("path"));

        for bad in [
            "echo {{unclosed",
            "echo stray}}",
            "echo {{}}",
            "echo {{bad name}}",
            "echo {{a;b}}",
        ] {
            assert!(
                preview_engine::validate_template("bad", bad, &[]).is_err(),
                "expected template '{bad}' to fail validation"
            );
        }
    }

    #[test]
    fn invalid_choice_value_fails_preview() {
        let snippet = Snippet::new(
            "svc".into(),
            "systemctl {{action}} nginx".into(),
            None,
            vec![SnippetParam {
                name: "action".into(),
                description: None,
                default: None,
                required: true,
                choices: vec!["status".into(), "reload".into()],
                raw: false,
            }],
            vec![],
            SnippetRisk::Mutating,
        );
        let mut values = HashMap::new();
        values.insert("action".into(), "stop".into());
        let err = preview_engine::render_preview(&snippet, &values, 1).unwrap_err();
        assert!(err.contains("Allowed choices"));
    }

    #[test]
    fn db_crud_preview_and_usage_roundtrip() {
        let (_dir, db) = temp_db();

        let created = save_snippet_in_db(
            &db,
            SaveSnippetInput {
                id: None,
                name: "tail-service".into(),
                description: Some("Inspect journal logs".into()),
                body: "journalctl -u {{unit}} -n 50".into(),
                params: vec![param("unit", false)],
                tags: vec!["logs".into(), " systemd ".into(), "LOGS".into()],
                risk: SnippetRisk::Readonly,
            },
        )
        .expect("create snippet");
        assert_eq!(created.tags, vec!["logs", "systemd"]);
        assert_eq!(created.usage_count, 0);

        let mut map = HashMap::new();
        map.insert("unit".into(), "api's".into());
        let preview = render_snippet_preview_in_db(&db, &created.id.to_string(), &map, 1)
            .expect("render preview");
        assert_eq!(preview.rendered, "journalctl -u 'api'\\''s' -n 50");
        assert!(!preview.requires_confirmation);
        assert!(preview.raw_params_used.is_empty());

        record_snippet_use_in_db(&db, &created.name).expect("record use");
        let after_use = db.snippet(&created.name).unwrap().unwrap();
        assert_eq!(after_use.usage_count, 1);
        assert!(after_use.last_used.is_some());

        let updated = save_snippet_in_db(
            &db,
            SaveSnippetInput {
                id: Some(created.id.to_string()),
                name: "purge-cache".into(),
                description: Some("Purge temp cache".into()),
                body: "rm -rf /var/cache/{{dir}}".into(),
                params: vec![param("dir", false)],
                tags: vec!["ops".into()],
                risk: SnippetRisk::Destructive,
            },
        )
        .expect("update snippet");
        assert_eq!(updated.name, "purge-cache");
        assert_eq!(updated.risk, SnippetRisk::Destructive);
        assert_eq!(updated.usage_count, 1);

        assert!(delete_snippet_in_db(&db, &updated.id.to_string()).expect("delete"));
        assert!(!delete_snippet_in_db(&db, &updated.id.to_string()).expect("delete again"));
        assert!(db.list_snippets().unwrap().is_empty());
    }
}
