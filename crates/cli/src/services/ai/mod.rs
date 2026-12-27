//! bssh AI: a safe proxy between AI agents and servers.
//!

pub mod ipc;
pub mod types;

// Execution
pub mod exec;
// Command analysis and redaction
pub mod analyzer;
pub mod effects;
pub mod redact;
pub mod synthesis;
// Policy, approvals, runs
pub mod approval;
pub mod control_client;
pub mod policy;
pub mod store;
// MCP server and tools
pub mod mcp;
pub mod observe;
pub mod plan;
// Host enforcement
pub mod cert;
pub(crate) mod cert_cache;
pub mod hostsetup;
pub mod jail;
pub(crate) mod jail_caps;
// Audit, reports, client install
pub mod audit;
pub mod install;
pub mod prune;
pub mod report;
pub mod report_doc;
// The look shared by every AI surface
pub mod ui;
// One line per event: the feed of `bssh ai watch` and `bssh ai log`
pub mod feed;
// Teams agents and gateway
pub mod gateway;
pub mod teams;
mod teams_cache;

use std::path::PathBuf;

/// `<env dir>/ai/`: runs DB, socket, audit chain, backups, local CA.
pub fn ai_dir(config: &crate::config::AppConfig) -> PathBuf {
    config
        .database_path
        .parent()
        .map(|p| p.join("ai"))
        .unwrap_or_else(|| PathBuf::from("ai"))
}

/// Inventory source name that owns a connection, when it came from one. Used to decide
/// whether its tags are listed in `ai.trusted_tag_sources`.
pub fn source_name(
    config: &crate::config::AppConfig,
    conn: &crate::models::Connection,
) -> Option<String> {
    let id = conn.source_id?;
    crate::database::Database::new(config)
        .ok()
        .and_then(|db| db.source(&id.to_string()).ok().flatten())
        .map(|source| source.name)
}
