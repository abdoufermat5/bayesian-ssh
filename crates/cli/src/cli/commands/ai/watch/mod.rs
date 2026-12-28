//! `bssh ai watch`.
//!
//! Follows every running `bssh ai mcp` over its control socket: a header per run, then one
//! line per event as it happens (see `services::ai::feed`). Approval requests show as a
//! compact card; on a terminal `a` approves and `d` denies through the same control-socket
//! path as `bssh ai approve`. New runs that appear while watching are picked up.
//!
//! No new protocol: `Subscribe` already streams `ServerMsg::Event` and `NewRequest`.

#[cfg(unix)]
mod events;
#[cfg(unix)]
mod tui;

use crate::cli::parser_ai::AiArgsWatch;
use crate::config::AppConfig;
use anyhow::Result;

/// Follow every running agent and print its events.
///
/// # Errors
/// Returns an error when the terminal cannot be prepared, or on a platform without
/// Unix sockets.
pub async fn execute(args: AiArgsWatch, config: AppConfig) -> Result<()> {
    #[cfg(unix)]
    {
        events::run(args, config).await
    }
    #[cfg(not(unix))]
    {
        let _ = (args, config);
        anyhow::bail!("bssh ai watch needs Unix sockets and is not available on this platform")
    }
}

#[cfg(all(unix, test))]
mod tests;
