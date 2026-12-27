//! `bssh source` subcommands.

use clap::{Args, Subcommand};

/// Flags accepted by `bssh source add`.
#[derive(Args, Debug, Clone, Default)]
pub struct SourceAddArgs {
    /// Unique name for this source
    pub name: String,
    /// Source kind: ssh-config, ansible, tailscale, aws, gcp, azure, terraform, kubernetes, hetzner, digitalocean, proxmox, vmware, or docker
    pub kind: String,
    /// Path to the SSH config file, Terraform state, or Docker socket
    #[arg(long, value_name = "FILE")]
    pub path: Option<String>,
    /// Path to the Ansible inventory file (ansible only, required)
    #[arg(long, value_name = "FILE")]
    pub inventory: Option<String>,
    /// AWS profile or Kubernetes context to use
    #[arg(long, value_name = "PROFILE")]
    pub profile: Option<String>,
    /// AWS region to scan (aws only, repeatable or comma-separated)
    #[arg(long, value_name = "REGION", value_delimiter = ',')]
    pub region: Vec<String>,
    /// Address mode (private/public/dns/internal/external) or compat endpoint/ssh_host
    #[arg(long, value_name = "MODE")]
    pub address: Option<String>,
    /// API endpoint URL (proxmox, vmware)
    #[arg(long, value_name = "URL")]
    pub endpoint: Option<String>,
    /// GCP project id (gcp only, required)
    #[arg(long, value_name = "PROJECT")]
    pub project: Option<String>,
    /// Default SSH username for discovered hosts
    #[arg(long, value_name = "USER")]
    pub user: Option<String>,
    /// Bastion/jump host applied to discovered connections
    #[arg(long, value_name = "HOST")]
    pub bastion: Option<String>,
    /// Username for the bastion host
    #[arg(long, value_name = "USER")]
    pub bastion_user: Option<String>,
    /// Include offline peers (tailscale only)
    #[arg(long)]
    pub include_offline: bool,
    /// API token ID (proxmox token auth, e.g. root@pam!bssh)
    #[arg(long, value_name = "ID")]
    pub token_id: Option<String>,
    /// API token secret (proxmox; omit on TTY to be prompted securely)
    #[arg(long, value_name = "SECRET")]
    pub token_secret: Option<String>,
    /// API token (hetzner, digitalocean; omit on TTY to be prompted securely)
    #[arg(long, value_name = "TOKEN")]
    pub api_token: Option<String>,
    /// API username (proxmox ticket auth, vmware)
    #[arg(long, value_name = "USER")]
    pub username: Option<String>,
    /// API password (proxmox ticket auth, vmware; omit on TTY to be prompted securely)
    #[arg(long, value_name = "PASS")]
    pub password: Option<String>,
    /// TLS verification mode: verify, pin, custom_ca, or insecure
    #[arg(
        long,
        value_name = "MODE",
        value_parser = ["verify", "pin", "custom_ca", "insecure"]
    )]
    pub tls_mode: Option<String>,
    /// Path to a custom PEM CA certificate bundle (tls_mode=custom_ca)
    #[arg(long, value_name = "FILE")]
    pub ca_cert: Option<String>,
    /// Pinned leaf certificate SHA-256 fingerprint (tls_mode=pin)
    #[arg(long, value_name = "SHA256")]
    pub cert_fingerprint: Option<String>,
    /// Skip TLS certificate verification (shorthand for --tls-mode insecure)
    #[arg(long)]
    pub insecure_tls: bool,
    /// Restrict discovery to a single cluster node (proxmox)
    #[arg(long, value_name = "NODE")]
    pub node_filter: Option<String>,
    /// Include stopped/powered-off guests or containers (proxmox, vmware, docker)
    #[arg(long)]
    pub include_stopped: bool,
    /// Prefer guest IPs matching this CIDR block (proxmox, vmware)
    #[arg(long, value_name = "CIDR")]
    pub preferred_cidr: Option<String>,
    /// Prefer guest IPs reported on this interface name (proxmox, vmware)
    #[arg(long, value_name = "IFACE")]
    pub preferred_interface: Option<String>,
    /// Use the hypervisor host as a jump host for discovered guests (proxmox, vmware)
    #[arg(long)]
    pub jump_via_hypervisor: bool,
    /// Kubernetes discovery mode: nodes, pods, or both
    #[arg(
        long,
        value_name = "MODE",
        value_parser = ["nodes", "pods", "both"]
    )]
    pub k8s_mode: Option<String>,
    /// Kubernetes namespace filter for pod discovery
    #[arg(long, value_name = "NS")]
    pub namespace: Option<String>,
    /// Kubernetes label selector expression
    #[arg(long, value_name = "SELECTOR")]
    pub label_selector: Option<String>,
    /// Azure subscription ID
    #[arg(long, value_name = "SUB")]
    pub subscription: Option<String>,
    /// Azure resource group filter
    #[arg(long, value_name = "RG")]
    pub resource_group: Option<String>,
    /// Enable AWS SSM Session Manager console URIs (aws)
    #[arg(long)]
    pub enable_ssm: bool,
    /// Enable GCP Identity-Aware Proxy tunneling (gcp)
    #[arg(long)]
    pub enable_iap: bool,
    /// Background refresh interval in seconds (0 disables automatic refresh)
    #[arg(long, value_name = "SECS")]
    pub refresh_interval: Option<u64>,
    /// Skip the automatic initial sync after adding the source
    #[arg(long)]
    pub no_sync: bool,
}

/// Flags accepted by `bssh source edit`.
#[derive(Args, Debug, Clone, Default)]
pub struct SourceEditArgs {
    /// Name or ID of the source to edit
    pub name: String,
    /// Update API endpoint URL (proxmox, vmware)
    #[arg(long, value_name = "URL")]
    pub endpoint: Option<String>,
    /// Update API token ID (proxmox)
    #[arg(long, value_name = "ID")]
    pub token_id: Option<String>,
    /// Update API token secret (proxmox; stored in secret store)
    #[arg(long, value_name = "SECRET")]
    pub token_secret: Option<String>,
    /// Update API token (hetzner, digitalocean; stored in secret store)
    #[arg(long, value_name = "TOKEN")]
    pub api_token: Option<String>,
    /// Update API username (proxmox, vmware)
    #[arg(long, value_name = "USER")]
    pub username: Option<String>,
    /// Update API password (proxmox, vmware; stored in secret store)
    #[arg(long, value_name = "PASS")]
    pub password: Option<String>,
    /// TLS verification mode: verify, pin, custom_ca, or insecure
    #[arg(
        long,
        value_name = "MODE",
        value_parser = ["verify", "pin", "custom_ca", "insecure"]
    )]
    pub tls_mode: Option<String>,
    /// Path to a custom PEM CA certificate bundle (tls_mode=custom_ca)
    #[arg(long, value_name = "FILE")]
    pub ca_cert: Option<String>,
    /// Pinned leaf certificate SHA-256 fingerprint (tls_mode=pin)
    #[arg(long, value_name = "SHA256")]
    pub cert_fingerprint: Option<String>,
    /// Update default SSH username for discovered hosts
    #[arg(long, value_name = "USER")]
    pub user: Option<String>,
    /// Update bastion/jump host applied to discovered connections
    #[arg(long, value_name = "HOST")]
    pub bastion: Option<String>,
    /// Update username for the bastion host
    #[arg(long, value_name = "USER")]
    pub bastion_user: Option<String>,
    /// Set whether to jump via the hypervisor host (true/false)
    #[arg(long, value_name = "BOOL")]
    pub jump_via_hypervisor: Option<bool>,
    /// Update preferred guest IP CIDR block (proxmox, vmware)
    #[arg(long, value_name = "CIDR")]
    pub preferred_cidr: Option<String>,
    /// Update cluster node filter (proxmox)
    #[arg(long, value_name = "NODE")]
    pub node_filter: Option<String>,
    /// Update background refresh interval in seconds (0 disables automatic refresh)
    #[arg(long, value_name = "SECS")]
    pub refresh_interval: Option<u64>,
}

#[derive(Subcommand)]
pub enum SourceCommands {
    /// Register a new inventory source (and sync it immediately unless --no-sync)
    Add(Box<SourceAddArgs>),
    /// List configured sources and their host counts
    List,
    /// Detect local configs and CLIs that can be added as inventory sources (no network)
    Discover {
        /// Enable and sync a detected source by suggested name/kind, or "all"
        #[arg(long, value_name = "NAME_OR_ALL")]
        enable: Option<String>,
    },
    /// Test connectivity and credentials for a configured source
    Test {
        /// Name or ID of the source to test
        name: String,
    },
    /// Update configuration or credentials for an existing source
    Edit(Box<SourceEditArgs>),
    /// Reconcile a source's hosts with the connection database
    Sync {
        /// Source to sync (omit with --all)
        name: Option<String>,
        /// Sync every configured source, continuing after failures
        #[arg(short = 'a', long, conflicts_with = "name")]
        all: bool,
        /// Print the planned changes without writing anything
        #[arg(long)]
        dry_run: bool,
        /// Delete hosts that have been stale for longer than --prune-after days
        #[arg(long)]
        prune: bool,
        /// Age in days before a stale host is pruned (default: 30)
        #[arg(long, value_name = "DAYS")]
        prune_after: Option<u32>,
    },
    /// Remove a source, keeping or deleting its connections
    Remove {
        /// Name of the source to remove
        name: String,
        /// Delete the connections owned by the source instead of detaching them
        #[arg(long)]
        delete_hosts: bool,
        /// Skip the confirmation prompt
        #[arg(short = 'f', long)]
        force: bool,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::parser::{Cli, Commands};
    use clap::Parser;

    #[test]
    fn source_add_parses_all_provider_flags() {
        let cli = Cli::try_parse_from([
            "bssh",
            "source",
            "add",
            "pve-home",
            "proxmox",
            "--endpoint",
            "https://pve.local:8006",
            "--token-id",
            "root@pam!bssh",
            "--token-secret",
            "secret-val",
            "--tls-mode",
            "pin",
            "--cert-fingerprint",
            "AA:BB",
            "--node-filter",
            "pve-01",
            "--include-stopped",
            "--preferred-cidr",
            "10.0.0.0/24",
            "--preferred-interface",
            "eth0",
            "--jump-via-hypervisor",
            "--refresh-interval",
            "300",
            "--no-sync",
        ])
        .unwrap();
        let Some(Commands::Source {
            command: SourceCommands::Add(args),
        }) = cli.command
        else {
            panic!("expected source add");
        };
        assert_eq!(args.name, "pve-home");
        assert_eq!(args.kind, "proxmox");
        assert_eq!(args.endpoint.as_deref(), Some("https://pve.local:8006"));
        assert_eq!(args.token_id.as_deref(), Some("root@pam!bssh"));
        assert_eq!(args.tls_mode.as_deref(), Some("pin"));
        assert!(args.include_stopped);
        assert!(args.jump_via_hypervisor);
        assert_eq!(args.refresh_interval, Some(300));
        assert!(args.no_sync);
    }

    #[test]
    fn source_add_parses_k8s_azure_aws_gcp_flags() {
        let k8s = Cli::try_parse_from([
            "bssh",
            "source",
            "add",
            "prod-k8s",
            "kubernetes",
            "--k8s-mode",
            "pods",
            "--namespace",
            "apps",
            "--label-selector",
            "tier=web",
        ])
        .unwrap();
        assert!(matches!(
            k8s.command,
            Some(Commands::Source { command: SourceCommands::Add(a) })
                if a.k8s_mode.as_deref() == Some("pods")
                    && a.namespace.as_deref() == Some("apps")
                    && a.label_selector.as_deref() == Some("tier=web")
        ));

        let az = Cli::try_parse_from([
            "bssh",
            "source",
            "add",
            "az-prod",
            "azure",
            "--subscription",
            "sub-123",
            "--resource-group",
            "rg-prod",
        ])
        .unwrap();
        assert!(matches!(
            az.command,
            Some(Commands::Source { command: SourceCommands::Add(a) })
                if a.subscription.as_deref() == Some("sub-123")
                    && a.resource_group.as_deref() == Some("rg-prod")
        ));

        let aws = Cli::try_parse_from([
            "bssh",
            "source",
            "add",
            "aws-prod",
            "aws",
            "--region",
            "us-east-1",
            "--enable-ssm",
        ])
        .unwrap();
        assert!(matches!(
            aws.command,
            Some(Commands::Source { command: SourceCommands::Add(a) }) if a.enable_ssm
        ));

        let gcp = Cli::try_parse_from([
            "bssh",
            "source",
            "add",
            "gcp-prod",
            "gcp",
            "--project",
            "my-proj",
            "--enable-iap",
        ])
        .unwrap();
        assert!(matches!(
            gcp.command,
            Some(Commands::Source { command: SourceCommands::Add(a) }) if a.enable_iap
        ));

        assert!(
            Cli::try_parse_from([
                "bssh",
                "source",
                "add",
                "bad-tls",
                "proxmox",
                "--tls-mode",
                "bogus"
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "bssh",
                "source",
                "add",
                "bad-k8s",
                "kubernetes",
                "--k8s-mode",
                "services"
            ])
            .is_err()
        );
    }

    #[test]
    fn source_discover_test_and_edit_parse() {
        let discover =
            Cli::try_parse_from(["bssh", "source", "discover", "--enable", "all"]).unwrap();
        assert!(matches!(
            discover.command,
            Some(Commands::Source { command: SourceCommands::Discover { enable: Some(e) } })
                if e == "all"
        ));

        let test_cmd = Cli::try_parse_from(["bssh", "source", "test", "pve-home"]).unwrap();
        assert!(matches!(
            test_cmd.command,
            Some(Commands::Source { command: SourceCommands::Test { name } }) if name == "pve-home"
        ));

        let edit = Cli::try_parse_from([
            "bssh",
            "source",
            "edit",
            "pve-home",
            "--tls-mode",
            "pin",
            "--cert-fingerprint",
            "00:11",
            "--jump-via-hypervisor",
            "true",
            "--refresh-interval",
            "120",
        ])
        .unwrap();
        let Some(Commands::Source {
            command: SourceCommands::Edit(args),
        }) = edit.command
        else {
            panic!("expected source edit");
        };
        assert_eq!(args.name, "pve-home");
        assert_eq!(args.tls_mode.as_deref(), Some("pin"));
        assert_eq!(args.cert_fingerprint.as_deref(), Some("00:11"));
        assert_eq!(args.jump_via_hypervisor, Some(true));
        assert_eq!(args.refresh_interval, Some(120));
    }
}
