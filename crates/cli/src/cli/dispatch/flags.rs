use super::super::Cli;
use super::super::parser::{Commands, ScheduleCommands, SnippetCommands, TunnelCommands};
use std::io::IsTerminal;

impl Cli {
    /// Whether this command suppresses startup/completion logging (e.g. shell
    /// completion hooks where stderr noise or init latency is unwanted).
    pub fn is_quiet(&self) -> bool {
        matches!(
            &self.command,
            Some(
                Commands::Completions { .. } | Commands::Complete { .. } | Commands::Askpass { .. }
            )
        )
    }

    /// Whether this command allows a passive local-cache update notice after succeeding.
    pub fn allows_passive_update_check(&self) -> bool {
        !matches!(
            &self.command,
            Some(
                Commands::Update(_)
                    | Commands::About { .. }
                    | Commands::Ai { .. }
                    | Commands::Completions { .. }
                    | Commands::Complete { .. }
                    | Commands::Askpass { .. }
                    | Commands::Exec(_)
                    | Commands::Export(_)
            ) | Some(Commands::Schedule {
                command: ScheduleCommands::Tick | ScheduleCommands::Daemon { .. }
            })
        )
    }

    /// Whether this command needs [`AppConfig::load`] before running.
    pub fn needs_config(&self) -> bool {
        match &self.command {
            Some(Commands::Completions { .. } | Commands::Env { .. }) => false,
            Some(Commands::Complete { kind, .. }) if kind == "envs" => false,
            _ => true,
        }
    }

    /// Whether this command uses Tokio async I/O, timers, signals, or tasks.
    /// Commands that return `false` run synchronously without building a Tokio
    /// runtime.
    pub fn requires_tokio(&self) -> bool {
        match &self.command {
            // Interactive `bssh` (predict) may connect via TokioCommand; when
            // stdin is not a terminal it prints suggestions and exits synchronously.
            None => std::io::stdin().is_terminal(),
            Some(
                Commands::Connect(_)
                | Commands::Credentials { .. }
                | Commands::Ping(_)
                | Commands::Teams { .. }
                | Commands::Org { .. }
                | Commands::Ai { .. }
                | Commands::Replay(_)
                | Commands::Exec(_)
                | Commands::Upload(_)
                | Commands::Download(_)
                | Commands::Forward(_)
                | Commands::Proxy(_),
            ) => true,
            Some(Commands::Audit { pqc: true, .. }) => true,
            Some(Commands::Tunnel { command }) => matches!(command, TunnelCommands::Up { .. }),
            Some(Commands::Snippet { command }) => matches!(command, SnippetCommands::Run { .. }),
            Some(Commands::Schedule { command }) => matches!(
                command,
                ScheduleCommands::Run { .. }
                    | ScheduleCommands::Tick
                    | ScheduleCommands::Daemon { .. }
            ),
            _ => false,
        }
    }
}
