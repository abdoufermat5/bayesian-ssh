use super::super::parsers::{ClusterNodeResource, ClusterStatusInfo};
use super::super::{ClusterVmResource, ProxmoxConfig};
use crate::models::{DiscoveredHost, ProviderMeta};

pub(in crate::services::inventory::proxmox) fn build_node_discovered_host(
    cfg: &ProxmoxConfig,
    node: &ClusterNodeResource,
    status: &ClusterStatusInfo,
    endpoint_host: Option<&str>,
) -> DiscoveredHost {
    let node_ip = status
        .node_ips
        .get(&node.node)
        .cloned()
        .or_else(|| endpoint_host.map(str::to_owned));
    let host = node_ip.clone().unwrap_or_else(|| node.node.clone());

    let mut tags = vec![
        "proxmox".to_string(),
        "node".to_string(),
        format!("node:{}", node.node),
        format!("status:{}", node.status),
    ];
    if let Some(ref cluster) = status.cluster_name {
        tags.push(format!("cluster:{cluster}"));
    }

    DiscoveredHost {
        external_id: format!("node:{}", node.node),
        name: node.node.clone(),
        host,
        user: cfg.default_user.clone(),
        tags,
        console_uri: Some(format!("pve://{}/node", node.node)),
        provider_meta: Some(ProviderMeta {
            provider: Some("proxmox".to_string()),
            cluster: status.cluster_name.clone(),
            node: Some(node.node.clone()),
            node_host: node_ip,
            resource_kind: Some("node".to_string()),
            resource_id: Some(node.node.clone()),
            status: Some(node.status.clone()),
            pool: None,
            cpus: node.cpus,
            memory_mb: node.memory_mb,
            jump_via_hypervisor: false,
        }),
        ..Default::default()
    }
}

pub(in crate::services::inventory::proxmox) fn build_vm_discovered_host(
    cfg: &ProxmoxConfig,
    vm: &ClusterVmResource,
    discovered_ip: Option<String>,
    status: &ClusterStatusInfo,
    endpoint_host: Option<&str>,
) -> DiscoveredHost {
    let console_uri = format!("pve://{}/{}/{}", vm.node, vm.kind, vm.vmid);
    let host = discovered_ip.unwrap_or_else(|| console_uri.clone());
    let node_host = status
        .node_ips
        .get(&vm.node)
        .cloned()
        .or_else(|| endpoint_host.map(str::to_owned));

    let mut tags = vec![
        "proxmox".to_string(),
        vm.kind.as_str().to_string(),
        format!("node:{}", vm.node),
        format!("status:{}", vm.status),
    ];
    if let Some(ref cluster) = status.cluster_name {
        tags.push(format!("cluster:{cluster}"));
    }
    if let Some(ref pool) = vm.pool {
        tags.push(format!("pool:{pool}"));
    }
    tags.extend(vm.tags.iter().cloned());

    DiscoveredHost {
        external_id: format!("{}:{}", vm.kind, vm.vmid),
        name: vm.name.clone(),
        host,
        user: cfg.default_user.clone(),
        tags,
        console_uri: Some(console_uri),
        provider_meta: Some(ProviderMeta {
            provider: Some("proxmox".to_string()),
            cluster: status.cluster_name.clone(),
            node: Some(vm.node.clone()),
            node_host,
            resource_kind: Some(vm.kind.as_str().to_string()),
            resource_id: Some(vm.vmid.to_string()),
            status: Some(vm.status.clone()),
            pool: vm.pool.clone(),
            cpus: vm.cpus,
            memory_mb: vm.memory_mb,
            jump_via_hypervisor: cfg.jump_via_hypervisor,
        }),
        ..Default::default()
    }
}
