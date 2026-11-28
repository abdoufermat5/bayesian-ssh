//! CLI handler for `bssh snippet` subcommands.

use crate::cli::commands::exec::{CliLimits, run_command_on_targets};
use crate::cli::parser::SnippetCommands;
use crate::cli::utils::{confirm, format_duration, resolve_connection, truncate_display};
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Connection, Snippet, SnippetRisk};
use crate::services::SshService;
use crate::services::snippet::{
    RenderedSnippet, export_snippets_json, filter_snippets, import_snippets_json,
    is_valid_param_name, parse_param_spec, render_snippet, sync_params_with_body, validate_snippet,
};
use crate::ui::{Glyph, KvList, Style, Table, Tone, heading};
use anyhow::{Context, Result, bail};
use std::collections::{HashMap, HashSet};
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::time::Duration;
use tracing::info;

pub async fn execute(command: SnippetCommands, config: AppConfig) -> Result<()> {
    match command {
        SnippetCommands::Add {
            name,
            body,
            description,
            tag,
            risk,
            param,
        } => {
            let db = Database::new(&config)?;
            execute_add(&db, name, body, description, tag, risk, param)
        }
        SnippetCommands::List { tag, query, json } => {
            let db = Database::new(&config)?;
            execute_list(&db, tag, query, json)
        }
        SnippetCommands::Show { name, json } => {
            let db = Database::new(&config)?;
            execute_show(&db, &name, json)
        }
        SnippetCommands::Edit {
            name,
            body,
            description,
            risk,
            tag,
            param,
        } => {
            let db = Database::new(&config)?;
            execute_edit(&db, &name, body, description, risk, tag, param)
        }
        SnippetCommands::Remove { name } => {
            let db = Database::new(&config)?;
            execute_remove(&db, &name)
        }
        SnippetCommands::Run {
            name,
            target,
            tag,
            all,
            param,
            dry_run,
            yes,
            timeout,
            max_output,
        } => {
            let limits = CliLimits {
                timeout: timeout.map(Duration::from_secs),
                max_output_bytes: max_output.map(|n| usize::try_from(n).unwrap_or(usize::MAX)),
            };
            execute_run(
                RunSnippetArgs {
                    name,
                    target,
                    tag,
                    all,
                    params: param,
                    dry_run,
                    yes,
                    limits,
                },
                config,
            )
            .await
        }
        SnippetCommands::Export { output, tag } => {
            let db = Database::new(&config)?;
            execute_export(&db, output, tag)
        }
        SnippetCommands::Import { file, overwrite } => {
            let db = Database::new(&config)?;
            execute_import(&db, &file, overwrite)
        }
    }
}

struct RunSnippetArgs {
    name: String,
    target: Option<String>,
    tag: Option<String>,
    all: bool,
    params: Vec<String>,
    dry_run: bool,
    yes: bool,
    limits: CliLimits,
}

fn execute_add(
    db: &Database,
    name: String,
    body_parts: Vec<String>,
    description: Option<String>,
    tags: Vec<String>,
    risk: SnippetRisk,
    param_specs: Vec<String>,
) -> Result<()> {
    let name = name.trim().to_string();
    if db.snippet(&name)?.is_some() {
        bail!(
            "Snippet '{name}' already exists (use `bssh snippet edit {name}` to update it)"
        );
    }

    let body = body_parts.join(" ");
    let parsed_overrides = param_specs
        .iter()
        .map(|s| parse_param_spec(s))
        .collect::<Result<Vec<_>>>()?;
    let params = sync_params_with_body(&body, &[], &parsed_overrides)?;
    let normalized_tags = normalize_tags(tags);
    let normalized_desc = description
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty());

    let snippet = Snippet::new(name, body, normalized_desc, params, normalized_tags, risk);
    validate_snippet(&snippet)?;
    db.add_snippet(&snippet)?;

    let style = Style::terminal();
    info!("Added snippet '{}'", snippet.name);
    println!(
        "{} Saved snippet {} ({})",
        style.mark(Glyph::Ok),
        style.paint(Tone::Strong, &snippet.name),
        paint_risk(&style, snippet.risk)
    );
    if !snippet.params.is_empty() {
        let param_summary: Vec<String> = snippet
            .params
            .iter()
            .map(|p| {
                let mut label = p.name.clone();
                if let Some(ref d) = p.default {
                    label.push_str(&format!("={d}"));
                }
                if p.raw {
                    label.push_str(" [raw]");
                }
                label
            })
            .collect();
        println!(
            "  {}",
            style.paint(
                Tone::Dim,
                &format!("Parameters: {}", param_summary.join(", "))
            )
        );
    }
    Ok(())
}

fn execute_list(
    db: &Database,
    tag: Option<String>,
    query: Option<String>,
    json: bool,
) -> Result<()> {
    let snippets = filter_snippets(db.list_snippets()?, tag.as_deref(), query.as_deref());

    if json {
        println!("{}", serde_json::to_string_pretty(&snippets)?);
        return Ok(());
    }

    let style = Style::terminal();
    if snippets.is_empty() {
        println!("{} No snippets found.", style.mark(Glyph::Dot));
        if tag.is_some() || query.is_some() {
            println!(
                "  {}",
                style.paint(
                    Tone::Dim,
                    "Try clearing --tag / --query or create one with `bssh snippet add`."
                )
            );
        } else {
            println!(
                "  {}",
                style.paint(
                    Tone::Dim,
                    "Create one with `bssh snippet add <name> <command>`."
                )
            );
        }
        return Ok(());
    }

    let dot = style.glyph(Glyph::Dot);
    let mut meta_parts = vec![snippets.len().to_string()];
    if let Some(ref t) = tag {
        meta_parts.push(format!("tag: {t}"));
    }
    if let Some(ref q) = query {
        meta_parts.push(format!("query: {q}"));
    }
    let meta = meta_parts.join(&format!(" {dot} "));
    println!("{}", heading(&style, "Snippets", Some(&meta)));

    let mut table = Table::new(&["#", "NAME", "RISK", "USES", "TAGS", "BODY"])
        .align_right(0)
        .align_right(3);

    for (i, snippet) in snippets.iter().enumerate() {
        let single_line_body = snippet.body.lines().next().unwrap_or("").trim();
        let body_preview = if snippet.body.lines().count() > 1 {
            format!("{} …", truncate_display(single_line_body, 40))
        } else {
            truncate_display(single_line_body, 44)
        };
        let tags_cell = if snippet.tags.is_empty() {
            style.paint(Tone::Dim, "-")
        } else {
            style.paint(Tone::Dim, &snippet.tags.join(", "))
        };
        table.row(vec![
            style.paint(Tone::Dim, &(i + 1).to_string()),
            style.paint(Tone::Strong, &snippet.name),
            paint_risk(&style, snippet.risk),
            style.paint(Tone::Dim, &snippet.usage_count.to_string()),
            tags_cell,
            body_preview,
        ]);
    }

    println!("{}", table.render(&style).trim_end_matches('\n'));
    println!(
        "\n{}",
        style.paint(
            Tone::Dim,
            &format!("Total: {} snippet(s)", snippets.len())
        )
    );
    Ok(())
}

fn execute_show(db: &Database, name: &str, json: bool) -> Result<()> {
    let snippet = db
        .snippet(name)?
        .ok_or_else(|| anyhow::anyhow!("Snippet '{name}' not found"))?;

    if json {
        println!("{}", serde_json::to_string_pretty(&snippet)?);
        return Ok(());
    }

    let style = Style::terminal();
    let meta = format!("id {}", snippet.id);
    println!("{}\n", heading(&style, &snippet.name, Some(&meta)));

    let mut kv = KvList::new();
    kv.push("Risk", paint_risk(&style, snippet.risk));
    if let Some(ref desc) = snippet.description {
        kv.push("Description", desc.clone());
    }
    if !snippet.tags.is_empty() {
        kv.push("Tags", snippet.tags.join(", "));
    }
    kv.push("Usage count", snippet.usage_count.to_string());
    if let Some(last_used) = snippet.last_used {
        kv.push(
            "Last used",
            format!(
                "{} ({})",
                last_used.format("%Y-%m-%d %H:%M:%S UTC"),
                format_duration(last_used)
            ),
        );
    }
    kv.push(
        "Created",
        snippet.created_at.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
    );
    kv.push(
        "Updated",
        snippet.updated_at.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
    );
    println!("{}", kv.render(&style).trim_end_matches('\n'));

    if !snippet.params.is_empty() {
        println!("\n{}", style.label("Parameters"));
        for p in &snippet.params {
            let mut flags = Vec::new();
            if let Some(ref d) = p.default {
                flags.push(format!("default={d}"));
            } else if p.required {
                flags.push("required".to_string());
            } else {
                flags.push("optional".to_string());
            }
            if !p.choices.is_empty() {
                flags.push(format!("choices=[{}]", p.choices.join(", ")));
            }
            let raw_badge = if p.raw {
                format!(" {}", style.paint(Tone::Warn, "[raw: unquoted]"))
            } else {
                String::new()
            };
            println!(
                "  {} {}{}",
                style.paint(Tone::Strong, &p.name),
                style.paint(Tone::Dim, &format!("({})", flags.join(", "))),
                raw_badge
            );
            if let Some(ref desc) = p.description {
                println!("    {}", style.paint(Tone::Dim, desc));
            }
        }
    }

    println!("\n{}", style.label("Body"));
    let rail = style.paint(Tone::Dim, style.glyph(Glyph::Rail));
    for line in snippet.body.lines() {
        println!("  {rail} {line}");
    }
    Ok(())
}

fn execute_edit(
    db: &Database,
    name: &str,
    body: Option<String>,
    description: Option<String>,
    risk: Option<SnippetRisk>,
    tag: Option<Vec<String>>,
    param_specs: Vec<String>,
) -> Result<()> {
    if body.is_none()
        && description.is_none()
        && risk.is_none()
        && tag.is_none()
        && param_specs.is_empty()
    {
        bail!(
            "No changes specified. Pass at least one of --body, --description, --risk, --tag, or --param."
        );
    }

    let mut snippet = db
        .snippet(name)?
        .ok_or_else(|| anyhow::anyhow!("Snippet '{name}' not found"))?;

    if let Some(new_body) = body {
        snippet.body = new_body;
    }
    if let Some(new_desc) = description {
        let trimmed = new_desc.trim().to_string();
        snippet.description = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        };
    }
    if let Some(new_risk) = risk {
        snippet.risk = new_risk;
    }
    if let Some(new_tags) = tag {
        snippet.tags = normalize_tags(new_tags);
    }

    let parsed_overrides = param_specs
        .iter()
        .map(|s| parse_param_spec(s))
        .collect::<Result<Vec<_>>>()?;
    snippet.params = sync_params_with_body(&snippet.body, &snippet.params, &parsed_overrides)?;

    validate_snippet(&snippet)?;
    db.update_snippet(&snippet)?;

    let style = Style::terminal();
    info!("Updated snippet '{}'", snippet.name);
    println!(
        "{} Updated snippet {} ({})",
        style.mark(Glyph::Ok),
        style.paint(Tone::Strong, &snippet.name),
        paint_risk(&style, snippet.risk)
    );
    Ok(())
}

fn execute_remove(db: &Database, name: &str) -> Result<()> {
    if !db.remove_snippet(name)? {
        bail!("Snippet '{name}' not found");
    }
    let style = Style::terminal();
    info!("Removed snippet '{}'", name);
    println!(
        "{} Removed snippet {}",
        style.mark(Glyph::Ok),
        style.paint(Tone::Strong, name)
    );
    Ok(())
}

async fn execute_run(args: RunSnippetArgs, config: AppConfig) -> Result<()> {
    let ssh_service = SshService::new(config.clone())?;
    let snippet = ssh_service
        .database()
        .snippet(&args.name)?
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Snippet '{}' not found (run `bssh snippet list` to see saved snippets)",
                args.name
            )
        })?;

    let supplied = parse_kv_params(&args.params)?;
    let rendered = render_snippet(&snippet, &supplied)?;

    let targets: Vec<Connection> = if args.all {
        ssh_service.list_connections(None, false).await?
    } else if let Some(ref tag_name) = args.tag {
        ssh_service.list_connections(Some(tag_name), false).await?
    } else if let Some(ref target_str) = args.target {
        vec![resolve_connection(&ssh_service, target_str, "run snippet on", true, &config).await?]
    } else {
        bail!("Specify a target host, -t/--tag, or --all");
    };

    if targets.is_empty() {
        println!("No connections matching criteria.");
        return Ok(());
    }

    print_run_preview(&snippet, &rendered, &targets, args.dry_run);

    if args.dry_run {
        println!("\nDry-run complete. No remote commands were executed.");
        return Ok(());
    }

    if snippet.requires_confirmation(targets.len()) && !args.yes {
        let prompt = confirmation_prompt(&snippet, targets.len());
        if !std::io::stdin().is_terminal() {
            bail!(
                "Confirmation required to run {} snippet '{}' on {} host(s); re-run with --yes in non-interactive shells",
                snippet.risk,
                snippet.name,
                targets.len()
            );
        }
        if !confirm(&prompt, false)? {
            eprintln!("Operation cancelled.");
            return Ok(());
        }
    }

    // Confirm any pending team-sync route changes before running.
    for connection in &targets {
        ssh_service.confirm_pending_change(connection)?;
    }

    // Record usage once execution is authorized and about to start.
    ssh_service.database().record_snippet_usage(&snippet.name)?;

    if let Some(code) =
        run_command_on_targets(targets, &rendered.command, args.limits, &config).await?
    {
        std::process::exit(code);
    }

    Ok(())
}

fn execute_export(db: &Database, output: Option<String>, tag: Option<String>) -> Result<()> {
    let snippets = filter_snippets(db.list_snippets()?, tag.as_deref(), None);
    let json = export_snippets_json(&snippets)?;

    let Some(output_path) = output else {
        println!("{json}");
        return Ok(());
    };

    let expanded = expand_tilde(&output_path);
    let path = Path::new(&expanded);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).context("Failed to create parent directories")?;

    let mut tmp =
        tempfile::NamedTempFile::new_in(parent).context("Failed to create temporary export file")?;
    tmp.write_all(json.as_bytes())
        .context("Failed to write exported snippets")?;
    tmp.write_all(b"\n")
        .context("Failed to write trailing newline")?;
    tmp.persist(path)
        .with_context(|| format!("Failed to write {expanded}"))?;

    let style = Style::terminal();
    println!(
        "{} Exported {} snippet(s) to {}",
        style.mark(Glyph::Ok),
        snippets.len(),
        expanded
    );
    Ok(())
}

fn execute_import(db: &Database, file: &str, overwrite: bool) -> Result<()> {
    let expanded = expand_tilde(file);
    let raw = std::fs::read_to_string(&expanded)
        .with_context(|| format!("Failed to read snippet file '{expanded}'"))?;
    let incoming = import_snippets_json(&raw)?;

    let mut added = 0usize;
    let mut updated = 0usize;
    let mut skipped = 0usize;

    for mut snippet in incoming {
        if let Some(existing) = db.snippet(&snippet.name)? {
            if overwrite {
                snippet.id = existing.id;
                db.update_snippet(&snippet)?;
                updated += 1;
            } else {
                skipped += 1;
            }
        } else {
            db.add_snippet(&snippet)?;
            added += 1;
        }
    }

    let style = Style::terminal();
    println!(
        "{} Imported snippets from {}: {} added, {} updated, {} skipped",
        style.mark(Glyph::Ok),
        expanded,
        added,
        updated,
        skipped
    );
    Ok(())
}

fn parse_kv_params(entries: &[String]) -> Result<HashMap<String, String>> {
    let mut map = HashMap::with_capacity(entries.len());
    for entry in entries {
        let Some((key, value)) = entry.split_once('=') else {
            bail!("invalid parameter '{entry}': expected KEY=VALUE");
        };
        if !is_valid_param_name(key) {
            bail!("invalid parameter name '{key}': expected [a-zA-Z_][a-zA-Z0-9_-]*");
        }
        map.insert(key.to_string(), value.to_string());
    }
    Ok(map)
}

fn normalize_tags(tags: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for tag in tags {
        let t = tag.trim().to_string();
        if !t.is_empty() && seen.insert(t.clone()) {
            out.push(t);
        }
    }
    out
}

fn paint_risk(style: &Style, risk: SnippetRisk) -> String {
    match risk {
        SnippetRisk::Readonly => style.paint(Tone::Ok, risk.as_str()),
        SnippetRisk::Mutating => style.paint(Tone::Warn, risk.as_str()),
        SnippetRisk::Destructive => style.paint(Tone::Bad, risk.as_str()),
    }
}

fn confirmation_prompt(snippet: &Snippet, target_count: usize) -> String {
    format!(
        "Run {} snippet '{}' on {} host(s)?",
        snippet.risk, snippet.name, target_count
    )
}

fn print_run_preview(
    snippet: &Snippet,
    rendered: &RenderedSnippet,
    targets: &[Connection],
    dry_run: bool,
) {
    let style = Style::stderr();
    let banner = if dry_run {
        format!("[DRY-RUN] Snippet '{}'", snippet.name)
    } else {
        format!("Snippet '{}'", snippet.name)
    };
    let meta = format!(
        "{} {} {} host(s)",
        paint_risk(&style, rendered.risk),
        style.glyph(Glyph::Dot),
        targets.len()
    );
    eprintln!("{}", heading(&style, &banner, Some(&meta)));

    if !rendered.raw_params_used.is_empty() {
        eprintln!(
            "  {} {}",
            style.mark(Glyph::Ask),
            style.paint(
                Tone::Warn,
                &format!(
                    "WARNING: unquoted raw parameter(s) interpolated verbatim: {}",
                    rendered.raw_params_used.join(", ")
                )
            )
        );
    }

    eprintln!("  {}", style.label("Rendered command"));
    let rail = style.paint(Tone::Dim, style.glyph(Glyph::Rail));
    for line in rendered.command.lines() {
        eprintln!("    {rail} {line}");
    }
    if rendered.steps.len() > 1 {
        eprintln!(
            "  {}",
            style.paint(Tone::Dim, &format!("({} steps)", rendered.steps.len()))
        );
    }

    eprintln!("  {}", style.label("Targets"));
    for conn in targets {
        eprintln!(
            "    - {} {}",
            style.paint(Tone::Strong, &conn.name),
            style.paint(Tone::Dim, &format!("({}@{})", conn.user, conn.host))
        );
    }
}

fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest).to_string_lossy().into_owned();
    }
    path.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_kv_params_handles_equals_in_value() {
        let map = parse_kv_params(&[
            "service=nginx".to_string(),
            "filter=a=b=c".to_string(),
            "empty=".to_string(),
        ])
        .unwrap();
        assert_eq!(map.get("service").map(String::as_str), Some("nginx"));
        assert_eq!(map.get("filter").map(String::as_str), Some("a=b=c"));
        assert_eq!(map.get("empty").map(String::as_str), Some(""));
    }

    #[test]
    fn parse_kv_params_rejects_malformed_entries() {
        assert!(parse_kv_params(&["no_equals".to_string()]).is_err());
        assert!(parse_kv_params(&["1bad=val".to_string()]).is_err());
    }

    #[test]
    fn crud_export_and_import_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let config = AppConfig {
            database_path: dir.path().join("test.db"),
            ..Default::default()
        };
        let db = Database::new(&config).unwrap();

        execute_add(
            &db,
            "tail-logs".to_string(),
            vec!["journalctl -u {{service}} -n {{lines}}".to_string()],
            Some("Tail systemd logs".to_string()),
            vec!["ops".to_string(), "logs".to_string()],
            SnippetRisk::Readonly,
            vec!["lines:100".to_string()],
        )
        .unwrap();

        let saved = db.snippet("tail-logs").unwrap().unwrap();
        assert_eq!(saved.params.len(), 2);
        assert_eq!(saved.params[0].name, "service");
        assert!(saved.params[0].required);
        assert_eq!(saved.params[1].name, "lines");
        assert_eq!(saved.params[1].default.as_deref(), Some("100"));

        execute_edit(
            &db,
            "tail-logs",
            None,
            Some("Updated description".to_string()),
            Some(SnippetRisk::Mutating),
            Some(vec!["prod".to_string()]),
            vec![],
        )
        .unwrap();
        let edited = db.snippet("tail-logs").unwrap().unwrap();
        assert_eq!(edited.description.as_deref(), Some("Updated description"));
        assert_eq!(edited.risk, SnippetRisk::Mutating);
        assert_eq!(edited.tags, vec!["prod"]);

        // Export to file, remove, and re-import.
        let export_file = dir.path().join("snippets.json");
        execute_export(
            &db,
            Some(export_file.to_string_lossy().into_owned()),
            None,
        )
        .unwrap();

        execute_remove(&db, "tail-logs").unwrap();
        assert!(db.snippet("tail-logs").unwrap().is_none());

        execute_import(&db, &export_file.to_string_lossy(), false).unwrap();
        let reimported = db.snippet("tail-logs").unwrap().unwrap();
        assert_eq!(reimported.body, edited.body);
        assert_eq!(reimported.risk, SnippetRisk::Mutating);

        // Overwrite updates existing in place without failing.
        execute_import(&db, &export_file.to_string_lossy(), true).unwrap();
        assert_eq!(db.list_snippets().unwrap().len(), 1);
    }
}
