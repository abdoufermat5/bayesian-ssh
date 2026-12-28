use super::provider_form_spec;
use crate::models::SourceKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;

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

// ---------------------------------------------------------------------------
// Form field builder helpers
// ---------------------------------------------------------------------------

impl ProviderFieldSpec {
    pub(super) fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub(super) fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }

    pub(super) fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    pub(super) fn default_value(mut self, value: &str) -> Self {
        self.default_value = value.into();
        self
    }

    pub(super) fn auth_group(mut self, group: &str) -> Self {
        self.auth_group = Some(group.into());
        self
    }
}

pub(super) fn field(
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

pub(super) fn select_field(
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

pub(super) fn tls_mode_field() -> ProviderFieldSpec {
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

pub(super) fn tls_advanced_fields() -> Vec<ProviderFieldSpec> {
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

pub(super) fn preferred_network_fields() -> Vec<ProviderFieldSpec> {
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

pub(super) fn jump_via_hypervisor_field() -> ProviderFieldSpec {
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

pub(super) fn default_user_field() -> ProviderFieldSpec {
    field(
        "user",
        "Default SSH User",
        "",
        "Override the default SSH username for discovered hosts.",
        ProviderFieldKind::Text,
    )
    .advanced()
}

pub(super) fn common_ssh_advanced_fields() -> Vec<ProviderFieldSpec> {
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

pub(super) fn refresh_interval_field() -> ProviderFieldSpec {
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

pub(super) fn parse_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Some(true),
        "false" | "0" | "no" | "off" => Some(false),
        _ => None,
    }
}
