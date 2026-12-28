//! clap definitions for every `bssh` command.

mod alias;
mod cli;
mod commands;
mod credentials;
mod env;
mod key;
mod org;
mod schedule;
mod snippet;
mod source;
mod teams;
#[cfg(test)]
mod tests;
mod tunnel;
mod workspace;

pub use alias::AliasSubcommand;
pub use cli::Cli;
pub use commands::{Commands, UpdateArgs};
pub use credentials::CredentialsCommands;
pub use env::EnvCommands;
pub use key::KeyCommands;
pub use org::{OrgCommands, OrgOwnerCommands};
pub use schedule::{ScheduleAddArgs, ScheduleCommands, ScheduleEditArgs};
pub use snippet::SnippetCommands;
pub use source::{SourceAddArgs, SourceCommands, SourceEditArgs};
pub use teams::{TeamsAgentCommands, TeamsCommands, TeamsDeviceCommands};
pub use tunnel::TunnelCommands;
pub use workspace::WorkspaceCommands;
