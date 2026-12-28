//! Kerberos ticket management (klist / kinit wrappers and krb5.conf parsing).
//!
//! Shared service used by both the CLI and the native GPUI desktop app.
//! `bssh-gui-core` wraps [`status`], [`renew_ticket`] and [`acquire_ticket`]
//! for the Trust Workbench.

use serde::Serialize;

/// Snapshot of the local Kerberos client state, serialized for the GUI.
#[derive(Serialize, Clone, Debug, Default)]
pub struct KerberosStatus {
    pub tools_available: bool,
    /// True when a readable krb5.conf defines a default realm (client is configured).
    pub client_configured: bool,
    pub has_ticket: bool,
    pub valid: bool,
    pub principal: Option<String>,
    /// Principal inferred from krb5.conf when no ticket is present.
    pub suggested_principal: Option<String>,
    pub default_realm: Option<String>,
    pub config_path: Option<String>,
    pub cache_path: Option<String>,
    pub expires_at: Option<i64>,
    pub renew_until: Option<i64>,
    pub renewable: bool,
    pub seconds_remaining: Option<i64>,
}

mod config;
mod ticket;

pub use ticket::{acquire_ticket, renew_ticket, status};

#[cfg(test)]
mod tests;
