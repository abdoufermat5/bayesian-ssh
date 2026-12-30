use super::super::{Selection, SyncMode, SyncRequest};
use super::crud::migrate_source_secrets_if_needed;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{DiscoveredHost, Source};
use crate::services::inventory::{provider_for, sync};
use crate::ui::{Glyph, Style};
use anyhow::{Result, bail};
use chrono::Utc;
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_CONCURRENT_SOURCES: usize = 8;

pub(in crate::cli::commands::source) fn sync_sources(
    db: &Database,
    config: &AppConfig,
    request: SyncRequest,
) -> Result<()> {
    let keep_going = matches!(&request.selection, Selection::All);
    let mut sources: Vec<Source> = match request.selection {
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

    for source in &mut sources {
        if let Err(error) = migrate_source_secrets_if_needed(db, source) {
            tracing::warn!(
                source = %source.name,
                error = %error,
                "failed to migrate plaintext source secrets before sync"
            );
        }
    }

    let fetched = fetch_sources_concurrently(&sources);
    let err_style = Style::stderr();
    let mut failures = Vec::new();
    for (source, fetch_result) in sources.into_iter().zip(fetched) {
        println!("Syncing '{}' ({}):", source.name, source.kind);
        let discovered = match fetch_result {
            Ok(hosts) => hosts,
            Err(error) => {
                let message = format!("{:#}", error);
                db.record_sync_result(source.id, Utc::now(), Some(&message))?;
                eprintln!(
                    "{} Failed to sync '{}': {}",
                    err_style.mark(Glyph::Bad),
                    source.name,
                    message
                );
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

fn fetch_sources_concurrently(sources: &[Source]) -> Vec<Result<Vec<DiscoveredHost>>> {
    if sources.len() <= 1 {
        return sources
            .iter()
            .map(|source| provider_for(source.kind).fetch(source))
            .collect();
    }

    let next_idx = AtomicUsize::new(0);
    let results: Mutex<Vec<(usize, Result<Vec<DiscoveredHost>>)>> =
        Mutex::new(Vec::with_capacity(sources.len()));
    let workers = sources.len().min(MAX_CONCURRENT_SOURCES);

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    if idx >= sources.len() {
                        break;
                    }
                    let res = provider_for(sources[idx].kind).fetch(&sources[idx]);
                    if let Ok(mut guard) = results.lock() {
                        guard.push((idx, res));
                    }
                }
            });
        }
    });

    let mut collected = results.into_inner().unwrap_or_default();
    collected.sort_by_key(|(idx, _)| *idx);
    collected.into_iter().map(|(_, res)| res).collect()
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
