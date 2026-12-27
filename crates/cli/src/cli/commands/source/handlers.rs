//! Subcommand handlers for `bssh source`.

use super::{
    AddRequest, Confirmation, EditRequest, Hosts, PeerScope, RemoveRequest, Selection, SyncMode,
    SyncRequest,
};
use crate::cli::utils::{confirm, format_duration};
use crate::config::AppConfig;
use crate::database::Database;
use crate::models::{Source, SourceKind};
use crate::services::inventory::discover::{self, DetectedSource, SourceTestResult};
use crate::services::inventory::secrets::SourceSecretStore;
use crate::services::inventory::tls::TlsPolicy;
use crate::services::inventory::{provider_for, sync};
use anyhow::{Result, anyhow, bail};
use chrono::Utc;
use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::io::IsTerminal;

pub(super) fn add(mut request: AddRequest, config: &AppConfig) -> Result<()> {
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

pub(super) fn build_source_config(
    kind: SourceKind,
    request: &AddRequest,
) -> Result<Map<String, Value>> {
    let mut cfg = Map::new();
    match kind {
        SourceKind::SshConfig => {
            if let Some(path) = &request.path {
                cfg.insert("path".into(), json!(path));
            }
        }
        SourceKind::Ansible => {
            let inventory = request
                .inventory
                .as_ref()
                .ok_or_else(|| anyhow!("--inventory is required for an ansible source"))?;
            cfg.insert("inventory".into(), json!(inventory));
        }
        SourceKind::Tailscale => {
            if request.peers == PeerScope::IncludeOffline {
                cfg.insert("include_offline".into(), json!(true));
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
                cfg.insert("profile".into(), json!(profile));
            }
            cfg.insert("regions".into(), json!(request.region));
            cfg.insert("address".into(), json!(address));
            if request.enable_ssm {
                cfg.insert("enable_ssm_console".into(), json!(true));
            }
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
            cfg.insert("project".into(), json!(project));
            cfg.insert("address".into(), json!(address));
            if request.enable_iap {
                cfg.insert("enable_iap".into(), json!(true));
            }
        }
        SourceKind::Terraform => {
            if let Some(path) = &request.path {
                cfg.insert("path".into(), json!(path));
            }
            if let Some(address) = &request.address {
                cfg.insert("address".into(), json!(address));
            }
        }
        SourceKind::Kubernetes => {
            if let Some(profile) = &request.profile {
                cfg.insert("profile".into(), json!(profile));
            }
            if let Some(address) = &request.address {
                cfg.insert("address".into(), json!(address));
            }
            if let Some(mode) = &request.k8s_mode {
                cfg.insert("mode".into(), json!(mode));
            }
            if let Some(ns) = &request.namespace {
                cfg.insert("namespace".into(), json!(ns));
            }
            if let Some(sel) = &request.label_selector {
                cfg.insert("label_selector".into(), json!(sel));
            }
        }
        SourceKind::Azure => {
            if let Some(address) = &request.address {
                cfg.insert("address".into(), json!(address));
            }
            if let Some(sub) = &request.subscription {
                cfg.insert("subscription".into(), json!(sub));
            }
            if let Some(rg) = &request.resource_group {
                cfg.insert("resource_group".into(), json!(rg));
            }
        }
        SourceKind::Hetzner | SourceKind::DigitalOcean => {
            if let Some(address) = &request.address {
                cfg.insert("address".into(), json!(address));
            }
            if let Some(token) = &request.api_token {
                cfg.insert("api_token".into(), json!(token));
            }
        }
        SourceKind::Proxmox => {
            if let Some(ep) = request.endpoint.as_ref().or(request.address.as_ref()) {
                cfg.insert("endpoint".into(), json!(ep));
            }
            if let Some(id) = &request.token_id {
                cfg.insert("token_id".into(), json!(id));
                cfg.insert("auth_mode".into(), json!("token"));
            }
            if let Some(secret) = &request.token_secret {
                cfg.insert("token_secret".into(), json!(secret));
            }
            if let Some(u) = &request.username {
                cfg.insert("username".into(), json!(u));
                if request.token_id.is_none() {
                    cfg.insert("auth_mode".into(), json!("password"));
                }
            }
            if let Some(p) = &request.password {
                cfg.insert("password".into(), json!(p));
            }
            if let Some(node) = &request.node_filter {
                cfg.insert("node_filter".into(), json!(node));
            }
            if request.include_stopped {
                cfg.insert("include_stopped".into(), json!(true));
            }
            insert_hypervisor_common_fields(&mut cfg, request)?;
        }
        SourceKind::Vmware => {
            if let Some(ep) = request.endpoint.as_ref().or(request.address.as_ref()) {
                cfg.insert("endpoint".into(), json!(ep));
            }
            if let Some(u) = &request.username {
                cfg.insert("username".into(), json!(u));
            }
            if let Some(p) = &request.password {
                cfg.insert("password".into(), json!(p));
            }
            if request.include_stopped {
                cfg.insert("include_powered_off".into(), json!(true));
            }
            insert_hypervisor_common_fields(&mut cfg, request)?;
        }
        SourceKind::Docker => {
            if let Some(path) = &request.path {
                cfg.insert("socket".into(), json!(path));
            }
            if let Some(address) = &request.address {
                cfg.insert("ssh_host".into(), json!(address));
            }
            if request.include_stopped {
                cfg.insert("include_stopped".into(), json!(true));
            }
        }
        SourceKind::Team => unreachable!("rejected above"),
    }

    if let Some(user) = &request.user {
        cfg.insert("user".into(), json!(user));
    }
    if let Some(bastion) = &request.bastion {
        cfg.insert("bastion".into(), json!(bastion));
    }
    if let Some(bastion_user) = &request.bastion_user {
        cfg.insert("bastion_user".into(), json!(bastion_user));
    }
    if let Some(secs) = request.refresh_interval {
        cfg.insert("refresh_interval_secs".into(), json!(secs));
    }

    Ok(cfg)
}

fn insert_hypervisor_common_fields(
    cfg: &mut Map<String, Value>,
    request: &AddRequest,
) -> Result<()> {
    if let Some(mode) = &request.tls_mode {
        cfg.insert("tls_mode".into(), json!(mode));
    }
    if request.insecure_tls {
        cfg.insert("insecure_tls".into(), json!(true));
        cfg.entry("tls_mode".to_string())
            .or_insert_with(|| json!("insecure"));
    }
    if let Some(ca) = &request.ca_cert {
        cfg.insert("ca_cert".into(), json!(ca));
    }
    if let Some(fp) = &request.cert_fingerprint {
        let normalized = TlsPolicy::normalize_fingerprint(fp)?;
        cfg.insert("cert_fingerprint".into(), json!(normalized));
    }
    if let Some(cidr) = &request.preferred_cidr {
        cfg.insert("preferred_cidr".into(), json!(cidr));
    }
    if let Some(iface) = &request.preferred_interface {
        cfg.insert("preferred_interface".into(), json!(iface));
    }
    if request.jump_via_hypervisor {
        cfg.insert("jump_via_hypervisor".into(), json!(true));
    }
    Ok(())
}

fn validate_tls_config(cfg: &Map<String, Value>) -> Result<()> {
    if cfg.contains_key("tls_mode")
        || cfg.contains_key("ca_cert")
        || cfg.contains_key("cert_fingerprint")
        || cfg.contains_key("insecure_tls")
    {
        let _ = TlsPolicy::from_config(&Value::Object(cfg.clone()))?;
    }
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
        ("endpoint", request.endpoint.is_some()),
        ("token-id", request.token_id.is_some()),
        ("token-secret", request.token_secret.is_some()),
        ("api-token", request.api_token.is_some()),
        ("username", request.username.is_some()),
        ("password", request.password.is_some()),
        ("tls-mode", request.tls_mode.is_some()),
        ("ca-cert", request.ca_cert.is_some()),
        ("cert-fingerprint", request.cert_fingerprint.is_some()),
        ("insecure-tls", request.insecure_tls),
        ("node-filter", request.node_filter.is_some()),
        ("include-stopped", request.include_stopped),
        ("preferred-cidr", request.preferred_cidr.is_some()),
        ("preferred-interface", request.preferred_interface.is_some()),
        ("jump-via-hypervisor", request.jump_via_hypervisor),
        ("k8s-mode", request.k8s_mode.is_some()),
        ("namespace", request.namespace.is_some()),
        ("label-selector", request.label_selector.is_some()),
        ("subscription", request.subscription.is_some()),
        ("resource-group", request.resource_group.is_some()),
        ("enable-ssm", request.enable_ssm),
        ("enable-iap", request.enable_iap),
        ("refresh-interval", request.refresh_interval.is_some()),
    ];
    let allowed: &[&str] = match kind {
        SourceKind::Team => &[],
        SourceKind::SshConfig => &[
            "path",
            "user",
            "bastion",
            "bastion-user",
            "refresh-interval",
        ],
        SourceKind::Ansible => &[
            "inventory",
            "user",
            "bastion",
            "bastion-user",
            "refresh-interval",
        ],
        SourceKind::Tailscale => &[
            "include-offline",
            "user",
            "bastion",
            "bastion-user",
            "refresh-interval",
        ],
        SourceKind::Aws => &[
            "profile",
            "region",
            "address",
            "user",
            "bastion",
            "bastion-user",
            "enable-ssm",
            "refresh-interval",
        ],
        SourceKind::Gcp => &[
            "project",
            "address",
            "user",
            "bastion",
            "bastion-user",
            "enable-iap",
            "refresh-interval",
        ],
        SourceKind::Terraform => &[
            "path",
            "address",
            "user",
            "bastion",
            "bastion-user",
            "refresh-interval",
        ],
        SourceKind::Kubernetes => &[
            "profile",
            "address",
            "user",
            "bastion",
            "bastion-user",
            "k8s-mode",
            "namespace",
            "label-selector",
            "refresh-interval",
        ],
        SourceKind::Azure => &[
            "address",
            "user",
            "bastion",
            "bastion-user",
            "subscription",
            "resource-group",
            "refresh-interval",
        ],
        SourceKind::Hetzner | SourceKind::DigitalOcean => &[
            "address",
            "user",
            "bastion",
            "bastion-user",
            "api-token",
            "refresh-interval",
        ],
        SourceKind::Proxmox => &[
            "address",
            "endpoint",
            "user",
            "bastion",
            "bastion-user",
            "token-id",
            "token-secret",
            "username",
            "password",
            "tls-mode",
            "ca-cert",
            "cert-fingerprint",
            "insecure-tls",
            "node-filter",
            "include-stopped",
            "preferred-cidr",
            "preferred-interface",
            "jump-via-hypervisor",
            "refresh-interval",
        ],
        SourceKind::Vmware => &[
            "address",
            "endpoint",
            "user",
            "bastion",
            "bastion-user",
            "username",
            "password",
            "tls-mode",
            "ca-cert",
            "cert-fingerprint",
            "insecure-tls",
            "include-stopped",
            "preferred-cidr",
            "preferred-interface",
            "jump-via-hypervisor",
            "refresh-interval",
        ],
        SourceKind::Docker => &[
            "path",
            "address",
            "user",
            "bastion",
            "bastion-user",
            "include-stopped",
            "refresh-interval",
        ],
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

pub(super) fn discover(enable: Option<&str>, config: &AppConfig) -> Result<()> {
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

pub(super) fn test_source(name: &str, config: &AppConfig) -> Result<()> {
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

fn print_trust_hint(source_name: &str, result: &SourceTestResult) {
    if let Some(fp) = &result.untrusted_cert_fingerprint {
        let display = TlsPolicy::format_fingerprint(fp);
        println!("  Untrusted TLS certificate SHA-256: {display}");
        println!(
            "  To trust and pin it, run:\n    bssh source edit {source_name} --tls-mode pin --cert-fingerprint {display}"
        );
    }
}

pub(super) fn edit(request: EditRequest, config: &AppConfig) -> Result<()> {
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

fn migrate_source_secrets_if_needed(db: &Database, source: &mut Source) -> Result<()> {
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
