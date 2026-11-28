//! Maps a parsed [`Cli`] onto the command that runs it.

use super::commands;
use super::parser::{AliasSubcommand, Cli, Commands, KeyCommands};
use crate::config::AppConfig;
use anyhow::Result;

impl Cli {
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
                };
                commands::config::execute(args, config).await
            }
            Commands::Stats => commands::stats::execute(config).await,
            Commands::Audit { fix } => commands::audit::execute(fix, config).await,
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
            } => commands::replay::execute(session, speed, idle_cap, config).await,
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
        }
    }
}
