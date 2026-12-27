//! `bssh source`: inventory sources and reconciling their hosts into the
//! connection database.

mod handlers;
#[cfg(test)]
mod tests;

use crate::cli::SourceCommands;
use crate::cli::parser::{SourceAddArgs, SourceEditArgs};
use crate::config::AppConfig;
use crate::database::Database;
use anyhow::{Result, bail};
use handlers::{add, discover, edit, list, remove, sync_sources, test_source};

/// Age in days after which `source sync --prune` deletes a stale host; the
/// documented default of `--prune-after`.
const DEFAULT_PRUNE_DAYS: u32 = 30;

/// Which Tailscale peers `source add` imports.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum PeerScope {
    /// Only peers that are online right now.
    #[default]
    Online,
    /// Online peers and offline ones too (`--include-offline`).
    IncludeOffline,
}

/// What `source add` was told, one field per flag.
#[derive(Default)]
pub(super) struct AddRequest {
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) path: Option<String>,
    pub(super) inventory: Option<String>,
    pub(super) profile: Option<String>,
    pub(super) region: Vec<String>,
    pub(super) address: Option<String>,
    pub(super) endpoint: Option<String>,
    pub(super) project: Option<String>,
    pub(super) user: Option<String>,
    pub(super) bastion: Option<String>,
    pub(super) bastion_user: Option<String>,
    pub(super) peers: PeerScope,
    pub(super) token_id: Option<String>,
    pub(super) token_secret: Option<String>,
    pub(super) api_token: Option<String>,
    pub(super) username: Option<String>,
    pub(super) password: Option<String>,
    pub(super) tls_mode: Option<String>,
    pub(super) ca_cert: Option<String>,
    pub(super) cert_fingerprint: Option<String>,
    pub(super) insecure_tls: bool,
    pub(super) node_filter: Option<String>,
    pub(super) include_stopped: bool,
    pub(super) preferred_cidr: Option<String>,
    pub(super) preferred_interface: Option<String>,
    pub(super) jump_via_hypervisor: bool,
    pub(super) k8s_mode: Option<String>,
    pub(super) namespace: Option<String>,
    pub(super) label_selector: Option<String>,
    pub(super) subscription: Option<String>,
    pub(super) resource_group: Option<String>,
    pub(super) enable_ssm: bool,
    pub(super) enable_iap: bool,
    pub(super) refresh_interval: Option<u64>,
    pub(super) no_sync: bool,
}

impl From<SourceAddArgs> for AddRequest {
    fn from(a: SourceAddArgs) -> Self {
        let peers = if a.include_offline {
            PeerScope::IncludeOffline
        } else {
            PeerScope::Online
        };
        Self {
            name: a.name,
            kind: a.kind,
            path: a.path,
            inventory: a.inventory,
            profile: a.profile,
            region: a.region,
            address: a.address,
            endpoint: a.endpoint,
            project: a.project,
            user: a.user,
            bastion: a.bastion,
            bastion_user: a.bastion_user,
            peers,
            token_id: a.token_id,
            token_secret: a.token_secret,
            api_token: a.api_token,
            username: a.username,
            password: a.password,
            tls_mode: a.tls_mode,
            ca_cert: a.ca_cert,
            cert_fingerprint: a.cert_fingerprint,
            insecure_tls: a.insecure_tls,
            node_filter: a.node_filter,
            include_stopped: a.include_stopped,
            preferred_cidr: a.preferred_cidr,
            preferred_interface: a.preferred_interface,
            jump_via_hypervisor: a.jump_via_hypervisor,
            k8s_mode: a.k8s_mode,
            namespace: a.namespace,
            label_selector: a.label_selector,
            subscription: a.subscription,
            resource_group: a.resource_group,
            enable_ssm: a.enable_ssm,
            enable_iap: a.enable_iap,
            refresh_interval: a.refresh_interval,
            no_sync: a.no_sync,
        }
    }
}

/// What `source edit` was asked to change.
pub(super) type EditRequest = SourceEditArgs;

/// The sources one `source sync` run covers.
pub(super) enum Selection {
    /// A single named source; its failure aborts the run.
    Named(String),
    /// Every configured source; failures are collected and reported.
    All,
}

/// What `source sync` does with the plan it computes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SyncMode {
    /// Print the plan and write nothing.
    Preview,
    /// Write the plan; `prune_after` is `Some` when stale hosts are deleted.
    Apply { prune_after: Option<u32> },
}

/// What happens to a removed source's connections.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hosts {
    /// Keep the connections, without a source.
    Detach,
    /// Delete the connections with the source.
    Delete,
}

/// Whether `source remove` asks before acting.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Confirmation {
    /// Ask first.
    Ask,
    /// `--force`: act without asking.
    Skip,
}

/// The arguments of `bssh source remove`.
pub(super) struct RemoveRequest {
    pub(super) name: String,
    pub(super) hosts: Hosts,
    pub(super) confirmation: Confirmation,
}

/// The arguments of `bssh source sync`.
pub(super) struct SyncRequest {
    pub(super) selection: Selection,
    pub(super) mode: SyncMode,
}

/// Runs `bssh source <command>`.
///
/// # Errors
/// Fails when a source cannot be added, edited, discovered, tested, synced, or
/// removed; the message names the offending source, kind, or flag.
pub async fn execute(command: SourceCommands, config: AppConfig) -> Result<()> {
    match command {
        SourceCommands::Add(args) => add(AddRequest::from(*args), &config),
        SourceCommands::List => list(&config),
        SourceCommands::Discover { enable } => discover(enable.as_deref(), &config),
        SourceCommands::Test { name } => test_source(&name, &config),
        SourceCommands::Edit(args) => edit(*args, &config),
        SourceCommands::Sync {
            name,
            all,
            dry_run,
            prune,
            prune_after,
        } => {
            // Opened here, before the flags are resolved, as it always was.
            let db = Database::new(&config)?;
            let selection = match (name, all) {
                (Some(name), _) => Selection::Named(name),
                (None, true) => Selection::All,
                (None, false) => bail!("Specify a source name or --all."),
            };
            let mode = if dry_run {
                SyncMode::Preview
            } else if prune {
                SyncMode::Apply {
                    prune_after: Some(prune_after.unwrap_or(DEFAULT_PRUNE_DAYS)),
                }
            } else {
                SyncMode::Apply { prune_after: None }
            };
            sync_sources(&db, &config, SyncRequest { selection, mode })
        }
        SourceCommands::Remove {
            name,
            delete_hosts,
            force,
        } => {
            let hosts = if delete_hosts {
                Hosts::Delete
            } else {
                Hosts::Detach
            };
            let confirmation = if force {
                Confirmation::Skip
            } else {
                Confirmation::Ask
            };
            remove(
                &config,
                RemoveRequest {
                    name,
                    hosts,
                    confirmation,
                },
            )
        }
    }
}
