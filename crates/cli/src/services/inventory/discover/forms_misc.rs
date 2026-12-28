use super::provider_form_spec;
use super::types::{
    ProviderCategory, ProviderFieldKind, ProviderFormSpec, common_ssh_advanced_fields,
    default_user_field, field, parse_bool, refresh_interval_field, select_field,
};
use crate::models::SourceKind;
use serde_json::{Map, Value};
use std::collections::HashMap;

pub(super) fn docker_spec() -> ProviderFormSpec {
    let fields = vec![
        field(
            "socket",
            "Socket Path / URI",
            "unix:///var/run/docker.sock",
            "Optional socket or DOCKER_HOST URI (auto-detects Docker and Podman).",
            ProviderFieldKind::Text,
        ),
        field(
            "ssh_host",
            "Remote SSH Host",
            "",
            "Optional remote Docker host reachable over SSH.",
            ProviderFieldKind::Text,
        ),
        field(
            "include_stopped",
            "Include Stopped Containers",
            "",
            "Include exited/stopped containers during sync.",
            ProviderFieldKind::Bool,
        )
        .default_value("false"),
        default_user_field(),
        refresh_interval_field(),
    ];

    ProviderFormSpec {
        kind: SourceKind::Docker,
        display_name: "Docker / Podman".into(),
        short_badge: "DKR".into(),
        category: ProviderCategory::ContainerOverlay,
        description: "Local or remote containers via Docker or Podman API socket.".into(),
        requires_cli: None,
        supports_tls: false,
        supports_jump_via_hypervisor: false,
        fields,
    }
}

pub(super) fn tailscale_spec() -> ProviderFormSpec {
    let fields = vec![
        field(
            "include_offline",
            "Include Offline Peers",
            "",
            "Include peers that are currently offline in your tailnet.",
            ProviderFieldKind::Bool,
        )
        .default_value("false"),
        default_user_field(),
        refresh_interval_field(),
    ];

    ProviderFormSpec {
        kind: SourceKind::Tailscale,
        display_name: "Tailscale".into(),
        short_badge: "TS".into(),
        category: ProviderCategory::ContainerOverlay,
        description: "Peers in your tailnet via the local `tailscale` CLI.".into(),
        requires_cli: Some("tailscale".into()),
        supports_tls: false,
        supports_jump_via_hypervisor: false,
        fields,
    }
}

pub(super) fn ssh_config_spec() -> ProviderFormSpec {
    let mut fields = vec![
        field(
            "path",
            "Config File Path",
            "~/.ssh/config",
            "Path to OpenSSH client configuration file.",
            ProviderFieldKind::Path,
        )
        .default_value("~/.ssh/config"),
    ];
    fields.extend(common_ssh_advanced_fields());
    fields.push(refresh_interval_field());

    ProviderFormSpec {
        kind: SourceKind::SshConfig,
        display_name: "SSH Config".into(),
        short_badge: "SSH".into(),
        category: ProviderCategory::LocalIac,
        description: "Host aliases imported from an OpenSSH config file.".into(),
        requires_cli: None,
        supports_tls: false,
        supports_jump_via_hypervisor: false,
        fields,
    }
}

pub(super) fn ansible_spec() -> ProviderFormSpec {
    let mut fields = vec![
        field(
            "inventory",
            "Inventory Path",
            "./hosts.ini",
            "Path to an Ansible inventory file, directory, or dynamic script.",
            ProviderFieldKind::Path,
        )
        .required(),
    ];
    fields.extend(common_ssh_advanced_fields());
    fields.push(refresh_interval_field());

    ProviderFormSpec {
        kind: SourceKind::Ansible,
        display_name: "Ansible".into(),
        short_badge: "ANS".into(),
        category: ProviderCategory::LocalIac,
        description: "Hosts parsed with `ansible-inventory --list`.".into(),
        requires_cli: Some("ansible-inventory".into()),
        supports_tls: false,
        supports_jump_via_hypervisor: false,
        fields,
    }
}

pub(super) fn terraform_spec() -> ProviderFormSpec {
    let mut fields = vec![
        field(
            "path",
            "State Path / Directory",
            "./terraform.tfstate",
            "Path to a `.tfstate` file or Terraform working directory.",
            ProviderFieldKind::Path,
        ),
        select_field(
            "address",
            "Address Preference",
            "Select private or public IP attributes from state resources.",
            &[("private", "Private IP"), ("public", "Public IP")],
            "private",
        ),
    ];
    fields.extend(common_ssh_advanced_fields());
    fields.push(refresh_interval_field());

    ProviderFormSpec {
        kind: SourceKind::Terraform,
        display_name: "Terraform".into(),
        short_badge: "TF".into(),
        category: ProviderCategory::LocalIac,
        description: "Instances extracted from Terraform state files or CLI output.".into(),
        requires_cli: Some("terraform".into()),
        supports_tls: false,
        supports_jump_via_hypervisor: false,
        fields,
    }
}

pub(super) fn team_spec() -> ProviderFormSpec {
    ProviderFormSpec {
        kind: SourceKind::Team,
        display_name: "Team Vault".into(),
        short_badge: "TEAM".into(),
        category: ProviderCategory::LocalIac,
        description: "Encrypted bssh Teams vault synced via `bssh teams sync`.".into(),
        requires_cli: None,
        supports_tls: false,
        supports_jump_via_hypervisor: false,
        fields: Vec::new(),
    }
}

/// Secret configuration keys for each provider kind.
pub fn secret_fields_for(kind: SourceKind) -> Vec<&'static str> {
    match kind {
        SourceKind::Proxmox => vec!["token_secret", "password"],
        SourceKind::Vmware => vec!["password"],
        SourceKind::Hetzner | SourceKind::DigitalOcean => vec!["api_token"],
        SourceKind::SshConfig
        | SourceKind::Ansible
        | SourceKind::Tailscale
        | SourceKind::Aws
        | SourceKind::Gcp
        | SourceKind::Terraform
        | SourceKind::Kubernetes
        | SourceKind::Azure
        | SourceKind::Docker
        | SourceKind::Team => Vec::new(),
    }
}

/// Convert flat form string values into a typed JSON object according to the
/// provider's [`ProviderFormSpec`].
///
/// - Splits AWS `regions` on commas into a JSON array of trimmed non-empty strings.
/// - Parses `Bool` fields (`true`/`1`/`yes`/`on` and `false`/`0`/`no`/`off`).
/// - Parses `Number` fields as integer JSON numbers (`u64` / `i64`).
/// - Preserves non-blank `Secret` values verbatim (without trimming characters).
/// - Omits empty optional strings and unparseable bool/number values.
pub fn build_config_from_fields(kind: SourceKind, values: &HashMap<String, String>) -> Value {
    let spec = provider_form_spec(kind);
    let mut map = Map::new();

    for field in &spec.fields {
        let Some(raw) = values.get(&field.key) else {
            continue;
        };

        if field.key == "regions" && kind == SourceKind::Aws {
            let regions: Vec<Value> = raw
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(|item| Value::String(item.to_string()))
                .collect();
            if !regions.is_empty() {
                map.insert(field.key.clone(), Value::Array(regions));
            }
            continue;
        }

        match &field.kind {
            ProviderFieldKind::Bool => {
                if let Some(parsed) = parse_bool(raw) {
                    map.insert(field.key.clone(), Value::Bool(parsed));
                }
            }
            ProviderFieldKind::Number => {
                let trimmed = raw.trim();
                if let Ok(n) = trimmed.parse::<u64>() {
                    map.insert(field.key.clone(), Value::Number(n.into()));
                } else if let Ok(n) = trimmed.parse::<i64>() {
                    map.insert(field.key.clone(), Value::Number(n.into()));
                }
            }
            ProviderFieldKind::Secret => {
                if !raw.trim().is_empty() {
                    map.insert(field.key.clone(), Value::String(raw.clone()));
                }
            }
            ProviderFieldKind::Text | ProviderFieldKind::Path | ProviderFieldKind::Select(_) => {
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    map.insert(field.key.clone(), Value::String(trimmed.to_string()));
                }
            }
        }
    }

    Value::Object(map)
}
