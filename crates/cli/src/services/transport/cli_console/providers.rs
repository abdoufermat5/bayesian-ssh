//! Hypervisor credential and configuration resolution for console sessions.

use crate::database::Database;
use crate::models::{Connection, Source, SourceKind};
use crate::services::inventory::proxmox::ProxmoxConfig;
use crate::services::inventory::secrets::SourceSecretStore;
use crate::services::inventory::vmware::VmwareConfig;
use anyhow::{Result, anyhow};

pub(super) fn resolve_proxmox_config(db: &Database, conn: &Connection) -> Result<ProxmoxConfig> {
    if let Some(source) = find_source_for_kind(db, conn, SourceKind::Proxmox)? {
        let resolved = hydrate_source_secrets(&source, &["token_secret", "password"])?;
        return ProxmoxConfig::from_source(&resolved);
    }

    proxmox_config_from_env().ok_or_else(|| {
        anyhow!(
            "no Proxmox inventory source found for '{}' and PVE_ENDPOINT/credentials are not set in environment",
            conn.name
        )
    })
}

pub(super) fn resolve_vmware_config(db: &Database, conn: &Connection) -> Result<VmwareConfig> {
    if let Some(source) = find_source_for_kind(db, conn, SourceKind::Vmware)? {
        let resolved = hydrate_source_secrets(&source, &["password"])?;
        return VmwareConfig::from_source(&resolved);
    }

    vmware_config_from_env().ok_or_else(|| {
        anyhow!(
            "no VMware inventory source found for '{}' and VSPHERE_ENDPOINT/credentials are not set in environment",
            conn.name
        )
    })
}

fn find_source_for_kind(
    db: &Database,
    conn: &Connection,
    kind: SourceKind,
) -> Result<Option<Source>> {
    if let Some(source_id) = conn.source_id
        && let Some(source) = db.source(&source_id.to_string())?
        && source.kind == kind
    {
        return Ok(Some(source));
    }

    Ok(db
        .list_sources()?
        .into_iter()
        .map(|s| s.source)
        .find(|s| s.kind == kind))
}

fn hydrate_source_secrets(source: &Source, fields: &[&str]) -> Result<Source> {
    let store = SourceSecretStore::new();
    let mut cloned = source.clone();
    if let Some(obj) = cloned.config.as_object_mut() {
        for &field in fields {
            if let Some(secret) = store.resolve_config_secret(source.id, &source.config, field)? {
                obj.insert(
                    field.to_string(),
                    serde_json::Value::String(secret.to_string()),
                );
            }
        }
    }
    Ok(cloned)
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn env_bool(name: &str) -> bool {
    non_empty_env(name)
        .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

fn proxmox_config_from_env() -> Option<ProxmoxConfig> {
    ProxmoxConfig::from_env().ok()
}

fn vmware_config_from_env() -> Option<VmwareConfig> {
    let endpoint = non_empty_env("VSPHERE_ENDPOINT")?;
    let username = non_empty_env("VSPHERE_USERNAME").or_else(|| non_empty_env("VSPHERE_USER"))?;
    let password = non_empty_env("VSPHERE_PASSWORD")?;
    let insecure_tls = env_bool("VSPHERE_INSECURE_TLS");
    let tls_policy = if insecure_tls {
        crate::services::inventory::tls::TlsPolicy::Insecure
    } else {
        crate::services::inventory::tls::TlsPolicy::Verify
    };

    Some(VmwareConfig {
        endpoint: endpoint.trim_end_matches('/').to_string(),
        username,
        password,
        insecure_tls,
        tls_policy,
        include_powered_off: env_bool("VSPHERE_INCLUDE_POWERED_OFF"),
        default_user: non_empty_env("VSPHERE_DEFAULT_USER"),
        preferred_cidr: None,
        preferred_interface: None,
        jump_via_hypervisor: false,
    })
}
