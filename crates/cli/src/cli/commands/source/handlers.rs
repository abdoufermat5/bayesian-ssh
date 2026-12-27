//! Subcommand handlers for `bssh source`.

use super::{
    AddRequest, Confirmation, Hosts, PeerScope, RemoveRequest, Selection, SyncMode, SyncRequest,
};
use crate::cli::utils::{confirm, format_duration};
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Source, SourceKind};
use crate::services::inventory::{provider_for, sync};
use anyhow::{Result, anyhow, bail};
use chrono::Utc;
use serde_json::{Map, Value, json};
use std::collections::HashSet;

pub(super) fn add(request: AddRequest, config: &AppConfig) -> Result<()> {
    let name = request.name.trim();
    if name.is_empty() {
        bail!("Source name cannot be empty.");
    }
    let kind: SourceKind = request.kind.parse().map_err(anyhow::Error::msg)?;
    if kind == SourceKind::Team {
        bail!("team sources are created by `bssh teams create` or `bssh teams join`");
    }

    ensure_flags_allowed(kind, &request)?;

    let mut source_config = Map::new();
    match kind {
        SourceKind::SshConfig => {
            if let Some(path) = &request.path {
                source_config.insert("path".into(), json!(path));
            }
        }
        SourceKind::Ansible => {
            let inventory = request
                .inventory
                .as_ref()
                .ok_or_else(|| anyhow!("--inventory is required for an ansible source"))?;
            source_config.insert("inventory".into(), json!(inventory));
        }
        SourceKind::Tailscale => {
            if request.peers == PeerScope::IncludeOffline {
                source_config.insert("include_offline".into(), json!(true));
            }
        }
        SourceKind::Aws => {
            if request.region.is_empty() {
                bail!("--region is required for an aws source");
            }
            let address = request.address.as_deref().unwrap_or("private");
            if !matches!(address, "private" | "public" | "dns") {
                bail!("--address must be private, public or dns for an aws source");
            }
            if let Some(profile) = &request.profile {
                source_config.insert("profile".into(), json!(profile));
            }
            source_config.insert("regions".into(), json!(request.region));
            source_config.insert("address".into(), json!(address));
        }
        SourceKind::Gcp => {
            let project = request
                .project
                .as_ref()
                .ok_or_else(|| anyhow!("--project is required for a gcp source"))?;
            let address = request.address.as_deref().unwrap_or("internal");
            if !matches!(address, "internal" | "external") {
                bail!("--address must be internal or external for a gcp source");
            }
            source_config.insert("project".into(), json!(project));
            source_config.insert("address".into(), json!(address));
        }
        SourceKind::Terraform => {
            if let Some(path) = &request.path {
                source_config.insert("path".into(), json!(path));
            }
            if let Some(address) = &request.address {
                source_config.insert("address".into(), json!(address));
            }
        }
        SourceKind::Kubernetes => {
            if let Some(profile) = &request.profile {
                source_config.insert("profile".into(), json!(profile));
            }
            if let Some(address) = &request.address {
                source_config.insert("address".into(), json!(address));
            }
        }
        SourceKind::Azure | SourceKind::Hetzner | SourceKind::DigitalOcean => {
            if let Some(address) = &request.address {
                source_config.insert("address".into(), json!(address));
            }
        }
        SourceKind::Proxmox | SourceKind::Vmware => {
            if let Some(address) = &request.address {
                source_config.insert("endpoint".into(), json!(address));
            }
        }
        SourceKind::Docker => {
            if let Some(path) = &request.path {
                source_config.insert("socket".into(), json!(path));
            }
            if let Some(address) = &request.address {
                source_config.insert("ssh_host".into(), json!(address));
            }
        }
        SourceKind::Team => unreachable!("rejected above"),
    }
    if let Some(user) = &request.user {
        source_config.insert("user".into(), json!(user));
    }
    if let Some(bastion) = &request.bastion {
        source_config.insert("bastion".into(), json!(bastion));
    }
    if let Some(bastion_user) = &request.bastion_user {
        source_config.insert("bastion_user".into(), json!(bastion_user));
    }

    let db = Database::new(config)?;
    if db.source(name)?.is_some() {
        bail!("A source named '{}' already exists.", name);
    }

    let source = Source::new(name.to_string(), kind, Value::Object(source_config));
    db.add_source(&source)?;

    println!("✅ Added source '{}' ({}).", source.name, source.kind);
    println!(
        "Run `bssh source sync {}` to import its hosts.",
        source.name
    );
    Ok(())
}

pub(super) fn ensure_flags_allowed(kind: SourceKind, request: &AddRequest) -> Result<()> {
    let provided = [
        ("path", request.path.is_some()),
        ("inventory", request.inventory.is_some()),
        ("profile", request.profile.is_some()),
        ("region", !request.region.is_empty()),
        ("address", request.address.is_some()),
        ("project", request.project.is_some()),
        ("user", request.user.is_some()),
        ("bastion", request.bastion.is_some()),
        ("bastion-user", request.bastion_user.is_some()),
        (
            "include-offline",
            request.peers == PeerScope::IncludeOffline,
        ),
    ];
    let allowed: &[&str] = match kind {
        SourceKind::Team => &[],
        SourceKind::SshConfig => &["path"],
        SourceKind::Ansible => &["inventory"],
        SourceKind::Tailscale => &["include-offline"],
        SourceKind::Aws => &[
            "profile",
            "region",
            "address",
            "user",
            "bastion",
            "bastion-user",
        ],
        SourceKind::Gcp => &["project", "address", "user", "bastion", "bastion-user"],
        SourceKind::Terraform => &["path", "address", "user", "bastion", "bastion-user"],
        SourceKind::Kubernetes => &["profile", "address", "user", "bastion", "bastion-user"],
        SourceKind::Azure | SourceKind::Hetzner | SourceKind::DigitalOcean => {
            &["address", "user", "bastion", "bastion-user"]
        }
        SourceKind::Proxmox | SourceKind::Vmware => &["address", "user", "bastion", "bastion-user"],
        SourceKind::Docker => &["path", "address", "user", "bastion", "bastion-user"],
    };

    for (flag, present) in provided {
        if present && !allowed.contains(&flag) {
            bail!("--{} is not valid for a {} source", flag, kind);
        }
    }
    Ok(())
}

pub(super) fn list(config: &AppConfig) -> Result<()> {
    let db = Database::new(config)?;
    let sources = db.list_sources()?;
    if sources.is_empty() {
        println!("No inventory sources configured. Add one with `bssh source add`.");
        return Ok(());
    }

    println!("📦 Inventory sources");
    println!(
        "{:<20} {:<12} {:>5} {:>5}  {:<16} ERROR",
        "NAME", "KIND", "HOSTS", "STALE", "LAST SYNC"
    );
    for summary in sources {
        let source = &summary.source;
        let last_sync = source
            .last_sync_at
            .map(format_duration)
            .unwrap_or_else(|| "never".to_string());
        let error = source
            .last_sync_error
            .as_deref()
            .map(|error| {
                if error.chars().count() > 40 {
                    format!("{}…", error.chars().take(40).collect::<String>())
                } else {
                    error.to_string()
                }
            })
            .unwrap_or_default();
        println!(
            "{:<20} {:<12} {:>5} {:>5}  {:<16} {}",
            source.name, source.kind, summary.hosts, summary.stale, last_sync, error
        );
    }
    Ok(())
}

pub(super) fn sync_sources(db: &Database, config: &AppConfig, request: SyncRequest) -> Result<()> {
    let keep_going = matches!(&request.selection, Selection::All);
    let sources: Vec<Source> = match request.selection {
        Selection::Named(name) => match db.source(&name)? {
            Some(source) => vec![source],
            None => bail!("Source '{}' not found.", name),
        },
        Selection::All => db
            .list_sources()?
            .into_iter()
            .map(|summary| summary.source)
            .collect(),
    };

    if sources.is_empty() {
        println!("No inventory sources configured. Add one with `bssh source add`.");
        return Ok(());
    }

    let mut failures = Vec::new();
    for source in sources {
        println!("Syncing '{}' ({}):", source.name, source.kind);
        let discovered = match provider_for(source.kind).fetch(&source) {
            Ok(hosts) => hosts,
            Err(error) => {
                let message = format!("{:#}", error);
                db.record_sync_result(source.id, Utc::now(), Some(&message))?;
                eprintln!("❌ Failed to sync '{}': {}", source.name, message);
                if keep_going {
                    failures.push(source.name.clone());
                    continue;
                }
                return Err(error);
            }
        };

        let existing = db.connections_for_source(source.id)?;
        // Names only, from SQL: no full load of every connection with tags and aliases.
        let taken_names: HashSet<String> = db.connection_names_not_in_source(source.id)?;

        let plan = sync::plan(&discovered, &existing, &taken_names, &source);
        print_plan(&plan);

        match request.mode {
            SyncMode::Preview => {
                let report = plan.report(true);
                print_summary(&report);
                println!("Dry run: no changes written.");
            }
            SyncMode::Apply { prune_after } => {
                let report = sync::apply(db, config, &source, plan, prune_after)?;
                print_summary(&report);
            }
        }
    }

    if !failures.is_empty() {
        bail!(
            "{} source(s) failed to sync: {}",
            failures.len(),
            failures.join(", ")
        );
    }
    Ok(())
}

fn print_plan(plan: &sync::SyncPlan) {
    for host in &plan.add {
        println!("+ added {} ({})", host.name, host.host);
    }
    for (connection, host) in &plan.update {
        if connection.host != host.host {
            println!(
                "~ updated {} (host {} → {})",
                connection.name, connection.host, host.host
            );
        } else {
            println!("~ updated {}", connection.name);
        }
    }
    for connection in &plan.mark_stale {
        println!("- stale {}", connection.name);
    }
    for connection in &plan.unstale {
        println!("↺ back {}", connection.name);
    }
    for (from, to) in &plan.renamed {
        println!("renamed: {} → {}", from, to);
    }
    for (name, reason) in &plan.invalid {
        eprintln!("skipped {} (invalid): {}", name, reason);
    }
    for duplicate in &plan.duplicates {
        eprintln!("duplicate external id ignored: {}", duplicate);
    }
    println!("skipped (invalid): {}", plan.invalid.len());
}

fn print_summary(report: &sync::SyncReport) {
    let pruned = if report.pruned > 0 {
        format!(", pruned {}", report.pruned)
    } else {
        String::new()
    };
    println!(
        "Added {}, updated {}, marked {} stale, restored {}{}.",
        report.added, report.updated, report.stale, report.unstaled, pruned
    );
}

pub(super) fn remove(config: &AppConfig, request: RemoveRequest) -> Result<()> {
    let db = Database::new(config)?;
    let source = db
        .source(&request.name)?
        .ok_or_else(|| anyhow!("Source '{}' not found.", request.name))?;

    let hosts = db.connections_for_source(source.id)?.len();
    println!(
        "\n⚠️  WARNING: Remove source '{}' ({}), {} host connection(s) will be {}.",
        source.name,
        source.kind,
        hosts,
        if request.hosts == Hosts::Delete {
            "deleted"
        } else {
            "detached"
        }
    );

    if request.confirmation == Confirmation::Ask
        && !confirm(&format!("Remove source '{}'?", source.name), false)?
    {
        println!("❌ Removal cancelled.");
        return Ok(());
    }

    db.remove_source(source.id, request.hosts == Hosts::Delete)?;
    println!("✅ Source '{}' removed.", source.name);
    Ok(())
}
