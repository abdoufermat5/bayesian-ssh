//! clap definitions for every `bssh` command.

mod alias;
mod cli;
mod commands;
mod env;
mod key;
mod org;
mod snippet;
mod source;
mod teams;
mod tunnel;
mod workspace;
#[cfg(test)]
mod tests;

pub use alias::AliasSubcommand;
pub use cli::Cli;
pub use commands::Commands;
pub use env::EnvCommands;
pub use key::KeyCommands;
pub use org::{OrgCommands, OrgOwnerCommands};
pub use snippet::SnippetCommands;
pub use source::SourceCommands;
pub use teams::{TeamsAgentCommands, TeamsCommands, TeamsDeviceCommands};
pub use tunnel::TunnelCommands;
pub use workspace::WorkspaceCommands;
