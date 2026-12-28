//! Unified provider form schema, source test result, and strictly local
//! auto-discovery for inventory sources.
//!
//! Discovery is intentionally local-only: it performs zero network calls and
//! spawns zero subprocesses. It inspects well-known config files, local
//! container sockets, non-secret environment hints, and `$PATH` entries.

mod forms_cloud;
mod forms_infra;
mod forms_misc;
mod local_scan;
mod local_scan_infra;
mod local_scan_providers;
mod types;

pub use self::forms_misc::{build_config_from_fields, secret_fields_for};
pub use self::local_scan::{discover_local_sources, discover_local_sources_in, which_in_path};
pub use self::types::{
    DetectedSource, ProviderCategory, ProviderFieldKind, ProviderFieldSpec, ProviderFormSpec,
    SelectOption, SourceTestResult, all_provider_form_specs,
};

use crate::models::SourceKind;

/// Return the single-source-of-truth form schema for `kind`.
pub fn provider_form_spec(kind: SourceKind) -> ProviderFormSpec {
    match kind {
        SourceKind::Proxmox => forms_infra::proxmox_spec(),
        SourceKind::Vmware => forms_infra::vmware_spec(),
        SourceKind::Hetzner => forms_cloud::hetzner_spec(),
        SourceKind::DigitalOcean => forms_cloud::digital_ocean_spec(),
        SourceKind::Aws => forms_cloud::aws_spec(),
        SourceKind::Gcp => forms_cloud::gcp_spec(),
        SourceKind::Azure => forms_cloud::azure_spec(),
        SourceKind::Kubernetes => forms_cloud::kubernetes_spec(),
        SourceKind::Docker => forms_misc::docker_spec(),
        SourceKind::Tailscale => forms_misc::tailscale_spec(),
        SourceKind::SshConfig => forms_misc::ssh_config_spec(),
        SourceKind::Ansible => forms_misc::ansible_spec(),
        SourceKind::Terraform => forms_misc::terraform_spec(),
        SourceKind::Team => forms_misc::team_spec(),
    }
}

#[cfg(test)]
mod tests;
