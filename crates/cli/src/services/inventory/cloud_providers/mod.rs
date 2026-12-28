//! Additional cloud & infrastructure inventory providers:
//! Terraform state, Kubernetes nodes/pods, Azure VMs, Hetzner Cloud, and DigitalOcean.

mod azure;
mod digitalocean;
mod hetzner;
mod kubernetes;
mod terraform;

#[cfg(test)]
pub(super) use self::azure::parse_azure_vms;
#[cfg(test)]
pub(super) use self::digitalocean::parse_do_droplets;
#[cfg(test)]
pub(super) use self::hetzner::parse_hetzner_servers;
#[cfg(test)]
pub(super) use self::kubernetes::{parse_k8s_nodes, parse_k8s_pods};
#[cfg(test)]
pub(super) use self::terraform::parse_terraform_state;

use super::secrets::SourceSecretStore;
use crate::models::Source;
use anyhow::Result;
use std::time::Duration;
use zeroize::Zeroizing;

pub(super) const HTTP_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const MAX_PAGES: u32 = 200;

pub struct TerraformProvider;
pub struct KubernetesProvider;
pub struct AzureProvider;
pub struct HetznerProvider;
pub struct DigitalOceanProvider;

pub(super) fn resolve_api_token(
    source: &Source,
    env_fallback: &str,
) -> Result<Option<Zeroizing<String>>> {
    if let Some(token) =
        SourceSecretStore::new().resolve_config_secret(source.id, &source.config, "api_token")?
        && !token.as_str().trim().is_empty()
    {
        return Ok(Some(Zeroizing::new(token.as_str().trim().to_owned())));
    }
    if let Ok(env_val) = std::env::var(env_fallback) {
        let trimmed = env_val.trim();
        if !trimmed.is_empty() {
            return Ok(Some(Zeroizing::new(trimmed.to_owned())));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
