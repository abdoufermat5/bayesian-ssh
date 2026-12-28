use super::super::{
    AddRequest, Confirmation, EditRequest, Hosts, RemoveRequest, Selection, SyncMode, SyncRequest,
};
use super::config::{build_source_config, ensure_flags_allowed, validate_tls_config};
use super::discover::print_trust_hint;
use super::sync::sync_sources;
use crate::cli::utils::{confirm, format_duration};
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Source, SourceKind};
use crate::services::inventory::secrets::SourceSecretStore;
use crate::services::inventory::tls::TlsPolicy;
use crate::services::inventory::{discover, provider_for};
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::io::IsTerminal;

pub(in crate::cli::commands::source) fn add(
    mut request: AddRequest,
    config: &AppConfig,
) -> Result<()> {
    let name = request.name.trim().to_string();
    if name.is_empty() {
        bail!("Source name cannot be empty.");
    }
    let kind: SourceKind = request.kind.parse().map_err(anyhow::Error::msg)?;
    if kind == SourceKind::Team {
        bail!("team sources are created by `bssh teams create` or `bssh teams join`");
    }

    ensure_flags_allowed(kind, &request)?;
    maybe_prompt_secrets(kind, &mut request)?;

    let mut source_config = build_source_config(kind, &request)?;
    validate_tls_config(&source_config)?;

    let db = Database::new(config)?;
    if db.source(&name)?.is_some() {
        bail!("A source named '{}' already exists.", name);
    }

    let mut source = Source::new(
        name.clone(),
        kind,
        Value::Object(std::mem::take(&mut source_config)),
    );
    let secret_fields = discover::secret_fields_for(kind);
    if !secret_fields.is_empty() {
        SourceSecretStore::new().store_and_redact_config(
            source.id,
            &mut source.config,
            &secret_fields,
        )?;
    }

    db.add_source(&source)?;
    println!("✅ Added source '{}' ({}).", source.name, source.kind);

    if request.no_sync {
        println!(
            "Run `bssh source sync {}` to import its hosts.",
            source.name
        );
        return Ok(());
    }

    if let Err(err) = sync_sources(
        &db,
        config,
        SyncRequest {
            selection: Selection::Named(source.name.clone()),
            mode: SyncMode::Apply { prune_after: None },
        },
    ) {
        eprintln!(
            "⚠️  Source '{}' was saved, but initial sync failed.",
            source.name
        );
        if matches!(kind, SourceKind::Proxmox | SourceKind::Vmware)
            && let Ok(test_res) = provider_for(kind).test_connection(&source)
        {
            print_trust_hint(&source.name, &test_res);
        }
        eprintln!(
            "Fix the issue and run `bssh source test {}` or `bssh source sync {}`.",
            source.name, source.name
        );
        return Err(err);
    }

    Ok(())
}

fn maybe_prompt_secrets(kind: SourceKind, request: &mut AddRequest) -> Result<()> {
    if !std::io::stdin().is_terminal() {
        return Ok(());
    }
    match kind {
        SourceKind::Proxmox => {
            let wants_password_auth = request.username.is_some()
                && request.token_id.is_none()
                && request.token_secret.is_none();
            if wants_password_auth && request.password.is_none() {
                let entered = rpassword::prompt_password("Proxmox password (Enter to skip): ")?;
                if !entered.is_empty() {
                    request.password = Some(entered);
                }
            } else if !wants_password_auth
                && request.token_secret.is_none()
                && request.password.is_none()
            {
                let entered =
                    rpassword::prompt_password("Proxmox API token secret (Enter to skip): ")?;
                if !entered.is_empty() {
                    request.token_secret = Some(entered);
                }
            }
        }
        SourceKind::Vmware => {
            if request.password.is_none() {
                let entered = rpassword::prompt_password("VMware password (Enter to skip): ")?;
                if !entered.is_empty() {
                    request.password = Some(entered);
                }
            }
        }
        SourceKind::Hetzner => {
            if request.api_token.is_none() {
                let entered = rpassword::prompt_password(
                    "Hetzner Cloud API token (Enter to skip / use hcloud CLI): ",
                )?;
                if !entered.is_empty() {
                    request.api_token = Some(entered);
                }
            }
        }
        SourceKind::DigitalOcean if request.api_token.is_none() => {
            let entered = rpassword::prompt_password(
                "DigitalOcean API token (Enter to skip / use doctl CLI): ",
            )?;
            if !entered.is_empty() {
                request.api_token = Some(entered);
            }
        }
        _ => {}
    }
    Ok(())
}

pub(in crate::cli::commands::source) fn list(config: &AppConfig) -> Result<()> {
    let db = Database::new(config)?;
    let sources = db.list_sources()?;
    if sources.is_empty() {
        println!("No inventory sources configured. Add one with `bssh source add`.");
        return Ok(());
    }
    let host_counts = db.list_source_host_counts()?;

    println!("📦 Inventory sources");
    println!(
        "{:<20} {:<12} {:>5} {:>5}  {:<16} ERROR",
        "NAME", "KIND", "HOSTS", "STALE", "LAST SYNC"
    );
    for summary in sources {
        let source = &summary.source;
        let (hosts, stale) = host_counts
            .get(&source.id)
            .copied()
            .unwrap_or((summary.hosts, summary.stale));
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
            source.name, source.kind, hosts, stale, last_sync, error
        );
    }
    Ok(())
}

pub(in crate::cli::commands::source) fn edit(
    request: EditRequest,
    config: &AppConfig,
) -> Result<()> {
    let db = Database::new(config)?;
    let mut source = db
        .source(&request.name)?
        .ok_or_else(|| anyhow!("Source '{}' not found.", request.name))?;
    if source.kind == SourceKind::Team {
        bail!("team sources are managed with `bssh teams`");
    }

    migrate_source_secrets_if_needed(&db, &mut source)?;

    let mut cfg = source.config.as_object().cloned().unwrap_or_default();
    let mut changed = false;

    macro_rules! set_str {
        ($field:expr, $key:expr) => {
            if let Some(val) = $field {
                cfg.insert($key.to_string(), json!(val));
                changed = true;
            }
        };
    }

    set_str!(&request.endpoint, "endpoint");
    set_str!(&request.token_id, "token_id");
    set_str!(&request.token_secret, "token_secret");
    set_str!(&request.api_token, "api_token");
    set_str!(&request.username, "username");
    set_str!(&request.password, "password");
    set_str!(&request.ca_cert, "ca_cert");
    set_str!(&request.user, "user");
    set_str!(&request.bastion, "bastion");
    set_str!(&request.bastion_user, "bastion_user");
    set_str!(&request.preferred_cidr, "preferred_cidr");
    set_str!(&request.node_filter, "node_filter");

    if let Some(mode) = &request.tls_mode {
        cfg.insert("tls_mode".into(), json!(mode));
        if mode != "insecure" {
            cfg.remove("insecure_tls");
        }
        changed = true;
    }
    if let Some(fp) = &request.cert_fingerprint {
        let normalized = TlsPolicy::normalize_fingerprint(fp)?;
        cfg.insert("cert_fingerprint".into(), json!(normalized));
        changed = true;
    }
    if let Some(jump) = request.jump_via_hypervisor {
        cfg.insert("jump_via_hypervisor".into(), json!(jump));
        changed = true;
    }
    if let Some(secs) = request.refresh_interval {
        cfg.insert("refresh_interval_secs".into(), json!(secs));
        changed = true;
    }

    if !changed {
        println!("No changes specified for source '{}'.", source.name);
        return Ok(());
    }

    validate_tls_config(&cfg)?;

    let mut next_config = Value::Object(cfg);
    let secret_fields = discover::secret_fields_for(source.kind);
    if !secret_fields.is_empty() {
        SourceSecretStore::new().store_and_redact_config(
            source.id,
            &mut next_config,
            &secret_fields,
        )?;
    }

    db.update_source(source.id, &source.name, &next_config)?;
    println!("✅ Updated source '{}' ({}).", source.name, source.kind);
    Ok(())
}

pub(super) fn migrate_source_secrets_if_needed(db: &Database, source: &mut Source) -> Result<()> {
    let store = SourceSecretStore::new();
    if let Some(sanitized) = store.migrate_plaintext_secrets(source.id, &source.config)? {
        db.update_source(source.id, &source.name, &sanitized)?;
        source.config = sanitized;
        tracing::info!(
            source = %source.name,
            "migrated plaintext source secret(s) to secret store"
        );
    }
    Ok(())
}

pub(in crate::cli::commands::source) fn remove(
    config: &AppConfig,
    request: RemoveRequest,
) -> Result<()> {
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
    if let Err(err) = SourceSecretStore::new().delete_source(source.id) {
        tracing::warn!(
            source = %source.name,
            error = %err,
            "failed to delete stored secrets for removed source"
        );
    }
    println!("✅ Source '{}' removed.", source.name);
    Ok(())
}
