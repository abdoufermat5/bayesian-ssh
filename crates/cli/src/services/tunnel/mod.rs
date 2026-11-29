//! In-process async supervisor for managed SSH tunnels (`-L`, `-R`, `-D`).
//!
//! Drives saved or ad-hoc [`Tunnel`] definitions over [`SshTransport`] /
//! `execute_with_fallback` with:
//! - explicit `TunnelRuntimeState` transitions over a `tokio::sync::watch` channel,
//! - bounded exponential backoff (`1s -> 2s -> 4s -> ... -> 30s`) on transient errors
//!   when `auto_reconnect` is enabled,
//! - immediate fail-fast on permanent errors (`EADDRINUSE`, auth failure, host-key mismatch),
//! - deterministic teardown guaranteeing `ForwardHandle::cancel` completes on stop.

mod runner;
mod supervisor;
#[cfg(test)]
mod tests;

use std::io::ErrorKind;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};

use crate::config::AppConfig;
use crate::models::{Tunnel, TunnelKind};
use crate::services::transport::SshTransport;

pub use supervisor::{SupervisedTunnel, TunnelSupervisor};

/// Default initial backoff delay for reconnecting tunnels (`1s`).
pub const DEFAULT_INITIAL_BACKOFF: Duration = Duration::from_secs(1);
/// Default maximum backoff delay for reconnecting tunnels (`30s`).
pub const DEFAULT_MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Minimum active duration before a subsequent drop resets the backoff attempt counter.
pub const DEFAULT_STABLE_AFTER: Duration = Duration::from_secs(10);
/// Default polling cadence for refreshing `active_conns` while a tunnel is active.
pub const DEFAULT_METRICS_POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Bounded exponential backoff schedule (`initial * 2^(attempt - 1)`, capped at `max`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackoffPolicy {
    pub initial: Duration,
    pub max: Duration,
}

impl Default for BackoffPolicy {
    fn default() -> Self {
        Self {
            initial: DEFAULT_INITIAL_BACKOFF,
            max: DEFAULT_MAX_BACKOFF,
        }
    }
}

impl BackoffPolicy {
    /// Compute the backoff delay for a 1-based reconnect attempt.
    pub fn delay_for_attempt(&self, attempt: u32) -> Duration {
        let shift = attempt.saturating_sub(1).min(30);
        let mult = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
        self.initial.saturating_mul(mult).min(self.max)
    }
}

/// Tuning knobs for [`TunnelSupervisor`].
#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    pub backoff: BackoffPolicy,
    /// Minimum time a tunnel must stay `Active` before resetting its backoff counter.
    pub stable_after: Duration,
    /// How frequently to sample `ForwardHandle::active_conns()` while active.
    pub metrics_poll_interval: Duration,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            backoff: BackoffPolicy::default(),
            stable_after: DEFAULT_STABLE_AFTER,
            metrics_poll_interval: DEFAULT_METRICS_POLL_INTERVAL,
        }
    }
}

/// How [`TunnelSupervisor`] opens each underlying SSH forward handle.
#[derive(Clone)]
pub enum TunnelTransport {
    /// Dispatch through `execute_with_fallback` (native `russh` with `subprocess` fallback).
    Auto(Arc<AppConfig>),
    /// Drive a fixed [`SshTransport`] directly (useful for tests and custom callers).
    Fixed(Arc<dyn SshTransport>),
}

/// Permanent-error message fragments that must fail fast rather than trigger reconnect loops.
const PERMANENT_ERROR_FRAGMENTS: &[&str] = &[
    // Local / remote bind failures (EADDRINUSE, EACCES, EADDRNOTAVAIL, sshd refusal)
    "address already in use",
    "eaddrinuse",
    "cannot assign requested address",
    "eaddrnotavail",
    "cannot listen to port",
    "could not request local forwarding",
    "remote port forwarding failed",
    "request denied",
    "administratively prohibited",
    // Authentication failures
    "authentication failed",
    "permission denied",
    "needs interactive auth",
    "kerberos login failed",
    "no more authentication methods",
    "too many authentication failures",
    "refused the login",
    "bad permissions",
    // Host-key verification failures
    "host key verification failed",
    "host key changed",
    "remote host identification has changed",
    "unknown host",
    "revoked host key",
    "strict_host_key_checking",
    // Non-transient configuration / capability errors
    "missing remote_host",
    "missing remote_port",
    "empty bind_host",
    "does not support",
    "unsupported option",
    "no such file or directory",
    "empty argv",
];

/// Return `true` when `err` represents a permanent failure (`EADDRINUSE`, auth
/// failure, host-key mismatch, invalid tunnel spec, etc.) that should fail fast
/// instead of retrying with backoff.
pub fn is_permanent_tunnel_error(err: &anyhow::Error) -> bool {
    for cause in err.chain() {
        if let Some(io_err) = cause.downcast_ref::<std::io::Error>() {
            match io_err.kind() {
                ErrorKind::AddrInUse
                | ErrorKind::AddrNotAvailable
                | ErrorKind::PermissionDenied
                | ErrorKind::InvalidInput
                | ErrorKind::NotFound => return true,
                _ => {}
            }
        }
    }
    let lowered = format!("{err:#}").to_ascii_lowercase();
    PERMANENT_ERROR_FRAGMENTS
        .iter()
        .any(|frag| lowered.contains(frag))
}

/// Validate a [`Tunnel`] definition before attempting to open a transport handle.
pub fn validate_tunnel(tunnel: &Tunnel) -> Result<()> {
    match tunnel.kind {
        TunnelKind::Local | TunnelKind::Dynamic => {
            if tunnel.bind_host.trim().is_empty() {
                bail!(
                    "empty bind_host for {} tunnel '{}'",
                    tunnel.kind,
                    tunnel.name
                );
            }
        }
        TunnelKind::Remote => {}
    }

    match tunnel.kind {
        TunnelKind::Local | TunnelKind::Remote => {
            let host = tunnel.remote_host.as_deref().map(str::trim).unwrap_or("");
            if host.is_empty() {
                bail!(
                    "missing remote_host for {} tunnel '{}'",
                    tunnel.kind,
                    tunnel.name
                );
            }
            if tunnel.remote_port.is_none() {
                bail!(
                    "missing remote_port for {} tunnel '{}'",
                    tunnel.kind,
                    tunnel.name
                );
            }
        }
        TunnelKind::Dynamic => {}
    }
    Ok(())
}
