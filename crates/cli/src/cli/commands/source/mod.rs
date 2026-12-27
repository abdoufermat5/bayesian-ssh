//! `bssh source`: inventory sources and reconciling their hosts into the
//! connection database.

mod handlers;
#[cfg(test)]
mod tests;

use crate::cli::SourceCommands;
use crate::config::AppConfig;
use crate::database::Database;
use anyhow::{Result, bail};
use handlers::{add, list, remove, sync_sources};

/// Age in days after which `source sync --prune` deletes a stale host; the
/// documented default of `--prune-after`.
const DEFAULT_PRUNE_DAYS: u32 = 30;

/// Which Tailscale peers `source add` imports.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PeerScope {
    /// Only peers that are online right now.
    Online,
    /// Online peers and offline ones too (`--include-offline`).
    IncludeOffline,
}

/// What `source add` was told, one field per flag.
pub(super) struct AddRequest {
    pub(super) name: String,
    pub(super) kind: String,
    pub(super) path: Option<String>,
    pub(super) inventory: Option<String>,
    pub(super) profile: Option<String>,
    pub(super) region: Vec<String>,
    pub(super) address: Option<String>,
    pub(super) project: Option<String>,
    pub(super) user: Option<String>,
    pub(super) bastion: Option<String>,
    pub(super) bastion_user: Option<String>,
    pub(super) peers: PeerScope,
}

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
/// Fails when a source cannot be added, synced or removed; the message names
/// the offending source, kind or flag.
pub async fn execute(command: SourceCommands, config: AppConfig) -> Result<()> {
    match command {
        SourceCommands::Add {
            name,
            kind,
            path,
            inventory,
            profile,
            region,
            address,
            project,
            user,
            bastion,
            bastion_user,
            include_offline,
        } => {
            let peers = if include_offline {
                PeerScope::IncludeOffline
            } else {
                PeerScope::Online
            };
            add(
                AddRequest {
                    name,
                    kind,
                    path,
                    inventory,
                    profile,
                    region,
                    address,
                    project,
                    user,
                    bastion,
                    bastion_user,
                    peers,
                },
                &config,
            )
        }
        SourceCommands::List => list(&config),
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
