//! Interactive confirmation for team-sync route changes.

use super::SshService;
use crate::models::Connection;
use anyhow::Result;
use std::io::IsTerminal;

impl SshService {
    /// Accept a team sync's route change before using the connection.
    ///
    /// On a terminal the old and new values are shown and the user answers
    /// y/N; the pending change is cleared only on yes. Without a terminal
    /// (batch exec, pipes, the desktop app) this refuses with an error that
    /// names `bssh confirm <name>`.
    pub fn confirm_pending_change(&self, connection: &Connection) -> Result<()> {
        self.confirm_pending_change_with(connection, std::io::stdin().is_terminal())
    }

    /// [`Self::confirm_pending_change`] with the terminal decision supplied by
    /// the caller, so tests can exercise both branches without a TTY.
    pub(super) fn confirm_pending_change_with(
        &self,
        connection: &Connection,
        interactive: bool,
    ) -> Result<()> {
        let Some(change) = &connection.pending_change else {
            return Ok(());
        };
        if !interactive {
            return crate::services::pending::ensure_cleared(connection);
        }

        println!(
            "⚠️  '{}' was changed by a team sync ({}):",
            connection.name,
            change.detected_at.format("%Y-%m-%d %H:%M:%S UTC")
        );
        for line in crate::services::pending::describe(connection) {
            println!("     {line}");
        }
        println!("   Agent forwarding is off for this connection until you confirm.");
        if crate::cli::utils::confirm("Connect with these new values?", false)? {
            self.database.clear_pending_change(&connection.id)?;
            // A stored password was bound to the old route; do not carry it to
            // the newly accepted route.
            self.remove_stored_credential(connection.id);
            return Ok(());
        }
        anyhow::bail!(
            "refusing to connect to '{}'; confirm the change with `bssh confirm {}`",
            connection.name,
            connection.name
        )
    }
}
