mod apply;
mod plan;

pub use self::apply::apply;
pub use self::plan::plan;

use crate::models::{Connection, DiscoveredHost};
use serde::Serialize;

/// How a sync would change the stored connections for one source.
#[derive(Debug, Default, Clone)]
pub struct SyncPlan {
    pub add: Vec<DiscoveredHost>,
    pub update: Vec<(Connection, DiscoveredHost)>,
    pub mark_stale: Vec<Connection>,
    pub unstale: Vec<Connection>,
    pub renamed: Vec<(String, String)>,
    pub duplicates: Vec<String>,
    /// Hosts rejected by `Connection::validate`, with the reason.
    pub invalid: Vec<(String, String)>,
}

/// What a sync (or its preview) did.
#[derive(Debug, Default, Clone, Serialize)]
pub struct SyncReport {
    pub added: usize,
    pub updated: usize,
    pub stale: usize,
    pub unstaled: usize,
    pub pruned: usize,
    pub skipped_invalid: usize,
    pub renamed: Vec<(String, String)>,
    pub duplicates: Vec<String>,
    pub dry_run: bool,
}

impl SyncPlan {
    pub fn report(&self, dry_run: bool) -> SyncReport {
        SyncReport {
            added: self.add.len(),
            updated: self.update.len(),
            stale: self.mark_stale.len(),
            unstaled: self.unstale.len(),
            pruned: 0,
            skipped_invalid: self.invalid.len(),
            renamed: self.renamed.clone(),
            duplicates: self.duplicates.clone(),
            dry_run,
        }
    }
}

#[cfg(test)]
mod tests;
