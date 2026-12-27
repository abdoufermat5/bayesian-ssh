//! Unified provider form schema, source test result, and strictly local
//! auto-discovery for inventory sources.
//!
//! Discovery is intentionally local-only: it performs zero network calls and
//! spawns zero subprocesses. It inspects well-known config files, local
//! container sockets, non-secret environment hints, and `$PATH` entries.

use super::config_str;
use crate::models::{Source, SourceKind};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

/// Unified result returned when testing connectivity or credentials for an
/// inventory source.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SourceTestResult {
    pub ok: bool,
    pub summary: String,
    pub cluster_name: Option<String>,
    pub host_count: usize,
    pub node_count: usize,
    pub guest_count: usize,
    /// Present when connection failed due to untrusted/self-signed TLS cert
    /// and we probed its SHA-256 fingerprint for 1-click TOFU pinning.
    pub untrusted_cert_fingerprint: Option<String>,
    pub warnings: Vec<String>,
}

/// High-level grouping for inventory providers in CLI wizards and GPUI forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderCategory {
    Hypervisor,
    Cloud,
    Vps,
    ContainerOverlay,
    LocalIac,
}

/// Option item for a [`ProviderFieldKind::Select`] field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelectOption {
    pub value: String,
    pub label: String,
}

/// Widget/value kind for a provider configuration field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProviderFieldKind {
    Text,
    Secret,
    Bool,
    Number,
    Path,
    Select(Vec<SelectOption>),
}

/// Schema definition for a single field in a provider configuration form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderFieldSpec {
    pub key: String,
    pub label: String,
    pub placeholder: String,
    pub help: String,
    pub kind: ProviderFieldKind,
    pub required: bool,
    pub advanced: bool,
    pub secret: bool,
    pub default_value: String,
    pub auth_group: Option<String>,
}

/// Complete single-source-of-truth form specification for an inventory
/// provider, shared by GPUI and CLI flows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderFormSpec {
    pub kind: SourceKind,
    pub display_name: String,
    pub short_badge: String,
    pub category: ProviderCategory,
    pub description: String,
    pub requires_cli: Option<String>,
    pub supports_tls: bool,
    pub supports_jump_via_hypervisor: bool,
    pub fields: Vec<ProviderFieldSpec>,
}

/// A candidate inventory source discovered from the local environment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedSource {
    pub kind: SourceKind,
    pub suggested_name: String,
    pub summary: String,
    pub detail: String,
    pub config: Value,
    pub already_configured: bool,
    pub cli_available: bool,
}

/// All 13 user-facing provider form specs (excludes [`SourceKind::Team`]).
pub fn all_provider_form_specs() -> Vec<ProviderFormSpec> {
    [
        SourceKind::Proxmox,
        SourceKind::Vmware,
        SourceKind::Hetzner,
        SourceKind::DigitalOcean,
        SourceKind::Aws,
        SourceKind::Gcp,
        SourceKind::Azure,
        SourceKind::Kubernetes,
        SourceKind::Docker,
        SourceKind::Tailscale,
        SourceKind::SshConfig,
        SourceKind::Ansible,
        SourceKind::Terraform,
    ]
    .into_iter()
    .map(provider_form_spec)
    .collect()
}

/// Return the single-source-of-truth form schema for `kind`.
pub fn provider_form_spec(kind: SourceKind) -> ProviderFormSpec {
    match kind {
        SourceKind::Proxmox => {
            let mut fields = vec![
                field(
                    "endpoint",
                    "Endpoint URL",
                    "https://pve.local:8006",
                    "Proxmox VE API base URL.",
                    ProviderFieldKind::Text,
                )
                .required(),
                select_field(
                    "auth_mode",
                    "Authentication",
                    "Choose API token or username/password ticket auth.",
                    &[("token", "API Token"), ("password", "Username & Password")],
                    "token",
                ),
                field(
                    "token_id",
                    "API Token ID",
                    "root@pam!bssh",
                    "Proxmox API token identifier (user@realm!token).",
                    ProviderFieldKind::Text,
                )
                .auth_group("token"),
                field(
                    "token_secret",
                    "API Token Secret",
                    "",
                    "Secret value or env:VAR reference (never stored in plain config if using env:).",
                    ProviderFieldKind::Secret,
                )
                .secret()
                .auth_group("token"),
                field(
                    "username",
                    "Username",
                    "root@pam",
                    "Proxmox username including realm (e.g. root@pam).",
                    ProviderFieldKind::Text,
                )
                .auth_group("password"),
                field(
                    "password",
                    "Password",
                    "",
                    "Account password or env:VAR reference.",
                    ProviderFieldKind::Secret,
                )
                .secret()
                .auth_group("password"),
                tls_mode_field(),
            ];
            fields.extend(tls_advanced_fields());
            fields.push(
                field(
                    "node_filter",
                    "Node Filter",
                    "pve-01",
                    "Optional Proxmox cluster node name to restrict discovery.",
                    ProviderFieldKind::Text,
                )
                .advanced(),
            );
            fields.extend(preferred_network_fields());
            fields.push(
                field(
                    "include_stopped",
                    "Include Stopped Guests",
                    "",
                    "Include stopped VMs and LXC containers during sync.",
                    ProviderFieldKind::Bool,
                )
                .default_value("true")
                .advanced(),
            );
            fields.push(jump_via_hypervisor_field());
            fields.extend(common_ssh_advanced_fields());
            fields.push(refresh_interval_field());

            ProviderFormSpec {
                kind,
                display_name: "Proxmox VE".into(),
                short_badge: "PVE".into(),
                category: ProviderCategory::Hypervisor,
                description: "Cluster-aware QEMU VMs and LXC containers via Proxmox VE REST API."
                    .into(),
                requires_cli: None,
                supports_tls: true,
                supports_jump_via_hypervisor: true,
                fields,
            }
        }
        SourceKind::Vmware => {
            let mut fields = vec![
                field(
                    "endpoint",
                    "vCenter / ESXi Endpoint",
                    "https://vcenter.local",
                    "VMware vSphere REST API base URL.",
                    ProviderFieldKind::Text,
                )
                .required(),
                field(
                    "username",
                    "Username",
                    "administrator@vsphere.local",
                    "vSphere account username.",
                    ProviderFieldKind::Text,
                )
                .required(),
                field(
                    "password",
                    "Password",
                    "",
                    "vSphere password or env:VAR reference.",
                    ProviderFieldKind::Secret,
                )
                .required()
                .secret(),
                tls_mode_field(),
            ];
            fields.extend(tls_advanced_fields());
            fields.extend(preferred_network_fields());
            fields.push(
                field(
                    "include_powered_off",
                    "Include Powered-Off VMs",
                    "",
                    "Include powered-off virtual machines during sync.",
                    ProviderFieldKind::Bool,
                )
                .default_value("true")
                .advanced(),
            );
            fields.push(jump_via_hypervisor_field());
            fields.extend(common_ssh_advanced_fields());
            fields.push(refresh_interval_field());

            ProviderFormSpec {
                kind,
                display_name: "VMware vSphere".into(),
                short_badge: "ESXi".into(),
                category: ProviderCategory::Hypervisor,
                description: "Virtual machines discovered from vCenter or ESXi REST APIs.".into(),
                requires_cli: None,
                supports_tls: true,
                supports_jump_via_hypervisor: true,
                fields,
            }
        }
        SourceKind::Hetzner => {
            let mut fields = vec![
                field(
                    "api_token",
                    "API Token",
                    "",
                    "Hetzner Cloud API token (or leave blank to fall back to `hcloud` CLI).",
                    ProviderFieldKind::Secret,
                )
                .required()
                .secret(),
                select_field(
                    "address",
                    "Address Preference",
                    "Choose whether to connect using public or private IP addresses.",
                    &[("public", "Public IP"), ("private", "Private IP")],
                    "public",
                ),
            ];
            fields.extend(common_ssh_advanced_fields());
            fields.push(refresh_interval_field());

            ProviderFormSpec {
                kind,
                display_name: "Hetzner Cloud".into(),
                short_badge: "HC".into(),
                category: ProviderCategory::Vps,
                description: "Servers from Hetzner Cloud via API token or `hcloud` CLI.".into(),
                requires_cli: Some("hcloud".into()),
                supports_tls: false,
                supports_jump_via_hypervisor: false,
                fields,
            }
        }
        SourceKind::DigitalOcean => {
            let mut fields = vec![
                field(
                    "api_token",
                    "API Token",
                    "",
                    "DigitalOcean API token (or leave blank to fall back to `doctl` CLI).",
                    ProviderFieldKind::Secret,
                )
                .required()
                .secret(),
                select_field(
                    "address",
                    "Address Preference",
                    "Choose whether to connect using public or private IP addresses.",
                    &[("public", "Public IP"), ("private", "Private IP")],
                    "public",
                ),
            ];
            fields.extend(common_ssh_advanced_fields());
            fields.push(refresh_interval_field());

            ProviderFormSpec {
                kind,
                display_name: "DigitalOcean".into(),
                short_badge: "DO".into(),
                category: ProviderCategory::Vps,
                description: "Droplets from DigitalOcean via API token or `doctl` CLI.".into(),
                requires_cli: Some("doctl".into()),
                supports_tls: false,
                supports_jump_via_hypervisor: false,
                fields,
            }
        }
        SourceKind::Aws => {
            let mut fields = vec![
                field(
                    "regions",
                    "Regions",
                    "us-east-1,eu-west-1",
                    "Comma-separated AWS regions to query (leave blank for default region).",
                    ProviderFieldKind::Text,
                ),
                field(
                    "profile",
                    "AWS Profile",
                    "default",
                    "Optional named profile from ~/.aws/config.",
                    ProviderFieldKind::Text,
                ),
                select_field(
                    "address",
                    "Address Preference",
                    "Select which EC2 instance address to use for SSH.",
                    &[
                        ("private", "Private IP"),
                        ("public", "Public IP"),
                        ("dns", "DNS Name"),
                    ],
                    "private",
                ),
                field(
                    "enable_ssm_console",
                    "Enable SSM Console",
                    "",
                    "Allow AWS Systems Manager Session Manager console access.",
                    ProviderFieldKind::Bool,
                )
                .default_value("true")
                .advanced(),
            ];
            fields.extend(common_ssh_advanced_fields());
            fields.push(refresh_interval_field());

            ProviderFormSpec {
                kind,
                display_name: "AWS EC2".into(),
                short_badge: "AWS".into(),
                category: ProviderCategory::Cloud,
                description: "EC2 instances discovered through the AWS CLI.".into(),
                requires_cli: Some("aws".into()),
                supports_tls: false,
                supports_jump_via_hypervisor: false,
                fields,
            }
        }
        SourceKind::Gcp => {
            let mut fields = vec![
                field(
                    "project",
                    "Project ID",
                    "my-gcp-project",
                    "Google Cloud project ID containing Compute Engine instances.",
                    ProviderFieldKind::Text,
                )
                .required(),
                select_field(
                    "address",
                    "Address Preference",
                    "Select internal or external instance IP addresses.",
                    &[("internal", "Internal IP"), ("external", "External IP")],
                    "internal",
                ),
                field(
                    "enable_iap",
                    "Enable IAP Tunneling",
                    "",
                    "Connect to private instances via Google Cloud Identity-Aware Proxy.",
                    ProviderFieldKind::Bool,
                )
                .default_value("false")
                .advanced(),
            ];
            fields.extend(common_ssh_advanced_fields());
            fields.push(refresh_interval_field());

            ProviderFormSpec {
                kind,
                display_name: "Google Cloud".into(),
                short_badge: "GCP".into(),
                category: ProviderCategory::Cloud,
                description: "Compute Engine VMs discovered through the `gcloud` CLI.".into(),
                requires_cli: Some("gcloud".into()),
                supports_tls: false,
                supports_jump_via_hypervisor: false,
                fields,
            }
        }
        SourceKind::Azure => {
            let mut fields = vec![
                field(
                    "subscription",
                    "Subscription ID",
                    "",
                    "Optional Azure subscription ID (defaults to active `az` subscription).",
                    ProviderFieldKind::Text,
                ),
                field(
                    "resource_group",
                    "Resource Group",
                    "",
                    "Optional resource group filter.",
                    ProviderFieldKind::Text,
                ),
                select_field(
                    "address",
                    "Address Preference",
                    "Select private or public VM IP addresses.",
                    &[("private", "Private IP"), ("public", "Public IP")],
                    "private",
                ),
            ];
            fields.extend(common_ssh_advanced_fields());
            fields.push(refresh_interval_field());

            ProviderFormSpec {
                kind,
                display_name: "Microsoft Azure".into(),
                short_badge: "AZ".into(),
                category: ProviderCategory::Cloud,
                description: "Azure Virtual Machines discovered through the `az` CLI.".into(),
                requires_cli: Some("az".into()),
                supports_tls: false,
                supports_jump_via_hypervisor: false,
                fields,
            }
        }
        SourceKind::Kubernetes => {
            let mut fields = vec![
                field(
                    "profile",
                    "Kubeconfig Context",
                    "",
                    "Optional context name from kubeconfig (defaults to current-context).",
                    ProviderFieldKind::Text,
                ),
                select_field(
                    "mode",
                    "Discovery Mode",
                    "Discover cluster nodes, pods, or both.",
                    &[("nodes", "Nodes"), ("pods", "Pods"), ("both", "Both")],
                    "nodes",
                ),
                field(
                    "namespace",
                    "Namespace",
                    "default",
                    "Optional namespace filter when discovering pods.",
                    ProviderFieldKind::Text,
                ),
                select_field(
                    "address",
                    "Address Preference",
                    "Select internal or external node addresses.",
                    &[("internal", "Internal IP"), ("external", "External IP")],
                    "internal",
                ),
                field(
                    "label_selector",
                    "Label Selector",
                    "app=web",
                    "Optional Kubernetes label selector expression.",
                    ProviderFieldKind::Text,
                )
                .advanced(),
            ];
            fields.extend(common_ssh_advanced_fields());
            fields.push(refresh_interval_field());

            ProviderFormSpec {
                kind,
                display_name: "Kubernetes".into(),
                short_badge: "K8s".into(),
                category: ProviderCategory::ContainerOverlay,
                description: "Nodes and pods from a Kubernetes cluster context.".into(),
                requires_cli: Some("kubectl".into()),
                supports_tls: false,
                supports_jump_via_hypervisor: false,
                fields,
            }
        }
        SourceKind::Docker => {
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
                kind,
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
        SourceKind::Tailscale => {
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
                kind,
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
        SourceKind::SshConfig => {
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
                kind,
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
        SourceKind::Ansible => {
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
                kind,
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
        SourceKind::Terraform => {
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
                kind,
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
        SourceKind::Team => ProviderFormSpec {
            kind,
            display_name: "Team Vault".into(),
            short_badge: "TEAM".into(),
            category: ProviderCategory::LocalIac,
            description: "Encrypted bssh Teams vault synced via `bssh teams sync`.".into(),
            requires_cli: None,
            supports_tls: false,
            supports_jump_via_hypervisor: false,
            fields: Vec::new(),
        },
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

/// Discover candidate inventory sources from the current user's local machine.
///
/// Performs zero network calls and spawns zero subprocesses.
pub fn discover_local_sources(existing: &[Source]) -> Vec<DetectedSource> {
    let home = dirs::home_dir();
    discover_local_sources_in(
        home.as_deref(),
        existing,
        |key| std::env::var(key).ok(),
        which_in_path,
    )
}

/// Pure, deterministic version of [`discover_local_sources`] for hermetic tests.
pub fn discover_local_sources_in(
    home: Option<&Path>,
    existing: &[Source],
    env_lookup: impl Fn(&str) -> Option<String>,
    path_bins: impl Fn(&str) -> bool,
) -> Vec<DetectedSource> {
    let mut detected = Vec::new();

    if let Some(home) = home
        && let Some(item) = discover_ssh_config(home, existing)
    {
        detected.push(item);
    }

    detected.extend(discover_aws(home, existing, &path_bins));

    if let Some(item) = discover_gcp(home, existing, &env_lookup, &path_bins) {
        detected.push(item);
    }

    if let Some(item) = discover_azure(home, existing, &path_bins) {
        detected.push(item);
    }

    if let Some(item) = discover_kubernetes(home, existing, &env_lookup, &path_bins) {
        detected.push(item);
    }

    if let Some(item) = discover_hetzner(home, existing, &path_bins) {
        detected.push(item);
    }

    if let Some(item) = discover_digitalocean(home, existing, &path_bins) {
        detected.push(item);
    }

    detected.extend(discover_docker(existing, &env_lookup));

    if let Some(item) = discover_proxmox_env(existing, &env_lookup) {
        detected.push(item);
    }

    if let Some(item) = discover_vmware_env(existing, &env_lookup) {
        detected.push(item);
    }

    if path_bins("tailscale") {
        detected.push(DetectedSource {
            kind: SourceKind::Tailscale,
            suggested_name: "tailscale".into(),
            summary: "Tailscale CLI available".into(),
            detail: "Found `tailscale` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Tailscale),
            cli_available: true,
        });
    }

    if path_bins("ansible-inventory") {
        detected.push(DetectedSource {
            kind: SourceKind::Ansible,
            suggested_name: "ansible".into(),
            summary: "Ansible CLI available".into(),
            detail: "Found `ansible-inventory` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Ansible),
            cli_available: true,
        });
    }

    if path_bins("terraform") {
        detected.push(DetectedSource {
            kind: SourceKind::Terraform,
            suggested_name: "terraform".into(),
            summary: "Terraform CLI available".into(),
            detail: "Found `terraform` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Terraform),
            cli_available: true,
        });
    }

    detected
}

/// Fast `$PATH` executable check that does not spawn any subprocess.
pub fn which_in_path(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };

    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(bin);
        if is_executable_file(&candidate) {
            return true;
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{bin}.exe"));
            if is_executable_file(&exe) {
                return true;
            }
        }
    }

    false
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|meta| meta.is_file() && (meta.permissions().mode() & 0o111 != 0))
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    fs::metadata(path)
        .map(|meta| meta.is_file())
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Form field builder helpers
// ---------------------------------------------------------------------------

impl ProviderFieldSpec {
    fn required(mut self) -> Self {
        self.required = true;
        self
    }

    fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }

    fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    fn default_value(mut self, value: &str) -> Self {
        self.default_value = value.into();
        self
    }

    fn auth_group(mut self, group: &str) -> Self {
        self.auth_group = Some(group.into());
        self
    }
}

fn field(
    key: &str,
    label: &str,
    placeholder: &str,
    help: &str,
    kind: ProviderFieldKind,
) -> ProviderFieldSpec {
    ProviderFieldSpec {
        key: key.into(),
        label: label.into(),
        placeholder: placeholder.into(),
        help: help.into(),
        kind,
        required: false,
        advanced: false,
        secret: false,
        default_value: String::new(),
        auth_group: None,
    }
}

fn select_field(
    key: &str,
    label: &str,
    help: &str,
    options: &[(&str, &str)],
    default_value: &str,
) -> ProviderFieldSpec {
    let opts = options
        .iter()
        .map(|(value, label)| SelectOption {
            value: (*value).into(),
            label: (*label).into(),
        })
        .collect();
    field(key, label, "", help, ProviderFieldKind::Select(opts)).default_value(default_value)
}

fn tls_mode_field() -> ProviderFieldSpec {
    select_field(
        "tls_mode",
        "TLS Mode",
        "Verify with system CAs, pin a certificate SHA-256 fingerprint, trust a custom CA, or skip verification.",
        &[
            ("verify", "Verify System CA"),
            ("pin", "Pin Fingerprint"),
            ("custom_ca", "Custom CA Certificate"),
            ("insecure", "Insecure (Skip Verify)"),
        ],
        "verify",
    )
}

fn tls_advanced_fields() -> Vec<ProviderFieldSpec> {
    vec![
        field(
            "cert_fingerprint",
            "Certificate Fingerprint",
            "SHA256:...",
            "SHA-256 fingerprint pinned when TLS mode is `pin`.",
            ProviderFieldKind::Text,
        )
        .advanced(),
        field(
            "ca_cert",
            "Custom CA Cert Path",
            "~/.config/bssh/ca.pem",
            "PEM certificate bundle path used when TLS mode is `custom_ca`.",
            ProviderFieldKind::Path,
        )
        .advanced(),
    ]
}

fn preferred_network_fields() -> Vec<ProviderFieldSpec> {
    vec![
        field(
            "preferred_cidr",
            "Preferred CIDR",
            "10.0.0.0/8",
            "Prefer guest IP addresses matching this CIDR block.",
            ProviderFieldKind::Text,
        )
        .advanced(),
        field(
            "preferred_interface",
            "Preferred Interface",
            "eth0",
            "Prefer guest IP addresses reported on this network interface.",
            ProviderFieldKind::Text,
        )
        .advanced(),
    ]
}

fn jump_via_hypervisor_field() -> ProviderFieldSpec {
    field(
        "jump_via_hypervisor",
        "Jump via Hypervisor",
        "",
        "Use the hypervisor host as a jump/bastion host when connecting to guests.",
        ProviderFieldKind::Bool,
    )
    .default_value("false")
    .advanced()
}

fn default_user_field() -> ProviderFieldSpec {
    field(
        "user",
        "Default SSH User",
        "",
        "Override the default SSH username for discovered hosts.",
        ProviderFieldKind::Text,
    )
    .advanced()
}

fn common_ssh_advanced_fields() -> Vec<ProviderFieldSpec> {
    vec![
        default_user_field(),
        field(
            "bastion",
            "Bastion Host",
            "",
            "Optional SSH jump host for all discovered hosts.",
            ProviderFieldKind::Text,
        )
        .advanced(),
        field(
            "bastion_user",
            "Bastion User",
            "",
            "Optional SSH username for the bastion host.",
            ProviderFieldKind::Text,
        )
        .advanced(),
    ]
}

fn refresh_interval_field() -> ProviderFieldSpec {
    field(
        "refresh_interval_secs",
        "Refresh Interval (s)",
        "0",
        "Background refresh interval in seconds (0 disables automatic refresh).",
        ProviderFieldKind::Number,
    )
    .default_value("0")
    .advanced()
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Local discovery scanners (zero network, zero subprocesses)
// ---------------------------------------------------------------------------

fn discover_ssh_config(home: &Path, existing: &[Source]) -> Option<DetectedSource> {
    let config_path = home.join(".ssh").join("config");
    let content = fs::read_to_string(&config_path).ok()?;
    let host_count = count_ssh_config_hosts(&content);
    let label = if host_count == 1 { "host" } else { "hosts" };
    let default_target = normalize_path("~/.ssh/config", Some(home));
    let already_configured = existing.iter().any(|src| {
        if src.kind != SourceKind::SshConfig {
            return false;
        }
        let configured = config_str(&src.config, "path").unwrap_or_else(|| "~/.ssh/config".into());
        normalize_path(&configured, Some(home)) == default_target
    });

    let mut config = Map::new();
    config.insert("path".into(), Value::String("~/.ssh/config".into()));

    Some(DetectedSource {
        kind: SourceKind::SshConfig,
        suggested_name: "ssh-config".into(),
        summary: format!("~/.ssh/config ({host_count} {label})"),
        detail: config_path.display().to_string(),
        config: Value::Object(config),
        already_configured,
        cli_available: true,
    })
}

fn count_ssh_config_hosts(content: &str) -> usize {
    let mut seen = HashSet::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((keyword, rest)) = split_ssh_directive(trimmed) else {
            continue;
        };
        if !keyword.eq_ignore_ascii_case("host") {
            continue;
        }
        for alias in rest.split_whitespace() {
            if alias.starts_with('!') || alias.contains('*') || alias.contains('?') {
                continue;
            }
            seen.insert(alias.to_string());
        }
    }
    seen.len()
}

fn split_ssh_directive(line: &str) -> Option<(&str, &str)> {
    let idx = line.find(|ch: char| ch.is_whitespace() || ch == '=')?;
    let sep = line[idx..].chars().next()?;
    let keyword = &line[..idx];
    let rest =
        line[idx + sep.len_utf8()..].trim_start_matches(|ch: char| ch.is_whitespace() || ch == '=');
    if rest.is_empty() {
        None
    } else {
        Some((keyword, rest))
    }
}

fn discover_aws(
    home: Option<&Path>,
    existing: &[Source],
    path_bins: &impl Fn(&str) -> bool,
) -> Vec<DetectedSource> {
    let cli_available = path_bins("aws");
    let mut results = Vec::new();

    if let Some(home) = home {
        let config_path = home.join(".aws").join("config");
        if let Ok(content) = fs::read_to_string(&config_path) {
            for (profile, region) in parse_aws_profiles(&content) {
                let suggested_name = if profile == "default" {
                    "aws".into()
                } else {
                    format!("aws-{profile}")
                };
                let summary = match &region {
                    Some(region) => format!("AWS profile '{profile}' ({region})"),
                    None => format!("AWS profile '{profile}'"),
                };
                let mut detail = config_path.display().to_string();
                if !cli_available {
                    detail.push_str(" (`aws` CLI not found in PATH)");
                }
                let mut config = Map::new();
                config.insert("profile".into(), Value::String(profile.clone()));
                if let Some(region) = region {
                    config.insert("regions".into(), Value::Array(vec![Value::String(region)]));
                }
                let already_configured = existing.iter().any(|src| {
                    if src.kind != SourceKind::Aws {
                        return false;
                    }
                    let existing_profile =
                        config_str(&src.config, "profile").unwrap_or_else(|| "default".into());
                    existing_profile == profile
                });

                results.push(DetectedSource {
                    kind: SourceKind::Aws,
                    suggested_name,
                    summary,
                    detail,
                    config: Value::Object(config),
                    already_configured,
                    cli_available,
                });
            }
        }
    }

    if results.is_empty() && cli_available {
        results.push(DetectedSource {
            kind: SourceKind::Aws,
            suggested_name: "aws".into(),
            summary: "AWS CLI available".into(),
            detail: "Found `aws` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Aws),
            cli_available: true,
        });
    }

    results
}

fn parse_aws_profiles(content: &str) -> Vec<(String, Option<String>)> {
    let mut profiles: Vec<(String, Option<String>)> = Vec::new();
    let mut current: Option<usize> = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(header) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let header = header.trim();
            let name = if header == "default" {
                Some("default".to_string())
            } else {
                header
                    .strip_prefix("profile ")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            };
            if let Some(name) = name {
                profiles.push((name, None));
                current = Some(profiles.len() - 1);
            } else {
                current = None;
            }
            continue;
        }
        if let Some(idx) = current
            && let Some((key, value)) = trimmed.split_once('=')
            && key.trim().eq_ignore_ascii_case("region")
        {
            let region = value.trim();
            if !region.is_empty() {
                profiles[idx].1 = Some(region.to_string());
            }
        }
    }

    profiles
}

fn discover_gcp(
    home: Option<&Path>,
    existing: &[Source],
    env_lookup: &impl Fn(&str) -> Option<String>,
    path_bins: &impl Fn(&str) -> bool,
) -> Option<DetectedSource> {
    let cli_available = path_bins("gcloud");
    let config_dir = non_empty_env(env_lookup, "CLOUDSDK_CONFIG")
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".config").join("gcloud")));

    if let Some(dir) = config_dir {
        let active = fs::read_to_string(dir.join("active_config"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "default".into());
        let cfg_path = dir.join("configurations").join(format!("config_{active}"));
        if let Ok(content) = fs::read_to_string(&cfg_path)
            && let Some((project, account)) = parse_gcloud_config(&content)
        {
            let mut detail = cfg_path.display().to_string();
            if let Some(account) = account {
                detail = format!("{detail} (account: {account})");
            }
            if !cli_available {
                detail.push_str(" (`gcloud` CLI not found in PATH)");
            }
            let mut config = Map::new();
            config.insert("project".into(), Value::String(project.clone()));
            let already_configured = existing.iter().any(|src| {
                src.kind == SourceKind::Gcp
                    && config_str(&src.config, "project").as_deref() == Some(project.as_str())
            });

            return Some(DetectedSource {
                kind: SourceKind::Gcp,
                suggested_name: format!("gcp-{project}"),
                summary: format!("GCP project '{project}'"),
                detail,
                config: Value::Object(config),
                already_configured,
                cli_available,
            });
        }
    }

    if cli_available {
        return Some(DetectedSource {
            kind: SourceKind::Gcp,
            suggested_name: "gcp".into(),
            summary: "GCP CLI available".into(),
            detail: "Found `gcloud` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Gcp),
            cli_available: true,
        });
    }

    None
}

fn parse_gcloud_config(content: &str) -> Option<(String, Option<String>)> {
    let mut in_core = false;
    let mut project = None;
    let mut account = None;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(header) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_core = header.trim().eq_ignore_ascii_case("core");
            continue;
        }
        if in_core && let Some((key, value)) = trimmed.split_once('=') {
            let val = value.trim();
            if val.is_empty() {
                continue;
            }
            match key.trim().to_ascii_lowercase().as_str() {
                "project" => project = Some(val.to_string()),
                "account" => account = Some(val.to_string()),
                _ => {}
            }
        }
    }

    project.map(|p| (p, account))
}

fn discover_azure(
    home: Option<&Path>,
    existing: &[Source],
    path_bins: &impl Fn(&str) -> bool,
) -> Option<DetectedSource> {
    let cli_available = path_bins("az");

    if let Some(home) = home {
        let profile_path = home.join(".azure").join("azureProfile.json");
        if let Ok(raw) = fs::read_to_string(&profile_path) {
            let cleaned = raw.strip_prefix('\u{feff}').unwrap_or(&raw);
            if let Ok(json) = serde_json::from_str::<Value>(cleaned)
                && let Some(subs) = json.get("subscriptions").and_then(Value::as_array)
            {
                let chosen = subs
                    .iter()
                    .find(|s| s.get("isDefault").and_then(Value::as_bool) == Some(true))
                    .or_else(|| subs.first());
                if let Some(sub) = chosen
                    && let Some(id) = sub
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    let name = sub
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let summary = match name {
                        Some(name) => format!("Azure subscription '{name}'"),
                        None => format!("Azure subscription ({id})"),
                    };
                    let mut detail = profile_path.display().to_string();
                    if !cli_available {
                        detail.push_str(" (`az` CLI not found in PATH)");
                    }
                    let mut config = Map::new();
                    config.insert("subscription".into(), Value::String(id.to_string()));
                    let already_configured = existing.iter().any(|src| {
                        src.kind == SourceKind::Azure
                            && config_str(&src.config, "subscription").as_deref() == Some(id)
                    });

                    return Some(DetectedSource {
                        kind: SourceKind::Azure,
                        suggested_name: "azure".into(),
                        summary,
                        detail,
                        config: Value::Object(config),
                        already_configured,
                        cli_available,
                    });
                }
            }
        }
    }

    if cli_available {
        return Some(DetectedSource {
            kind: SourceKind::Azure,
            suggested_name: "azure".into(),
            summary: "Azure CLI available".into(),
            detail: "Found `az` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Azure),
            cli_available: true,
        });
    }

    None
}

fn discover_kubernetes(
    home: Option<&Path>,
    existing: &[Source],
    env_lookup: &impl Fn(&str) -> Option<String>,
    path_bins: &impl Fn(&str) -> bool,
) -> Option<DetectedSource> {
    let cli_available = path_bins("kubectl");
    let kubeconfig_path = non_empty_env(env_lookup, "KUBECONFIG")
        .and_then(|val| std::env::split_paths(&val).find(|p| !p.as_os_str().is_empty()))
        .or_else(|| home.map(|h| h.join(".kube").join("config")));

    if let Some(path) = kubeconfig_path
        && let Ok(content) = fs::read_to_string(&path)
    {
        let (current_context, context_count) = parse_kubeconfig_summary(&content);
        if current_context.is_some() || context_count > 0 {
            let suggested_name = current_context
                .as_deref()
                .map(|ctx| format!("k8s-{ctx}"))
                .unwrap_or_else(|| "kubernetes".into());
            let label = if context_count == 1 {
                "context"
            } else {
                "contexts"
            };
            let summary = match &current_context {
                Some(ctx) if context_count > 0 => {
                    format!("Kubernetes context '{ctx}' ({context_count} {label})")
                }
                Some(ctx) => format!("Kubernetes context '{ctx}'"),
                None => format!("Kubeconfig ({context_count} {label})"),
            };
            let mut detail = path.display().to_string();
            if !cli_available {
                detail.push_str(" (`kubectl` CLI not found in PATH)");
            }
            let mut config = Map::new();
            if let Some(ctx) = &current_context {
                config.insert("profile".into(), Value::String(ctx.clone()));
            }
            config.insert("mode".into(), Value::String("nodes".into()));

            let already_configured = existing.iter().any(|src| {
                if src.kind != SourceKind::Kubernetes {
                    return false;
                }
                match &current_context {
                    Some(ctx) => {
                        config_str(&src.config, "profile").as_deref() == Some(ctx.as_str())
                    }
                    None => true,
                }
            });

            return Some(DetectedSource {
                kind: SourceKind::Kubernetes,
                suggested_name,
                summary,
                detail,
                config: Value::Object(config),
                already_configured,
                cli_available,
            });
        }
    }

    if cli_available {
        return Some(DetectedSource {
            kind: SourceKind::Kubernetes,
            suggested_name: "kubernetes".into(),
            summary: "Kubernetes CLI available".into(),
            detail: "Found `kubectl` in PATH".into(),
            config: Value::Object(Map::new()),
            already_configured: has_kind(existing, SourceKind::Kubernetes),
            cli_available: true,
        });
    }

    None
}

fn parse_kubeconfig_summary(content: &str) -> (Option<String>, usize) {
    let mut current_context = None;
    let mut in_contexts = false;
    let mut item_indent: Option<usize> = None;
    let mut context_count = 0usize;

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();

        if indent == 0 && !trimmed.starts_with("- ") {
            if let Some(rest) = trimmed.strip_prefix("current-context:") {
                let ctx = rest.trim().trim_matches(|c| c == '"' || c == '\'');
                if !ctx.is_empty() {
                    current_context = Some(ctx.to_string());
                }
                in_contexts = false;
                continue;
            }
            if trimmed == "contexts:" {
                in_contexts = true;
                item_indent = None;
                continue;
            }
            in_contexts = false;
            continue;
        }

        if in_contexts && trimmed.starts_with("- ") {
            let expected = *item_indent.get_or_insert(indent);
            if indent == expected {
                context_count += 1;
            }
        }
    }

    (current_context, context_count)
}

fn discover_hetzner(
    home: Option<&Path>,
    existing: &[Source],
    path_bins: &impl Fn(&str) -> bool,
) -> Option<DetectedSource> {
    let cli_available = path_bins("hcloud");
    let config_path = home.map(|h| h.join(".config").join("hcloud").join("cli.toml"));
    let config_exists = config_path.as_ref().is_some_and(|p| p.exists());

    if !config_exists && !cli_available {
        return None;
    }

    // Never read or copy Hetzner API tokens from cli.toml; only read the
    // non-secret `active_context` name when present.
    let (summary, detail) = if let Some(path) = &config_path
        && path.exists()
    {
        let active_ctx = fs::read_to_string(path)
            .ok()
            .and_then(|content| parse_toml_string_key(&content, "active_context"));
        let summary = match active_ctx {
            Some(ctx) => format!("Hetzner CLI context '{ctx}'"),
            None => "Hetzner CLI config detected".into(),
        };
        (summary, path.display().to_string())
    } else {
        (
            "Hetzner CLI available".into(),
            "Found `hcloud` in PATH".into(),
        )
    };

    Some(DetectedSource {
        kind: SourceKind::Hetzner,
        suggested_name: "hetzner".into(),
        summary,
        detail,
        config: Value::Object(Map::new()),
        already_configured: has_kind(existing, SourceKind::Hetzner),
        cli_available,
    })
}

fn discover_digitalocean(
    home: Option<&Path>,
    existing: &[Source],
    path_bins: &impl Fn(&str) -> bool,
) -> Option<DetectedSource> {
    let cli_available = path_bins("doctl");
    let config_path = home.map(|h| h.join(".config").join("doctl").join("config.yaml"));
    let config_exists = config_path.as_ref().is_some_and(|p| p.exists());

    if !config_exists && !cli_available {
        return None;
    }

    // Never read or copy DigitalOcean access tokens from config.yaml.
    let (summary, detail) = if let Some(path) = &config_path
        && path.exists()
    {
        (
            "DigitalOcean CLI config detected".into(),
            path.display().to_string(),
        )
    } else {
        (
            "DigitalOcean CLI available".into(),
            "Found `doctl` in PATH".into(),
        )
    };

    Some(DetectedSource {
        kind: SourceKind::DigitalOcean,
        suggested_name: "digitalocean".into(),
        summary,
        detail,
        config: Value::Object(Map::new()),
        already_configured: has_kind(existing, SourceKind::DigitalOcean),
        cli_available,
    })
}

fn discover_docker(
    existing: &[Source],
    env_lookup: &impl Fn(&str) -> Option<String>,
) -> Vec<DetectedSource> {
    let mut results = Vec::new();

    if let Some(docker_host) = non_empty_env(env_lookup, "DOCKER_HOST") {
        let mut config = Map::new();
        config.insert("socket".into(), Value::String(docker_host.clone()));
        let already_configured = existing.iter().any(|src| {
            src.kind == SourceKind::Docker
                && config_str(&src.config, "socket").as_deref() == Some(docker_host.as_str())
        });
        results.push(DetectedSource {
            kind: SourceKind::Docker,
            suggested_name: "docker".into(),
            summary: format!("Docker host ({docker_host})"),
            detail: "From DOCKER_HOST environment variable".into(),
            config: Value::Object(config),
            already_configured,
            cli_available: true,
        });
        return results;
    }

    let docker_sock = Path::new("/var/run/docker.sock");
    if docker_sock.exists() {
        let sock = docker_sock.display().to_string();
        let mut config = Map::new();
        config.insert("socket".into(), Value::String(sock.clone()));
        results.push(DetectedSource {
            kind: SourceKind::Docker,
            suggested_name: "docker".into(),
            summary: "Local Docker socket".into(),
            detail: sock.clone(),
            config: Value::Object(config),
            already_configured: docker_socket_configured(existing, &sock),
            cli_available: true,
        });
    }

    let mut podman_candidates = Vec::new();
    if let Some(xdg) = non_empty_env(env_lookup, "XDG_RUNTIME_DIR") {
        podman_candidates.push(PathBuf::from(xdg).join("podman").join("podman.sock"));
    }
    podman_candidates.push(PathBuf::from("/run/podman/podman.sock"));

    if let Some(podman_sock) = podman_candidates.into_iter().find(|p| p.exists()) {
        let sock = podman_sock.display().to_string();
        let mut config = Map::new();
        config.insert("socket".into(), Value::String(sock.clone()));
        results.push(DetectedSource {
            kind: SourceKind::Docker,
            suggested_name: "podman".into(),
            summary: "Local Podman socket".into(),
            detail: sock.clone(),
            config: Value::Object(config),
            already_configured: docker_socket_configured(existing, &sock),
            cli_available: true,
        });
    }

    results
}

fn docker_socket_configured(existing: &[Source], socket: &str) -> bool {
    existing.iter().any(|src| {
        if src.kind != SourceKind::Docker {
            return false;
        }
        let configured_socket = config_str(&src.config, "socket");
        let ssh_host = config_str(&src.config, "ssh_host");
        configured_socket.as_deref() == Some(socket)
            || (configured_socket.is_none() && ssh_host.is_none())
    })
}

fn discover_proxmox_env(
    existing: &[Source],
    env_lookup: &impl Fn(&str) -> Option<String>,
) -> Option<DetectedSource> {
    let endpoint = non_empty_env(env_lookup, "PVE_ENDPOINT");
    let token_id = non_empty_env(env_lookup, "PVE_TOKEN_ID");
    if endpoint.is_none() && token_id.is_none() {
        return None;
    }

    let mut config = Map::new();
    if let Some(ep) = &endpoint {
        config.insert("endpoint".into(), Value::String(ep.clone()));
    }
    if let Some(id) = &token_id {
        config.insert("auth_mode".into(), Value::String("token".into()));
        config.insert("token_id".into(), Value::String(id.clone()));
    }
    // Reference the env var name rather than reading or copying the secret.
    config.insert(
        "token_secret".into(),
        Value::String("env:PVE_TOKEN_SECRET".into()),
    );

    let summary = match &endpoint {
        Some(ep) => format!("Proxmox VE ({ep})"),
        None => "Proxmox VE (from environment)".into(),
    };
    let already_configured = existing.iter().any(|src| {
        if src.kind != SourceKind::Proxmox {
            return false;
        }
        match &endpoint {
            Some(ep) => config_str(&src.config, "endpoint")
                .is_some_and(|existing_ep| trim_slash(&existing_ep) == trim_slash(ep)),
            None => true,
        }
    });

    Some(DetectedSource {
        kind: SourceKind::Proxmox,
        suggested_name: "proxmox".into(),
        summary,
        detail: "Detected from PVE_ENDPOINT / PVE_TOKEN_ID (uses env:PVE_TOKEN_SECRET)".into(),
        config: Value::Object(config),
        already_configured,
        cli_available: true,
    })
}

fn discover_vmware_env(
    existing: &[Source],
    env_lookup: &impl Fn(&str) -> Option<String>,
) -> Option<DetectedSource> {
    let endpoint = non_empty_env(env_lookup, "VSPHERE_ENDPOINT")?;
    let mut config = Map::new();
    config.insert("endpoint".into(), Value::String(endpoint.clone()));
    if let Some(user) = non_empty_env(env_lookup, "VSPHERE_USERNAME")
        .or_else(|| non_empty_env(env_lookup, "VSPHERE_USER"))
    {
        config.insert("username".into(), Value::String(user));
    }
    // Reference the env var name rather than reading or copying the secret.
    config.insert(
        "password".into(),
        Value::String("env:VSPHERE_PASSWORD".into()),
    );

    let already_configured = existing.iter().any(|src| {
        src.kind == SourceKind::Vmware
            && config_str(&src.config, "endpoint")
                .is_some_and(|existing_ep| trim_slash(&existing_ep) == trim_slash(&endpoint))
    });

    Some(DetectedSource {
        kind: SourceKind::Vmware,
        suggested_name: "vmware".into(),
        summary: format!("VMware vSphere ({endpoint})"),
        detail: "Detected from VSPHERE_ENDPOINT (uses env:VSPHERE_PASSWORD)".into(),
        config: Value::Object(config),
        already_configured,
        cli_available: true,
    })
}

fn parse_toml_string_key(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == key
        {
            let value = v.trim().trim_matches(|c| c == '"' || c == '\'');
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn non_empty_env(env_lookup: &impl Fn(&str) -> Option<String>, key: &str) -> Option<String> {
    env_lookup(key)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn has_kind(existing: &[Source], kind: SourceKind) -> bool {
    existing.iter().any(|src| src.kind == kind)
}

fn trim_slash(s: &str) -> &str {
    s.trim().trim_end_matches('/')
}

fn normalize_path(raw: &str, home: Option<&Path>) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = home
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn make_source(name: &str, kind: SourceKind, config: Value) -> Source {
        Source::new(name.into(), kind, config)
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn no_bins(_: &str) -> bool {
        false
    }

    #[test]
    fn all_provider_form_specs_covers_thirteen_user_facing_kinds() {
        let specs = all_provider_form_specs();
        assert_eq!(specs.len(), 13);

        let mut seen = HashSet::new();
        for spec in &specs {
            assert_ne!(spec.kind, SourceKind::Team);
            assert!(
                seen.insert(spec.kind.as_str()),
                "duplicate spec for {}",
                spec.kind
            );
            assert!(!spec.display_name.is_empty());
            assert!(!spec.short_badge.is_empty());
            assert!(!spec.description.is_empty());
            assert!(!spec.fields.is_empty());

            let mut keys = HashSet::new();
            for field in &spec.fields {
                assert!(
                    keys.insert(field.key.as_str()),
                    "duplicate field key '{}' in {}",
                    field.key,
                    spec.kind
                );
            }
        }
    }

    #[test]
    fn provider_form_spec_matches_key_metadata() {
        let pve = provider_form_spec(SourceKind::Proxmox);
        assert_eq!(pve.category, ProviderCategory::Hypervisor);
        assert!(pve.supports_tls);
        assert!(pve.supports_jump_via_hypervisor);
        assert!(pve.requires_cli.is_none());
        let token_secret = pve
            .fields
            .iter()
            .find(|f| f.key == "token_secret")
            .expect("token_secret field");
        assert!(token_secret.secret);
        assert_eq!(token_secret.auth_group.as_deref(), Some("token"));
        let include_stopped = pve
            .fields
            .iter()
            .find(|f| f.key == "include_stopped")
            .expect("include_stopped field");
        assert_eq!(include_stopped.default_value, "true");
        assert!(include_stopped.advanced);

        let vmware = provider_form_spec(SourceKind::Vmware);
        assert!(vmware.supports_tls);
        assert!(vmware.supports_jump_via_hypervisor);
        assert!(
            vmware
                .fields
                .iter()
                .any(|f| f.key == "include_powered_off" && f.default_value == "true")
        );

        let aws = provider_form_spec(SourceKind::Aws);
        assert_eq!(aws.requires_cli.as_deref(), Some("aws"));
        assert!(
            aws.fields
                .iter()
                .any(|f| f.key == "enable_ssm_console" && f.default_value == "true")
        );

        let ssh = provider_form_spec(SourceKind::SshConfig);
        assert!(
            ssh.fields
                .iter()
                .any(|f| f.key == "path" && f.default_value == "~/.ssh/config")
        );

        let team = provider_form_spec(SourceKind::Team);
        assert!(team.fields.is_empty());
    }

    #[test]
    fn secret_fields_for_all_kinds() {
        assert_eq!(
            secret_fields_for(SourceKind::Proxmox),
            vec!["token_secret", "password"]
        );
        assert_eq!(secret_fields_for(SourceKind::Vmware), vec!["password"]);
        assert_eq!(secret_fields_for(SourceKind::Hetzner), vec!["api_token"]);
        assert_eq!(
            secret_fields_for(SourceKind::DigitalOcean),
            vec!["api_token"]
        );
        for kind in [
            SourceKind::Aws,
            SourceKind::Gcp,
            SourceKind::Azure,
            SourceKind::Kubernetes,
            SourceKind::Docker,
            SourceKind::Tailscale,
            SourceKind::SshConfig,
            SourceKind::Ansible,
            SourceKind::Terraform,
            SourceKind::Team,
        ] {
            assert!(
                secret_fields_for(kind).is_empty(),
                "expected no secret fields for {kind}"
            );
        }
    }

    #[test]
    fn build_config_from_fields_aws_regions_bool_and_number() {
        let mut values = HashMap::new();
        values.insert(
            "regions".into(),
            " us-east-1, , eu-west-1 , ap-south-1 ".into(),
        );
        values.insert("profile".into(), "  prod  ".into());
        values.insert("address".into(), "public".into());
        values.insert("enable_ssm_console".into(), "false".into());
        values.insert("refresh_interval_secs".into(), "120".into());
        values.insert("bastion".into(), "   ".into());

        let cfg = build_config_from_fields(SourceKind::Aws, &values);
        assert_eq!(
            cfg,
            json!({
                "regions": ["us-east-1", "eu-west-1", "ap-south-1"],
                "profile": "prod",
                "address": "public",
                "enable_ssm_console": false,
                "refresh_interval_secs": 120
            })
        );
    }

    #[test]
    fn build_config_from_fields_omits_empty_and_invalid_values() {
        let mut values = HashMap::new();
        values.insert("regions".into(), " , , ".into());
        values.insert("profile".into(), "".into());
        values.insert("enable_ssm_console".into(), "maybe".into());
        values.insert("refresh_interval_secs".into(), "abc".into());

        let cfg = build_config_from_fields(SourceKind::Aws, &values);
        assert_eq!(cfg, json!({}));
    }

    #[test]
    fn build_config_from_fields_preserves_secret_and_parses_bool_variants() {
        let mut values = HashMap::new();
        values.insert("endpoint".into(), "https://pve.example:8006".into());
        values.insert("token_secret".into(), " s3cr3t! ".into());
        values.insert("password".into(), "   ".into());
        values.insert("include_stopped".into(), "yes".into());
        values.insert("jump_via_hypervisor".into(), "0".into());
        values.insert("refresh_interval_secs".into(), "0".into());

        let cfg = build_config_from_fields(SourceKind::Proxmox, &values);
        assert_eq!(
            cfg,
            json!({
                "endpoint": "https://pve.example:8006",
                "token_secret": " s3cr3t! ",
                "include_stopped": true,
                "jump_via_hypervisor": false,
                "refresh_interval_secs": 0
            })
        );
    }

    #[test]
    fn discover_local_sources_in_is_hermetic_and_never_copies_secrets() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path();

        // ~/.ssh/config
        fs::create_dir_all(home.join(".ssh")).expect("mkdir .ssh");
        fs::write(
            home.join(".ssh/config"),
            "# comment\nHost web-1 web-2\n  HostName 10.0.0.1\nHost *.internal\n  User ops\nHost !bad\nHost web-1\nHost db\n",
        )
        .expect("write ssh config");

        // ~/.aws/config
        fs::create_dir_all(home.join(".aws")).expect("mkdir .aws");
        fs::write(
            home.join(".aws/config"),
            "[default]\nregion = us-east-1\n\n[profile prod]\nregion = eu-west-1\n",
        )
        .expect("write aws config");

        // ~/.config/gcloud
        let gcloud_dir = home.join(".config/gcloud/configurations");
        fs::create_dir_all(&gcloud_dir).expect("mkdir gcloud");
        fs::write(home.join(".config/gcloud/active_config"), "work\n")
            .expect("write active_config");
        fs::write(
            gcloud_dir.join("config_work"),
            "[core]\naccount = dev@example.com\nproject = acme-prod\n",
        )
        .expect("write gcloud config");

        // ~/.azure/azureProfile.json with UTF-8 BOM
        fs::create_dir_all(home.join(".azure")).expect("mkdir .azure");
        fs::write(
            home.join(".azure/azureProfile.json"),
            "\u{feff}{\"subscriptions\":[{\"id\":\"sub-1\",\"name\":\"Dev\",\"isDefault\":false},{\"id\":\"sub-2\",\"name\":\"Prod\",\"isDefault\":true}]}",
        )
        .expect("write azure profile");

        // ~/.kube/config
        fs::create_dir_all(home.join(".kube")).expect("mkdir .kube");
        fs::write(
            home.join(".kube/config"),
            "apiVersion: v1\ncurrent-context: prod-cluster\ncontexts:\n- context:\n    cluster: prod\n  name: prod-cluster\n- context:\n    cluster: staging\n  name: staging\n",
        )
        .expect("write kubeconfig");

        // ~/.config/hcloud/cli.toml (contains a secret token that must NEVER be copied)
        fs::create_dir_all(home.join(".config/hcloud")).expect("mkdir hcloud");
        fs::write(
            home.join(".config/hcloud/cli.toml"),
            "active_context = \"main\"\n[[contexts]]\nname = \"main\"\ntoken = \"SUPER_SECRET_HCLOUD_TOKEN\"\n",
        )
        .expect("write hcloud");

        // ~/.config/doctl/config.yaml (contains a secret token that must NEVER be copied)
        fs::create_dir_all(home.join(".config/doctl")).expect("mkdir doctl");
        fs::write(
            home.join(".config/doctl/config.yaml"),
            "access-token: SUPER_SECRET_DO_TOKEN\n",
        )
        .expect("write doctl");

        let existing = vec![
            make_source("my-ssh", SourceKind::SshConfig, json!({})),
            make_source("aws-prod", SourceKind::Aws, json!({ "profile": "prod" })),
            make_source("ts", SourceKind::Tailscale, json!({})),
            make_source(
                "pve",
                SourceKind::Proxmox,
                json!({ "endpoint": "https://pve.local:8006/" }),
            ),
        ];

        let env = |key: &str| match key {
            "DOCKER_HOST" => Some("unix:///tmp/custom-docker.sock".into()),
            "PVE_ENDPOINT" => Some("https://pve.local:8006".into()),
            "PVE_TOKEN_ID" => Some("root@pam!bssh".into()),
            "PVE_TOKEN_SECRET" => Some("SHOULD_NOT_BE_READ".into()),
            "VSPHERE_ENDPOINT" => Some("https://vcenter.local".into()),
            "VSPHERE_PASSWORD" => Some("SHOULD_NOT_BE_READ".into()),
            _ => None,
        };

        let bins =
            |bin: &str| matches!(bin, "aws" | "tailscale" | "terraform" | "ansible-inventory");

        let found = discover_local_sources_in(Some(home), &existing, env, bins);

        let ssh = found
            .iter()
            .find(|d| d.kind == SourceKind::SshConfig)
            .expect("ssh-config detected");
        assert_eq!(ssh.summary, "~/.ssh/config (3 hosts)");
        assert!(ssh.already_configured);
        assert!(ssh.cli_available);

        let aws_default = found
            .iter()
            .find(|d| d.suggested_name == "aws")
            .expect("aws default detected");
        assert_eq!(aws_default.summary, "AWS profile 'default' (us-east-1)");
        assert!(!aws_default.already_configured);
        assert!(aws_default.cli_available);

        let aws_prod = found
            .iter()
            .find(|d| d.suggested_name == "aws-prod")
            .expect("aws prod detected");
        assert_eq!(
            aws_prod.config,
            json!({ "profile": "prod", "regions": ["eu-west-1"] })
        );
        assert!(aws_prod.already_configured);

        let gcp = found
            .iter()
            .find(|d| d.kind == SourceKind::Gcp)
            .expect("gcp detected");
        assert_eq!(gcp.summary, "GCP project 'acme-prod'");
        assert_eq!(gcp.config, json!({ "project": "acme-prod" }));
        assert!(!gcp.cli_available);

        let azure = found
            .iter()
            .find(|d| d.kind == SourceKind::Azure)
            .expect("azure detected");
        assert_eq!(azure.summary, "Azure subscription 'Prod'");
        assert_eq!(azure.config, json!({ "subscription": "sub-2" }));

        let k8s = found
            .iter()
            .find(|d| d.kind == SourceKind::Kubernetes)
            .expect("k8s detected");
        assert_eq!(
            k8s.summary,
            "Kubernetes context 'prod-cluster' (2 contexts)"
        );
        assert_eq!(
            k8s.config,
            json!({ "profile": "prod-cluster", "mode": "nodes" })
        );

        let hetzner = found
            .iter()
            .find(|d| d.kind == SourceKind::Hetzner)
            .expect("hetzner detected");
        assert_eq!(hetzner.summary, "Hetzner CLI context 'main'");
        assert_eq!(hetzner.config, json!({}));

        let do_src = found
            .iter()
            .find(|d| d.kind == SourceKind::DigitalOcean)
            .expect("digitalocean detected");
        assert_eq!(do_src.config, json!({}));

        let docker = found
            .iter()
            .find(|d| d.kind == SourceKind::Docker)
            .expect("docker detected");
        assert_eq!(
            docker.config,
            json!({ "socket": "unix:///tmp/custom-docker.sock" })
        );

        let pve = found
            .iter()
            .find(|d| d.kind == SourceKind::Proxmox)
            .expect("proxmox detected");
        assert_eq!(
            pve.config,
            json!({
                "endpoint": "https://pve.local:8006",
                "auth_mode": "token",
                "token_id": "root@pam!bssh",
                "token_secret": "env:PVE_TOKEN_SECRET"
            })
        );
        assert!(pve.already_configured);

        let vmware = found
            .iter()
            .find(|d| d.kind == SourceKind::Vmware)
            .expect("vmware detected");
        assert_eq!(
            vmware.config,
            json!({
                "endpoint": "https://vcenter.local",
                "password": "env:VSPHERE_PASSWORD"
            })
        );
        assert!(!vmware.already_configured);

        let ts = found
            .iter()
            .find(|d| d.kind == SourceKind::Tailscale)
            .expect("tailscale detected");
        assert!(ts.already_configured);
        assert!(ts.cli_available);

        assert!(found.iter().any(|d| d.kind == SourceKind::Ansible));
        assert!(found.iter().any(|d| d.kind == SourceKind::Terraform));

        // Global secret leak guard across all serialized outputs.
        let serialized = serde_json::to_string(&found).expect("serialize detected");
        assert!(!serialized.contains("SUPER_SECRET_HCLOUD_TOKEN"));
        assert!(!serialized.contains("SUPER_SECRET_DO_TOKEN"));
        assert!(!serialized.contains("SHOULD_NOT_BE_READ"));
    }

    #[test]
    fn discover_podman_socket_via_xdg_runtime_dir() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let podman_dir = tmp.path().join("podman");
        fs::create_dir_all(&podman_dir).expect("mkdir podman");
        let sock_path = podman_dir.join("podman.sock");
        fs::write(&sock_path, "").expect("touch podman.sock");

        let xdg = tmp.path().display().to_string();
        let found = discover_local_sources_in(
            None,
            &[],
            |key| (key == "XDG_RUNTIME_DIR").then(|| xdg.clone()),
            no_bins,
        );

        let podman = found
            .iter()
            .find(|d| d.suggested_name == "podman")
            .expect("podman detected");
        assert_eq!(podman.summary, "Local Podman socket");
        assert_eq!(
            podman.config,
            json!({ "socket": sock_path.display().to_string() })
        );
        assert!(!podman.already_configured);

        let existing = vec![make_source("local-docker", SourceKind::Docker, json!({}))];
        let found_after = discover_local_sources_in(
            None,
            &existing,
            |key| (key == "XDG_RUNTIME_DIR").then(|| xdg.clone()),
            no_bins,
        );
        let podman_after = found_after
            .iter()
            .find(|d| d.suggested_name == "podman")
            .expect("podman still detected");
        assert!(podman_after.already_configured);
    }

    #[test]
    fn discover_cli_fallback_when_no_files_exist() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let found = discover_local_sources_in(Some(tmp.path()), &[], no_env, |bin| {
            matches!(
                bin,
                "aws" | "gcloud" | "az" | "kubectl" | "hcloud" | "doctl"
            )
        });

        for kind in [
            SourceKind::Aws,
            SourceKind::Gcp,
            SourceKind::Azure,
            SourceKind::Kubernetes,
            SourceKind::Hetzner,
            SourceKind::DigitalOcean,
        ] {
            let entry = found
                .iter()
                .find(|d| d.kind == kind)
                .unwrap_or_else(|| panic!("expected CLI fallback for {kind}"));
            assert!(entry.cli_available);
            assert!(!entry.already_configured);
        }
    }
}
