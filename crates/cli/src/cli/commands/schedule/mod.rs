//! CLI handlers for `bssh schedule` subcommands.

mod crud;
mod edit;
mod format;
mod format_runs;
mod ops;
#[cfg(test)]
mod tests;

use anyhow::Result;

use crate::cli::parser::ScheduleCommands;
use crate::config::AppConfig;
use crate::database::Database;

pub async fn execute(command: ScheduleCommands, config: AppConfig) -> Result<()> {
    match command {
        ScheduleCommands::List { json } => crud::execute_list(&Database::new(&config)?, json),
        ScheduleCommands::Show { target, json } => {
            crud::execute_show(&Database::new(&config)?, &target, json)
        }
        ScheduleCommands::Add(args) => crud::execute_add(&Database::new(&config)?, &config, *args),
        ScheduleCommands::Edit(args) => {
            edit::execute_edit(&Database::new(&config)?, &config, *args)
        }
        ScheduleCommands::Enable { target } => {
            crud::execute_set_enabled(&Database::new(&config)?, &target, true)
        }
        ScheduleCommands::Disable { target } => {
            crud::execute_set_enabled(&Database::new(&config)?, &target, false)
        }
        ScheduleCommands::Remove { target } => {
            crud::execute_remove(&Database::new(&config)?, &config, &target)
        }
        ScheduleCommands::Run { target, dry_run } => {
            ops::execute_run(&Database::new(&config)?, &config, &target, dry_run).await
        }
        ScheduleCommands::History {
            target,
            limit,
            json,
        } => ops::execute_history(&Database::new(&config)?, target.as_deref(), limit, json),
        ScheduleCommands::Logs { run_id, json } => {
            ops::execute_logs(&Database::new(&config)?, &run_id, json)
        }
        ScheduleCommands::Tick => ops::execute_tick(&Database::new(&config)?, &config).await,
        ScheduleCommands::Daemon { interval } => ops::execute_daemon(config, interval).await,
        ScheduleCommands::InstallTimer { uninstall } => {
            ops::execute_install_timer(&config, uninstall)
        }
    }
}
