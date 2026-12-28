use crate::database::Database;
use crate::services::snippet::{export_snippets_json, filter_snippets, import_snippets_json};
use crate::ui::{Glyph, Style};
use anyhow::{Context, Result};
use std::io::Write;
use std::path::Path;

pub(super) fn execute_export(
    db: &Database,
    output: Option<String>,
    tag: Option<String>,
) -> Result<()> {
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

    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .context("Failed to create temporary export file")?;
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

pub(super) fn execute_import(db: &Database, file: &str, overwrite: bool) -> Result<()> {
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

pub(super) fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest).to_string_lossy().into_owned();
    }
    path.to_string()
}
