use super::super::{Selection, SyncMode, SyncRequest};
use super::crud::migrate_source_secrets_if_needed;
use super::sync::sync_sources;
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::Source;
use crate::services::inventory::discover::{self, DetectedSource, SourceTestResult};
use crate::services::inventory::provider_for;
use crate::services::inventory::secrets::SourceSecretStore;
use crate::services::inventory::tls::TlsPolicy;
use anyhow::{Result, anyhow, bail};

pub(in crate::cli::commands::source) fn discover(
    enable: Option<&str>,
    config: &AppConfig,
) -> Result<()> {
    let db = Database::new(config)?;
    let existing: Vec<Source> = db.list_sources()?.into_iter().map(|s| s.source).collect();
    let detected = discover::discover_local_sources(&existing);

    if detected.is_empty() {
        println!("No local inventory sources detected.");
        return Ok(());
    }

    println!("🔎 Detected local inventory sources (offline scan)");
    println!(
        "{:<22} {:<12} {:<6} {:<12} SUMMARY",
        "NAME", "KIND", "CLI", "STATUS"
    );
    for item in &detected {
        let cli = if item.cli_available { "ok" } else { "miss" };
        let status = if item.already_configured {
            "configured"
        } else {
            "available"
        };
        println!(
            "{:<22} {:<12} {:<6} {:<12} {}",
            item.suggested_name, item.kind, cli, status, item.summary
        );
    }

    let Some(target) = enable.map(str::trim).filter(|s| !s.is_empty()) else {
        println!("\nEnable one with `bssh source discover --enable <name>` (or `--enable all`).");
        return Ok(());
    };

    let selected: Vec<&DetectedSource> = if target.eq_ignore_ascii_case("all") {
        detected
            .iter()
            .filter(|d| !d.already_configured && d.cli_available)
            .collect()
    } else {
        let matched: Vec<&DetectedSource> = detected
            .iter()
            .filter(|d| {
                d.suggested_name.eq_ignore_ascii_case(target)
                    || d.kind.as_str().eq_ignore_ascii_case(target)
            })
            .collect();
        if matched.is_empty() {
            bail!(
                "No detected source matched '{}'. Run `bssh source discover` to list available names.",
                target
            );
        }
        matched
    };

    if selected.is_empty() {
        println!("\nAll available detected sources are already configured.");
        return Ok(());
    }

    let enable_all = target.eq_ignore_ascii_case("all");
    let secret_store = SourceSecretStore::new();
    let mut failures = Vec::new();
    for item in selected {
        if db.source(&item.suggested_name)?.is_some() {
            println!("Skipping '{}': already configured.", item.suggested_name);
            continue;
        }
        let mut source = Source::new(item.suggested_name.clone(), item.kind, item.config.clone());
        let secret_fields = discover::secret_fields_for(item.kind);
        if !secret_fields.is_empty() {
            secret_store.store_and_redact_config(source.id, &mut source.config, &secret_fields)?;
        }
        db.add_source(&source)?;
        println!(
            "\n✅ Added detected source '{}' ({}).",
            source.name, source.kind
        );
        if let Err(err) = sync_sources(
            &db,
            config,
            SyncRequest {
                selection: Selection::Named(source.name.clone()),
                mode: SyncMode::Apply { prune_after: None },
            },
        ) {
            if enable_all {
                failures.push(format!("{}: {err:#}", source.name));
            } else {
                return Err(err);
            }
        }
    }

    if !failures.is_empty() {
        bail!(
            "{} enabled source(s) failed initial sync:\n  {}",
            failures.len(),
            failures.join("\n  ")
        );
    }
    Ok(())
}

pub(in crate::cli::commands::source) fn test_source(name: &str, config: &AppConfig) -> Result<()> {
    let db = Database::new(config)?;
    let mut source = db
        .source(name)?
        .ok_or_else(|| anyhow!("Source '{}' not found.", name))?;
    migrate_source_secrets_if_needed(&db, &mut source)?;

    let result = provider_for(source.kind).test_connection(&source)?;
    let icon = if result.ok { "✅" } else { "❌" };
    println!(
        "{icon} {} ({}): {}",
        source.name, source.kind, result.summary
    );
    if let Some(cluster) = &result.cluster_name {
        println!("  Cluster: {cluster}");
    }
    println!(
        "  Hosts: {} (nodes: {}, guests: {})",
        result.host_count, result.node_count, result.guest_count
    );
    for warning in &result.warnings {
        println!("  ⚠️  {warning}");
    }
    print_trust_hint(&source.name, &result);

    if !result.ok {
        bail!("Connection test failed for source '{}'.", source.name);
    }
    Ok(())
}

pub(super) fn print_trust_hint(source_name: &str, result: &SourceTestResult) {
    if let Some(fp) = &result.untrusted_cert_fingerprint {
        let display = TlsPolicy::format_fingerprint(fp);
        println!("  Untrusted TLS certificate SHA-256: {display}");
        println!(
            "  To trust and pin it, run:\n    bssh source edit {source_name} --tls-mode pin --cert-fingerprint {display}"
        );
    }
}
