use super::types::{
    ProviderCategory, ProviderFieldKind, ProviderFormSpec, common_ssh_advanced_fields, field,
    jump_via_hypervisor_field, preferred_network_fields, refresh_interval_field, select_field,
    tls_advanced_fields, tls_mode_field,
};
use crate::models::SourceKind;

pub(super) fn proxmox_spec() -> ProviderFormSpec {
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
        kind: SourceKind::Proxmox,
        display_name: "Proxmox VE".into(),
        short_badge: "PVE".into(),
        category: ProviderCategory::Hypervisor,
        description: "Cluster-aware QEMU VMs and LXC containers via Proxmox VE REST API.".into(),
        requires_cli: None,
        supports_tls: true,
        supports_jump_via_hypervisor: true,
        fields,
    }
}

pub(super) fn vmware_spec() -> ProviderFormSpec {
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
        kind: SourceKind::Vmware,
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
