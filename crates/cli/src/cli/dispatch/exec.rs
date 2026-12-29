use super::super::Cli;
use super::super::commands;
use super::super::parser::{AliasSubcommand, Commands, KeyCommands};
use crate::config::AppConfig;
use anyhow::Result;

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
            Commands::Connect(a) => {
                let record = if a.record {
                    Some(true)
                } else if a.no_record {
                    Some(false)
                } else {
                    None
                };
                let args = commands::connect::ConnectArgs {
                    target: a.target,
                    user: a.user,
                    port: a.port,
                    kerberos: a.kerberos,
                    bastion: a.bastion,
                    no_bastion: a.no_bastion,
                    bastion_user: a.bastion_user,
                    key: a.key,
                    record,
                    console: a.console,
                };
                commands::connect::execute(args, config).await
            }
            Commands::Add(a) => {
                let args = commands::add::AddArgs {
                    name: a.name,
                    host: a.host,
                    user: a.user,
                    port: a.port,
                    kerberos: a.kerberos,
                    bastion: a.bastion,
                    no_bastion: a.no_bastion,
                    bastion_user: a.bastion_user,
                    key: a.key,
                    tags: a.tags,
                    forward_agent: a.forward_agent && !a.no_forward_agent,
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
            Commands::Edit(a) => {
                let forward_agent = if a.no_forward_agent {
                    Some(false)
                } else if a.forward_agent {
                    Some(true)
                } else {
                    None
                };
                let args = commands::edit::EditArgs {
                    target: a.target,
                    changes: commands::edit::ConnectionEdit {
                        name: a.name,
                        host: a.host,
                        user: a.user,
                        port: a.port,
                        kerberos: a.kerberos,
                        bastion: a.bastion,
                        no_bastion: a.no_bastion,
                        bastion_user: a.bastion_user,
                        key: a.key,
                        forward_agent,
                        add_tags: a.add_tags,
                        remove_tags: a.remove_tags,
                        jump_via_hypervisor: a.jump_via_hypervisor,
                        reset_overrides: a.reset_overrides,
                    },
                };
                commands::edit::execute(args, config).await
            }
            Commands::Config(a) => {
                let args = commands::config::ConfigArgs {
                    default_user: a.default_user,
                    default_bastion: a.default_bastion,
                    default_bastion_user: a.default_bastion_user,
                    default_port: a.default_port,
                    use_kerberos: a.use_kerberos,
                    log_level: a.log_level,
                    clear_bastion: a.clear_bastion,
                    search_mode: a.search_mode,
                    strict_host_key_checking: a.strict_host_key_checking,
                    recording: a.recording,
                    recording_tags: a.recording_tags,
                    prediction: a.prediction,
                    capture_cwd: a.capture_cwd,
                    update_auto_check: a.update_auto_check,
                    update_channel: a.update_channel,
                    timezone: a.timezone,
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
            Commands::Export(a) => {
                commands::export::execute(a.format, a.output, a.tag, a.passphrase, config).await
            }
            Commands::Backup { output } => commands::backup::execute(output, config).await,
            Commands::Doctor => commands::doctor::execute(config).await,
            Commands::Restore { file, force } => {
                commands::restore::execute(file, force, config).await
            }
            Commands::Duplicate { source, new_name } => {
                commands::duplicate::execute(source, new_name, config).await
            }
            Commands::Ping(a) => {
                commands::ping::execute(a.target, a.all, a.tag, a.timeout, config).await
            }
            Commands::Groups { group_name } => commands::groups::execute(group_name, config).await,
            Commands::Env { command } => commands::env::execute(command).await,
            Commands::Workspace { command } => commands::workspace::execute(command, config).await,
            Commands::Import(a) => {
                commands::import::execute(a.file, a.no_bastion, a.passphrase, config).await
            }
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
            Commands::History(a) => {
                commands::history::execute(a.connection, a.limit, a.days, a.failed, a.grep, config)
                    .await
            }
            Commands::Replay(a) => {
                commands::replay::execute(a.session, a.speed, a.idle_cap, a.runbook, a.out, config)
                    .await
            }
            Commands::Desktop => commands::desktop::execute(config).await,
            Commands::Exec(a) => {
                let limits = commands::exec::CliLimits {
                    timeout: a.timeout.map(std::time::Duration::from_secs),
                    max_output_bytes: a
                        .max_output
                        .map(|n| usize::try_from(n).unwrap_or(usize::MAX)),
                };
                commands::exec::execute(
                    a.target, a.all, a.tag, a.dry_run, limits, a.command, config,
                )
                .await
            }
            Commands::Upload(a) => {
                let command = commands::transfer::UploadCommand {
                    positional: a.args,
                    selector: commands::transfer::HostSelector::from_flags(a.all, a.tag),
                    options: commands::transfer::UploadOptions {
                        dry_run: a.dry_run,
                        parallel: a.parallel,
                        offset: a.offset,
                        mode: a.mode,
                        recursive: a.recursive,
                    },
                };
                commands::transfer::execute_upload(command, config).await
            }
            Commands::Download(a) => {
                let args = commands::transfer::DownloadArgs {
                    target: a.target,
                    remote: a.remote,
                    local: a.local,
                    recursive: a.recursive,
                };
                commands::transfer::execute_download(args, config).await
            }
            Commands::Forward(a) => {
                commands::forward::execute(a.target, a.local, a.remote, config).await
            }
            Commands::Tunnel { command } => commands::tunnel::execute(command, config).await,
            Commands::Proxy(a) => {
                commands::proxy::execute(a.target, a.dynamic, a.bind, config).await
            }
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
            Commands::Close(a) => {
                commands::close::execute(a.target, a.all, a.cleanup, a.force, config).await
            }
            Commands::Snippet { command } => commands::snippet::execute(command, config).await,
            Commands::Schedule { command } => commands::schedule::execute(command, config).await,
            Commands::Why { target } => commands::why::execute(target, config).await,
            Commands::Diagnose(a) => {
                let args = commands::diagnose::DiagnoseArgs {
                    command: a.command,
                    exit_code: a.exit_code,
                    output: a.output,
                    cwd: a.cwd,
                    host: a.host,
                    json: a.json,
                };
                commands::diagnose::execute(args).await
            }
            Commands::Mux { command } => commands::mux::execute(command).await,
            Commands::Update(args) => commands::update::execute_update(args, config).await,
            Commands::About { json } => commands::update::execute_about(json, config).await,
        }
    }
}
