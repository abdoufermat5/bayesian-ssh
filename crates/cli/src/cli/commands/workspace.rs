//! `bssh workspace`: inspect and remove saved Desktop Console workspace layouts.

use crate::cli::WorkspaceCommands;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::Workspace;
use anyhow::{Result, bail};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashSet;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LayoutStats {
    pub tabs: usize,
    pub hosts: usize,
    pub groups: usize,
    pub splits: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct WorkspaceListItem {
    id: String,
    name: String,
    description: Option<String>,
    tabs: usize,
    hosts: usize,
    groups: usize,
    splits: usize,
    created_at: String,
    updated_at: String,
}

/// Execute `bssh workspace <subcommand>`.
pub async fn execute(command: WorkspaceCommands, config: AppConfig) -> Result<()> {
    let db = Database::new(&config)?;

    match command {
        WorkspaceCommands::List { json } => list_workspaces(&db, json),
        WorkspaceCommands::Remove { name } => remove_workspace(&db, &name),
    }
}

/// Extract tab, host, group, and split counts from a workspace's `layout_json`.
///
/// Supports the versioned Desktop `WorkspaceLayoutV1` schema (`tabs`, `groups`,
/// `splits`) and falls back safely to zero counts for partial or legacy payloads.
pub fn summarize_layout(layout_json: &str) -> LayoutStats {
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(layout_json) else {
        return LayoutStats {
            tabs: 0,
            hosts: 0,
            groups: 0,
            splits: 0,
        };
    };

    let mut host_ids = HashSet::new();
    let tabs = match map.get("tabs").and_then(Value::as_array) {
        Some(items) => {
            for item in items {
                if let Some(conn_id) = item
                    .get("connection_id")
                    .or_else(|| item.get("connectionId"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    host_ids.insert(conn_id.to_owned());
                }
            }
            items.len()
        }
        None => 0,
    };

    if host_ids.is_empty()
        && let Some(hosts) = map
            .get("hosts")
            .or_else(|| map.get("connection_ids"))
            .and_then(Value::as_array)
    {
        for entry in hosts {
            if let Some(id) = entry.as_str().filter(|s| !s.is_empty()) {
                host_ids.insert(id.to_owned());
            }
        }
    }

    let groups = map
        .get("groups")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let splits = map
        .get("splits")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);

    LayoutStats {
        tabs,
        hosts: host_ids.len(),
        groups,
        splits,
    }
}

fn to_list_item(ws: &Workspace) -> WorkspaceListItem {
    let stats = summarize_layout(&ws.layout_json);
    WorkspaceListItem {
        id: ws.id.to_string(),
        name: ws.name.clone(),
        description: ws.description.clone(),
        tabs: stats.tabs,
        hosts: stats.hosts,
        groups: stats.groups,
        splits: stats.splits,
        created_at: ws.created_at.to_rfc3339(),
        updated_at: ws.updated_at.to_rfc3339(),
    }
}

fn format_workspace_list_json(workspaces: &[Workspace]) -> Result<String> {
    let items: Vec<WorkspaceListItem> = workspaces.iter().map(to_list_item).collect();
    Ok(serde_json::to_string_pretty(&items)?)
}

fn format_workspace_list_text(workspaces: &[Workspace]) -> String {
    if workspaces.is_empty() {
        return "No saved workspaces yet.\nSave a Console layout in the Desktop app (Save current layout…) to create one.".to_string();
    }

    let mut lines = Vec::with_capacity(workspaces.len() + 2);
    lines.push(format!(
        "{:<24} {:<16} {:<20} {}",
        "NAME", "LAYOUT", "UPDATED", "DESCRIPTION"
    ));

    for ws in workspaces {
        let stats = summarize_layout(&ws.layout_json);
        let tab_label = if stats.tabs == 1 { "tab" } else { "tabs" };
        let host_label = if stats.hosts == 1 { "host" } else { "hosts" };
        let layout = format!("{} {tab_label} / {} {host_label}", stats.tabs, stats.hosts);
        let updated = ws.updated_at.format("%Y-%m-%d %H:%M UTC").to_string();
        let desc = ws.description.as_deref().unwrap_or("-");
        lines.push(format!(
            "{:<24} {:<16} {:<20} {}",
            ws.name, layout, updated, desc
        ));
    }

    lines.join("\n")
}

fn list_workspaces(db: &Database, json: bool) -> Result<()> {
    let workspaces = db.list_workspaces()?;
    if json {
        println!("{}", format_workspace_list_json(&workspaces)?);
    } else {
        println!("{}", format_workspace_list_text(&workspaces));
    }
    Ok(())
}

fn remove_workspace(db: &Database, name: &str) -> Result<()> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        bail!("Workspace name cannot be empty");
    }
    if !db.remove_workspace(trimmed)? {
        bail!("Workspace '{trimmed}' not found");
    }
    println!("Removed workspace '{trimmed}'");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::Database;
    use tempfile::TempDir;

    fn temp_db() -> (TempDir, Database) {
        let dir = TempDir::new().unwrap();
        let config = AppConfig {
            database_path: dir.path().join("test.db"),
            ..Default::default()
        };
        let db = Database::new(&config).unwrap();
        (dir, db)
    }

    #[test]
    fn summarize_layout_counts_v1_tabs_unique_hosts_groups_and_splits() {
        let layout = serde_json::json!({
            "version": 1,
            "tabs": [
                { "slot": "t0", "connection_id": "conn-a", "group_index": 0 },
                { "slot": "t1", "connection_id": "conn-b", "group_index": 0 },
                { "slot": "t2", "connection_id": "conn-a", "group_index": null }
            ],
            "groups": [
                { "name": "prod", "color": "red", "collapsed": false, "connection_ids": ["conn-a", "conn-b"] }
            ],
            "splits": [
                {
                    "kind": "split",
                    "direction": "row",
                    "ratio": 0.6,
                    "first": { "kind": "slot", "slot": "t0" },
                    "second": { "kind": "slot", "slot": "t1" }
                }
            ],
            "active_slot": "t0"
        })
        .to_string();

        let stats = summarize_layout(&layout);
        assert_eq!(
            stats,
            LayoutStats {
                tabs: 3,
                hosts: 2,
                groups: 1,
                splits: 1,
            }
        );
    }

    #[test]
    fn summarize_layout_handles_malformed_or_minimal_json() {
        assert_eq!(
            summarize_layout("not json"),
            LayoutStats {
                tabs: 0,
                hosts: 0,
                groups: 0,
                splits: 0,
            }
        );
        assert_eq!(
            summarize_layout(r#"{"hosts":["h1","h2","h1"]}"#),
            LayoutStats {
                tabs: 0,
                hosts: 2,
                groups: 0,
                splits: 0,
            }
        );
    }

    #[test]
    fn format_workspace_list_text_and_json_include_metadata_and_counts() {
        let ws = Workspace::new(
            "incident-prod".to_string(),
            Some("API + DB triage".to_string()),
            serde_json::json!({
                "version": 1,
                "tabs": [
                    { "slot": "t0", "connection_id": "c1", "group_index": null },
                    { "slot": "t1", "connection_id": "c2", "group_index": null }
                ],
                "groups": [],
                "splits": []
            })
            .to_string(),
        );

        let text = format_workspace_list_text(std::slice::from_ref(&ws));
        assert!(text.contains("incident-prod"));
        assert!(text.contains("2 tabs / 2 hosts"));
        assert!(text.contains("API + DB triage"));
        assert!(text.contains("UTC"));

        let json_str = format_workspace_list_json(std::slice::from_ref(&ws)).unwrap();
        let parsed: Value = serde_json::from_str(&json_str).unwrap();
        let arr = parsed.as_array().unwrap();
        assert_eq!(arr.len(), 1);
        assert_eq!(arr[0]["name"], "incident-prod");
        assert_eq!(arr[0]["description"], "API + DB triage");
        assert_eq!(arr[0]["tabs"], 2);
        assert_eq!(arr[0]["hosts"], 2);
    }

    #[test]
    fn remove_workspace_deletes_existing_and_errors_when_missing() {
        let (_dir, db) = temp_db();
        let ws = Workspace::new(
            "oncall".to_string(),
            None,
            r#"{"version":1,"tabs":[],"groups":[],"splits":[]}"#.to_string(),
        );
        db.upsert_workspace(&ws).unwrap();

        remove_workspace(&db, "oncall").unwrap();
        assert!(db.list_workspaces().unwrap().is_empty());

        let err = remove_workspace(&db, "oncall").unwrap_err();
        assert!(err.to_string().contains("not found"));
    }
}
