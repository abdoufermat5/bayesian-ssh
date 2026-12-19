//! Subcommands for `bssh credentials`.

use clap::Subcommand;

/// Subcommands for `bssh credentials`.
#[derive(Subcommand)]
pub enum CredentialsCommands {
    /// Save an SSH password for a saved connection
    Set {
        /// Connection name, alias, or ID
        target: String,
        /// Store the bastion/jump-host password instead of the target password
        #[arg(long)]
        bastion: bool,
        /// Read the password from stdin instead of prompting
        #[arg(long)]
        password_stdin: bool,
    },
    /// Remove the stored credential(s) for a saved connection
    Forget {
        /// Connection name, alias, or ID
        target: String,
    },
    /// List connections that have a stored credential
    List,
    /// Cache the vault passphrase in this process for later lookups
    Unlock,
    /// Clear the in-process vault passphrase cache
    Lock,
}
