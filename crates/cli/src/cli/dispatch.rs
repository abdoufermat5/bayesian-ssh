//! Maps a parsed [`Cli`] onto the command that runs it.

use super::commands;
use super::parser::{AliasSubcommand, Cli, Commands, KeyCommands, SnippetCommands, TunnelCommands};
use crate::config::AppConfig;
use anyhow::Result;
use std::io::IsTerminal;

/// Drive a purely synchronous `async fn` future to completion without
/// initializing a Tokio runtime.
fn poll_sync<F: std::future::Future>(fut: F) -> F::Output {
    let mut fut = std::pin::pin!(fut);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match fut.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(out) => out,
        std::task::Poll::Pending => {
            unreachable!("synchronous CLI command yielded Poll::Pending without a Tokio runtime")
        }
    }
}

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
                    | Commands::Exec { .. }
                    | Commands::Export { .. }
            )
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
                Commands::Connect { .. }
                | Commands::Credentials { .. }
                | Commands::Ping { .. }
                | Commands::Teams { .. }
                | Commands::Org { .. }
                | Commands::Ai { .. }
                | Commands::Replay { .. }
                | Commands::Exec { .. }
                | Commands::Upload { .. }
                | Commands::Download { .. }
                | Commands::Forward { .. }
                | Commands::Proxy { .. },
            ) => true,
            Some(Commands::Audit { pqc: true, .. }) => true,
            Some(Commands::Tunnel { command }) => matches!(command, TunnelCommands::Up { .. }),
            Some(Commands::Snippet { command }) => matches!(command, SnippetCommands::Run { .. }),
            _ => false,
        }
    }

    /// Execute commands that require neither [`AppConfig::load`] nor a Tokio runtime.
    pub fn execute_without_config(self) -> Result<()> {
        match self.command {
            Some(Commands::Completions { shell }) => {
                poll_sync(commands::completions::execute(shell, AppConfig::default()))
            }
            Some(Commands::Env { command }) => poll_sync(commands::env::execute(command)),
            Some(Commands::Complete {
                kind,
                prefix,
                describe,
            }) if kind == "envs" => poll_sync(commands::completions::complete(
                kind,
                prefix,
                describe,
                AppConfig::default(),
            )),
            _ => {
                unreachable!("execute_without_config called for a command that requires AppConfig")
            }
        }
    }

    /// Execute a command synchronously when possible, lazily constructing a
    /// Tokio runtime only for commands that actually need async execution.
    pub fn execute_sync(self, config: AppConfig) -> Result<()> {
        if !self.requires_tokio() {
            return poll_sync(self.execute(config));
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        runtime.block_on(self.execute(config))
    }

    pub async fn execute(self, config: AppConfig) -> Result<()> {
        let Some(command) = self.command else {
            return commands::predict::execute(config).await;
        };
        match command {
            Commands::Connect {
                target,
                user,
                port,
                kerberos,
                bastion,
                no_bastion,
                bastion_user,
                key,
                record,
                no_record,
                console,
            } => {
                let record = if record {
                    Some(true)
                } else if no_record {
                    Some(false)
                } else {
                    None
                };
                let args = commands::connect::ConnectArgs {
                    target,
                    user,
                    port,
                    kerberos,
                    bastion,
                    no_bastion,
                    bastion_user,
                    key,
                    record,
                    console,
                };
                commands::connect::execute(args, config).await
            }
            Commands::Add {
                name,
                host,
                user,
                port,
                kerberos,
                bastion,
                no_bastion,
                bastion_user,
                key,
                tags,
                forward_agent,
                no_forward_agent,
            } => {
                let args = commands::add::AddArgs {
                    name,
                    host,
                    user,
                    port,
                    kerberos,
                    bastion,
                    no_bastion,
                    bastion_user,
                    key,
                    tags,
                    forward_agent: forward_agent && !no_forward_agent,
                };
                commands::add::execute(args, config).await
            }
            Commands::List {
                tag,
                recent,
                detailed,
            } => commands::list::execute(tag, recent, detailed, config).await,
            Commands::Remove { target, tag, force } => {
                commands::remove::execute(target, tag, force, config).await
            }
            Commands::Show { target } => commands::show::execute(target, config).await,
            Commands::Confirm { target } => commands::confirm::execute(target, config).await,
            Commands::Credentials { command } => {
                commands::credentials::execute(command, config).await
            }
            Commands::Askpass { prompt } => {
                commands::credentials::askpass(prompt.as_deref().unwrap_or_default(), config)
            }
            Commands::Edit {
                target,
                name,
                host,
                user,
                port,
                kerberos,
                bastion,
                no_bastion,
                bastion_user,
                key,
                forward_agent,
                no_forward_agent,
                add_tags,
                remove_tags,
                jump_via_hypervisor,
                reset_overrides,
            } => {
                let forward_agent = if no_forward_agent {
                    Some(false)
                } else if forward_agent {
                    Some(true)
                } else {
                    None
                };
                let args = commands::edit::EditArgs {
                    target,
                    changes: commands::edit::ConnectionEdit {
                        name,
                        host,
                        user,
                        port,
                        kerberos,
                        bastion,
                        no_bastion,
                        bastion_user,
                        key,
                        forward_agent,
                        add_tags,
                        remove_tags,
                        jump_via_hypervisor,
                        reset_overrides,
                    },
                };
                commands::edit::execute(args, config).await
            }
            Commands::Config {
                default_user,
                default_bastion,
                default_bastion_user,
                default_port,
                use_kerberos,
                log_level,
                clear_bastion,
                search_mode,
                strict_host_key_checking,
                recording,
                recording_tags,
                prediction,
                capture_cwd,
                update_auto_check,
                update_channel,
            } => {
                let args = commands::config::ConfigArgs {
                    default_user,
                    default_bastion,
                    default_bastion_user,
                    default_port,
                    use_kerberos,
                    log_level,
                    clear_bastion,
                    search_mode,
                    strict_host_key_checking,
                    recording,
                    recording_tags,
                    prediction,
                    capture_cwd,
                    update_auto_check,
                    update_channel,
                };
                commands::config::execute(args, config).await
            }
            Commands::Stats => commands::stats::execute(config).await,
            Commands::Audit {
                fix,
                pqc,
                timeout,
                json,
            } => commands::audit::execute(fix, pqc, timeout, json, config).await,
            Commands::Key { command } => match command {
                KeyCommands::List => commands::key::execute_list().await,
                KeyCommands::Generate { name, key_type } => {
                    commands::key::execute_generate(name, key_type).await
                }
                KeyCommands::Copy { target, key } => {
                    commands::key::execute_copy(config, target, key).await
                }
            },
            Commands::Export {
                format,
                output,
                tag,
                passphrase,
            } => commands::export::execute(format, output, tag, passphrase, config).await,
            Commands::Backup { output } => commands::backup::execute(output, config).await,
            Commands::Doctor => commands::doctor::execute(config).await,
            Commands::Restore { file, force } => {
                commands::restore::execute(file, force, config).await
            }
            Commands::Duplicate { source, new_name } => {
                commands::duplicate::execute(source, new_name, config).await
            }
            Commands::Ping {
                target,
                all,
                tag,
                timeout,
            } => commands::ping::execute(target, all, tag, timeout, config).await,
            Commands::Groups { group_name } => commands::groups::execute(group_name, config).await,
            Commands::Env { command } => commands::env::execute(command).await,
            Commands::Workspace { command } => commands::workspace::execute(command, config).await,
            Commands::Import {
                file,
                no_bastion,
                passphrase,
            } => commands::import::execute(file, no_bastion, passphrase, config).await,
            Commands::Source { command } => commands::source::execute(command, config).await,
            Commands::Teams { command } => commands::teams::execute(command, config).await,
            Commands::Org { command } => commands::org::execute(command, config).await,
            Commands::Ai { command } => commands::ai::execute(command, config).await,
            Commands::Completions { shell } => commands::completions::execute(shell, config).await,
            Commands::Complete {
                kind,
                prefix,
                describe,
            } => commands::completions::complete(kind, prefix, describe, config).await,
            Commands::History {
                connection,
                limit,
                days,
                failed,
                grep,
            } => commands::history::execute(connection, limit, days, failed, grep, config).await,
            Commands::Replay {
                session,
                speed,
                idle_cap,
                runbook,
                out,
            } => commands::replay::execute(session, speed, idle_cap, runbook, out, config).await,
            Commands::Desktop => commands::desktop::execute(config).await,
            Commands::Exec {
                target,
                all,
                tag,
                dry_run,
                timeout,
                max_output,
                command,
            } => {
                let limits = commands::exec::CliLimits {
                    timeout: timeout.map(std::time::Duration::from_secs),
                    max_output_bytes: max_output.map(|n| usize::try_from(n).unwrap_or(usize::MAX)),
                };
                commands::exec::execute(target, all, tag, dry_run, limits, command, config).await
            }
            Commands::Upload {
                args,
                all,
                tag,
                dry_run,
                parallel,
                offset,
                mode,
                recursive,
            } => {
                let command = commands::transfer::UploadCommand {
                    positional: args,
                    selector: commands::transfer::HostSelector::from_flags(all, tag),
                    options: commands::transfer::UploadOptions {
                        dry_run,
                        parallel,
                        offset,
                        mode,
                        recursive,
                    },
                };
                commands::transfer::execute_upload(command, config).await
            }
            Commands::Download {
                target,
                remote,
                local,
                recursive,
            } => {
                let args = commands::transfer::DownloadArgs {
                    target,
                    remote,
                    local,
                    recursive,
                };
                commands::transfer::execute_download(args, config).await
            }
            Commands::Forward {
                target,
                local,
                remote,
            } => commands::forward::execute(target, local, remote, config).await,
            Commands::Tunnel { command } => commands::tunnel::execute(command, config).await,
            Commands::Proxy {
                target,
                dynamic,
                bind,
            } => commands::proxy::execute(target, dynamic, bind, config).await,
            Commands::Alias { action } => {
                let alias_action = match action {
                    AliasSubcommand::Add { alias, target } => {
                        commands::alias::AliasAction::Add { alias, target }
                    }
                    AliasSubcommand::Remove { alias } => {
                        commands::alias::AliasAction::Remove { alias }
                    }
                    AliasSubcommand::List { target } => {
                        commands::alias::AliasAction::List { target }
                    }
                };
                commands::alias::execute(alias_action, config).await
            }
            Commands::Close {
                target,
                all,
                cleanup,
                force,
            } => commands::close::execute(target, all, cleanup, force, config).await,
            Commands::Snippet { command } => commands::snippet::execute(command, config).await,
            Commands::Why { target } => commands::why::execute(target, config).await,
            Commands::Diagnose {
                command,
                exit_code,
                output,
                cwd,
                host,
                json,
            } => {
                let args = commands::diagnose::DiagnoseArgs {
                    command,
                    exit_code,
                    output,
                    cwd,
                    host,
                    json,
                };
                commands::diagnose::execute(args).await
            }
            Commands::Mux { command } => commands::mux::execute(command).await,
            Commands::Update(args) => commands::update::execute_update(args, config).await,
            Commands::About { json } => commands::update::execute_about(json, config).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Cli;
    use clap::Parser;

    #[test]
    fn sync_commands_do_not_require_tokio() {
        for args in [
            vec!["bssh", "list"],
            vec!["bssh", "stats"],
            vec!["bssh", "groups"],
            vec!["bssh", "why", "web"],
            vec!["bssh", "alias", "list"],
            vec!["bssh", "env", "list"],
            vec!["bssh", "completions", "bash"],
            vec!["bssh", "_complete", "hosts", "web"],
            vec!["bssh", "tunnel", "list"],
            vec!["bssh", "snippet", "list"],
            vec!["bssh", "history"],
            vec!["bssh", "audit"],
            vec!["bssh", "diagnose", "-c", "ls", "-e", "1"],
            vec!["bssh", "mux", "probe"],
        ] {
            let cli = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(
                !cli.requires_tokio(),
                "expected {args:?} to run without Tokio"
            );
        }
    }

    #[test]
    fn async_commands_require_tokio() {
        for args in [
            vec!["bssh", "connect", "web"],
            vec!["bssh", "ping", "web"],
            vec!["bssh", "exec", "web", "--", "uptime"],
            vec!["bssh", "tunnel", "up", "db"],
            vec!["bssh", "snippet", "run", "disk", "web"],
            vec!["bssh", "replay", "abcdef12"],
            vec!["bssh", "proxy", "web", "-D", "1080"],
            vec!["bssh", "audit", "--pqc"],
        ] {
            let cli = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(cli.requires_tokio(), "expected {args:?} to require Tokio");
        }
    }

    #[test]
    fn quiet_and_configless_commands_match_expectations() {
        let comp = Cli::try_parse_from(["bssh", "completions", "zsh"]).unwrap();
        assert!(comp.is_quiet());
        assert!(!comp.needs_config());

        let dyn_hosts = Cli::try_parse_from(["bssh", "_complete", "hosts", "w"]).unwrap();
        assert!(dyn_hosts.is_quiet());
        assert!(dyn_hosts.needs_config());

        let dyn_envs = Cli::try_parse_from(["bssh", "_complete", "envs", "d"]).unwrap();
        assert!(dyn_envs.is_quiet());
        assert!(!dyn_envs.needs_config());

        let env_cmd = Cli::try_parse_from(["bssh", "env", "list"]).unwrap();
        assert!(!env_cmd.is_quiet());
        assert!(!env_cmd.needs_config());

        let update_cmd = Cli::try_parse_from(["bssh", "update", "--check"]).unwrap();
        assert!(!update_cmd.requires_tokio());
        assert!(update_cmd.needs_config());
        assert!(!update_cmd.allows_passive_update_check());

        let about_cmd = Cli::try_parse_from(["bssh", "about"]).unwrap();
        assert!(!about_cmd.requires_tokio());
        assert!(about_cmd.needs_config());
        assert!(!about_cmd.allows_passive_update_check());
    }

    #[test]
    fn passive_update_check_exclusions() {
        for args in [
            vec!["bssh", "update"],
            vec!["bssh", "about"],
            vec!["bssh", "completions", "bash"],
            vec!["bssh", "exec", "web", "--", "uptime"],
            vec!["bssh", "export"],
            vec!["bssh", "ai", "status"],
            vec!["bssh", "_complete", "hosts", "w"],
        ] {
            let cli = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(
                !cli.allows_passive_update_check(),
                "expected {args:?} to suppress passive update check"
            );
        }

        for args in [vec!["bssh", "list"], vec!["bssh", "stats"]] {
            let cli = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(
                cli.allows_passive_update_check(),
                "expected {args:?} to allow passive update check"
            );
        }
    }
}
