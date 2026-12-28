//! Subcommand handlers for `bssh source`.

mod config;
mod crud;
mod discover;
mod sync;

#[cfg(test)]
pub(super) use config::{build_source_config, ensure_flags_allowed};
pub(super) use crud::{add, edit, list, remove};
pub(super) use discover::{discover, test_source};
pub(super) use sync::sync_sources;
