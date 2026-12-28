use super::super::{AddRequest, PeerScope};
use crate::models::SourceKind;
use crate::services::inventory::tls::TlsPolicy;
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, json};

pub(in crate::cli::commands::source) fn build_source_config(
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

pub(super) fn validate_tls_config(cfg: &Map<String, Value>) -> Result<()> {
    if cfg.contains_key("tls_mode")
        || cfg.contains_key("ca_cert")
        || cfg.contains_key("cert_fingerprint")
        || cfg.contains_key("insecure_tls")
    {
        let _ = TlsPolicy::from_config(&Value::Object(cfg.clone()))?;
    }
    Ok(())
}

pub(in crate::cli::commands::source) fn ensure_flags_allowed(
    kind: SourceKind,
    request: &AddRequest,
) -> Result<()> {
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
