//! `bssh workspace` subcommands.

use clap::Subcommand;

#[derive(Subcommand, Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceCommands {
    /// List saved Desktop Console workspace layouts
    List {
        /// Output workspace summaries as JSON
        #[arg(long)]
        json: bool,
    },
    /// Remove a saved workspace layout by name or ID
    Remove {
        /// Workspace name or UUID to remove
        name: String,
    },
}

#[cfg(test)]
mod tests {
    use super::WorkspaceCommands;
    use crate::cli::parser::{Cli, Commands};
    use clap::Parser;

    #[test]
    fn workspace_list_parses_with_and_without_json() {
        let cli = Cli::try_parse_from(["bssh", "workspace", "list"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(Commands::Workspace {
                command: WorkspaceCommands::List { json: false }
            })
        ));

        let cli_json = Cli::try_parse_from(["bssh", "workspace", "list", "--json"]).unwrap();
        assert!(matches!(
            cli_json.command,
            Some(Commands::Workspace {
                command: WorkspaceCommands::List { json: true }
            })
        ));
    }

    #[test]
    fn workspace_remove_requires_name() {
        let cli = Cli::try_parse_from(["bssh", "workspace", "remove", "oncall"]).unwrap();
        match cli.command {
            Some(Commands::Workspace {
                command: WorkspaceCommands::Remove { name },
            }) => assert_eq!(name, "oncall"),
            _ => panic!("expected `workspace remove`"),
        }

        assert!(Cli::try_parse_from(["bssh", "workspace", "remove"]).is_err());
    }
}
