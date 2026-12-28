use super::super::{Selection, SyncMode, SyncRequest};
use super::crud::migrate_source_secrets_if_needed;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::Source;
use crate::services::inventory::{provider_for, sync};
use anyhow::{Result, bail};
use chrono::Utc;
use std::collections::HashSet;

pub(in crate::cli::commands::source) fn sync_sources(
    db: &Database,
    config: &AppConfig,
    request: SyncRequest,
) -> Result<()> {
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
    for mut source in sources {
        if let Err(error) = migrate_source_secrets_if_needed(db, &mut source) {
            tracing::warn!(
                source = %source.name,
                error = %error,
                "failed to migrate plaintext source secrets before sync"
            );
        }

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
