//! Interactive CLI console transport for out-of-band hypervisor consoles,
//! container exec sessions, Kubernetes pod shells, and AWS SSM sessions.
//!
//! Supported URI schemes:
//! - `pve://<node>/<lxc|qemu>/<vmid>[?serial=<dev>]`
//! - `vsphere://<host>/<vm-id>[?mode=serial|webmks]`
//! - `docker://<ssh_host>/<container>[?shell=<sh>&user=<user>]`
//! - `docker://<container>[?shell=<sh>&user=<user>&socket=<sock>]`
//! - `k8s://<namespace>/<pod>` or `k8s://<context>/<namespace>/<pod>/<container>`
//! - `ssm://<region>/<instance-id>` or `ssm://<instance-id>[?region=<region>]`

use crate::services::transport::docker_exec::DockerExecTarget;
use crate::services::transport::k8s_exec::K8sExecTarget;
use crate::services::transport::proxmox_termproxy::ProxmoxConsoleTarget;
use crate::services::transport::vmware_console::VmwareConsoleTarget;
use anyhow::{Result, anyhow, bail};

mod providers;
mod pty;

pub use pty::run_console_session;

/// Parsed destination for [`run_console_session`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsoleRoute {
    Proxmox(ProxmoxConsoleTarget),
    Vmware(VmwareConsoleTarget),
    DockerRemote {
        ssh_host: String,
        container: String,
        shell: Option<String>,
        user: Option<String>,
    },
    DockerLocal(DockerExecTarget),
    Kubernetes(K8sExecTarget),
    AwsSsm {
        region: Option<String>,
        instance_id: String,
    },
}

/// Parse a console URI into a concrete [`ConsoleRoute`].
pub fn parse_console_route(uri: &str) -> Result<ConsoleRoute> {
    let trimmed = uri.trim();
    if trimmed.starts_with("pve://") {
        let target = ProxmoxConsoleTarget::parse(trimmed)?;
        return Ok(ConsoleRoute::Proxmox(target));
    }
    if trimmed.starts_with("vsphere://") {
        let target = VmwareConsoleTarget::parse(trimmed)?;
        return Ok(ConsoleRoute::Vmware(target));
    }
    if trimmed.starts_with("docker://") {
        let target = DockerExecTarget::parse(trimmed)?;
        return match target.ssh_host {
            Some(ssh_host) => Ok(ConsoleRoute::DockerRemote {
                ssh_host,
                container: target.container,
                shell: target.shell,
                user: target.user,
            }),
            None => Ok(ConsoleRoute::DockerLocal(target)),
        };
    }
    if trimmed.starts_with("k8s://") {
        let target = K8sExecTarget::parse(trimmed)?;
        return Ok(ConsoleRoute::Kubernetes(target));
    }
    if trimmed.starts_with("ssm://") {
        return parse_ssm_route(trimmed);
    }
    bail!(
        "unsupported console URI '{trimmed}'; expected pve://, vsphere://, docker://, k8s://, or ssm://"
    )
}

fn parse_ssm_route(uri: &str) -> Result<ConsoleRoute> {
    let rest = uri
        .strip_prefix("ssm://")
        .ok_or_else(|| anyhow!("invalid SSM URI '{uri}': expected 'ssm://' scheme"))?;
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };

    let parts: Vec<&str> = path
        .trim_matches('/')
        .split('/')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .collect();

    let (mut region, instance_id) = match parts.as_slice() {
        [region, instance] => (Some((*region).to_string()), (*instance).to_string()),
        [instance] => (None, (*instance).to_string()),
        _ => bail!(
            "invalid SSM console URI '{uri}': expected 'ssm://<region>/<instance>' or 'ssm://<instance>[?region=<region>]'"
        ),
    };

    if let Some(q) = query {
        for pair in q.split('&') {
            if let Some((k, v)) = pair.split_once('=')
                && k == "region"
                && !v.trim().is_empty()
                && region.is_none()
            {
                region = Some(v.trim().to_string());
            }
        }
    }

    Ok(ConsoleRoute::AwsSsm {
        region,
        instance_id,
    })
}

#[cfg(test)]
mod tests;
