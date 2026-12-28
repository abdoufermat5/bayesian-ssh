//! CLI handler for `bssh snippet` subcommands.

mod handlers;
mod io;

use crate::cli::commands::exec::CliLimits;
use crate::cli::parser::SnippetCommands;
use crate::config::AppConfig;
use crate::database::Database;
use anyhow::Result;
use std::time::Duration;

use handlers::{
    execute_add, execute_edit, execute_list, execute_remove, execute_run, execute_show,
};
use io::{execute_export, execute_import};

pub async fn execute(command: SnippetCommands, config: AppConfig) -> Result<()> {
    match command {
        SnippetCommands::Add {
            name,
            body,
            description,
            tag,
            risk,
            param,
        } => {
            let db = Database::new(&config)?;
            execute_add(&db, name, body, description, tag, risk, param)
        }
        SnippetCommands::List { tag, query, json } => {
            let db = Database::new(&config)?;
            execute_list(&db, tag, query, json)
        }
        SnippetCommands::Show { name, json } => {
            let db = Database::new(&config)?;
            execute_show(&db, &name, json)
        }
        SnippetCommands::Edit {
            name,
            body,
            description,
            risk,
            tag,
            param,
        } => {
            let db = Database::new(&config)?;
            execute_edit(&db, &name, body, description, risk, tag, param)
        }
        SnippetCommands::Remove { name } => {
            let db = Database::new(&config)?;
            execute_remove(&db, &name)
        }
        SnippetCommands::Run {
            name,
            target,
            tag,
            all,
            param,
            dry_run,
            yes,
            timeout,
            max_output,
        } => {
            let limits = CliLimits {
                timeout: timeout.map(Duration::from_secs),
                max_output_bytes: max_output.map(|n| usize::try_from(n).unwrap_or(usize::MAX)),
            };
            execute_run(
                RunSnippetArgs {
                    name,
                    target,
                    tag,
                    all,
                    params: param,
                    dry_run,
                    yes,
                    limits,
                },
                config,
            )
            .await
        }
        SnippetCommands::Export { output, tag } => {
            let db = Database::new(&config)?;
            execute_export(&db, output, tag)
        }
        SnippetCommands::Import { file, overwrite } => {
            let db = Database::new(&config)?;
            execute_import(&db, &file, overwrite)
        }
    }
}

pub(super) struct RunSnippetArgs {
    pub(super) name: String,
    pub(super) target: Option<String>,
    pub(super) tag: Option<String>,
    pub(super) all: bool,
    pub(super) params: Vec<String>,
    pub(super) dry_run: bool,
    pub(super) yes: bool,
    pub(super) limits: CliLimits,
}

#[cfg(test)]
mod tests;
