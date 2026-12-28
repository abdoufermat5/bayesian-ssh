use super::types::{
    ProviderCategory, ProviderFieldKind, ProviderFormSpec, common_ssh_advanced_fields, field,
    refresh_interval_field, select_field,
};
use crate::models::SourceKind;

pub(super) fn hetzner_spec() -> ProviderFormSpec {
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
        kind: SourceKind::Hetzner,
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

pub(super) fn digital_ocean_spec() -> ProviderFormSpec {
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
        kind: SourceKind::DigitalOcean,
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

pub(super) fn aws_spec() -> ProviderFormSpec {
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
        kind: SourceKind::Aws,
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

pub(super) fn gcp_spec() -> ProviderFormSpec {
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
        kind: SourceKind::Gcp,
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

pub(super) fn azure_spec() -> ProviderFormSpec {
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
        kind: SourceKind::Azure,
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

pub(super) fn kubernetes_spec() -> ProviderFormSpec {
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
        kind: SourceKind::Kubernetes,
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
