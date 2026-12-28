//! OS-level periodic timer installation (`systemd --user` on Linux, `launchd` on macOS).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};

use crate::config::AppConfig;

#[cfg(test)]
mod tests;

/// Outcome of installing or uninstalling the OS periodic scheduler timer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimerInstallResult {
    pub backend: &'static str,
    pub installed: bool,
    pub unit_paths: Vec<PathBuf>,
    pub message: String,
}

/// Captured output from invoking an external timer control command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub success: bool,
    pub status_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// Abstraction over `systemctl` / `launchctl` invocation for deterministic testing.
pub trait TimerCommandRunner {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<CommandOutput>;
}

/// Production command runner backed by `std::process::Command`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemCommandRunner;

impl TimerCommandRunner for SystemCommandRunner {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<CommandOutput> {
        let out = Command::new(program).args(args).output()?;
        Ok(CommandOutput {
            success: out.status.success(),
            status_code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }
}

/// Install or uninstall the OS-native 1-minute scheduler timer for `config.environment`.
pub fn install_os_timer(config: &AppConfig, uninstall: bool) -> Result<TimerInstallResult> {
    AppConfig::validate_env_name(&config.environment)?;
    let exe = (!uninstall)
        .then(|| std::env::current_exe().context("locate current bssh executable"))
        .transpose()?;
    let (runner, env) = (SystemCommandRunner, &config.environment);
    if cfg!(target_os = "linux") {
        let dir = dirs::config_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
            .map(|d| d.join("systemd").join("user"))
            .ok_or_else(|| anyhow!("cannot determine user config directory for systemd units"))?;
        install_systemd_timer_in(&dir, exe.as_deref(), env, uninstall, &runner)
    } else if cfg!(target_os = "macos") {
        let dir = dirs::home_dir()
            .map(|h| h.join("Library").join("LaunchAgents"))
            .ok_or_else(|| anyhow!("cannot determine home directory for LaunchAgents"))?;
        install_launchd_timer_in(&dir, exe.as_deref(), env, uninstall, &runner)
    } else {
        bail!(
            "OS timer installation is only supported on Linux (systemd --user) and macOS (launchd)"
        )
    }
}

fn sanitize_unit_segment(env: &str) -> String {
    let mut out: String = env
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    while out.contains("..") {
        out = out.replace("..", "-");
    }
    let trimmed = out.trim_matches('.');
    if trimmed.is_empty() || trimmed.chars().all(|c| c == '-') {
        "env".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Return the systemd unit base name (`bssh-scheduler` or `bssh-scheduler-<env>`).
pub fn systemd_unit_stem(env: &str) -> String {
    if env == "default" {
        "bssh-scheduler".to_string()
    } else {
        format!("bssh-scheduler-{}", sanitize_unit_segment(env))
    }
}

/// Return the launchd label (`com.bayesian-ssh.scheduler.<env>`).
pub fn launchd_label(env: &str) -> String {
    format!("com.bayesian-ssh.scheduler.{}", sanitize_unit_segment(env))
}

/// Quote and escape a single argument for a systemd `ExecStart=` directive.
pub fn escape_systemd_arg(arg: &str) -> String {
    let is_plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/');
    if !arg.is_empty() && arg.bytes().all(is_plain) {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    for ch in arg.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("$$"),
            '%' => out.push_str("%%"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                use std::fmt::Write;
                let _ = write!(out, "\\x{:02x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn escape_systemd_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '%' => out.push_str("%%"),
            '\n' | '\r' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Escape text for inclusion inside an XML element body.
pub fn escape_xml(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn utf8_path_str(path: &Path) -> Result<&str> {
    path.to_str()
        .ok_or_else(|| anyhow!("path is not valid UTF-8: {}", path.display()))
}

/// Render the `systemd --user` oneshot service unit content.
pub fn render_systemd_service(exe: &Path, env: &str) -> Result<String> {
    AppConfig::validate_env_name(env)?;
    let (desc, exe_arg, env_arg) = (
        escape_systemd_text(env),
        escape_systemd_arg(utf8_path_str(exe)?),
        escape_systemd_arg(env),
    );
    Ok(format!(
        "[Unit]\nDescription=Bayesian SSH Scheduler ({desc})\n\n\
         [Service]\nType=oneshot\nExecStart={exe_arg} --env {env_arg} schedule tick\n"
    ))
}

/// Render the `systemd --user` timer unit content.
pub fn render_systemd_timer(env: &str) -> Result<String> {
    AppConfig::validate_env_name(env)?;
    let (stem, desc) = (systemd_unit_stem(env), escape_systemd_text(env));
    Ok(format!(
        "[Unit]\nDescription=Bayesian SSH Scheduler Timer ({desc})\n\n\
         [Timer]\nOnCalendar=*-*-* *:*:00\nPersistent=true\nUnit={stem}.service\n\n\
         [Install]\nWantedBy=timers.target\n"
    ))
}

/// Render the macOS `launchd` plist XML content.
pub fn render_launchd_plist(exe: &Path, env: &str) -> Result<String> {
    AppConfig::validate_env_name(env)?;
    let label = escape_xml(&launchd_label(env));
    let exe_xml = escape_xml(utf8_path_str(exe)?);
    let env_xml = escape_xml(env);
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\
         \x20 <key>Label</key>\n  <string>{label}</string>\n\
         \x20 <key>ProgramArguments</key>\n  <array>\n\
         \x20   <string>{exe_xml}</string>\n    <string>--env</string>\n\
         \x20   <string>{env_xml}</string>\n    <string>schedule</string>\n\
         \x20   <string>tick</string>\n  </array>\n\
         \x20 <key>StartInterval</key>\n  <integer>60</integer>\n\
         \x20 <key>RunAtLoad</key>\n  <true/>\n</dict>\n</plist>\n"
    ))
}

enum CmdErr {
    NotFound(String),
    Failed(String),
}

impl CmdErr {
    fn reason(&self) -> &str {
        match self {
            Self::NotFound(s) | Self::Failed(s) => s,
        }
    }
}

fn run_checked(runner: &dyn TimerCommandRunner, prog: &str, args: &[&str]) -> Result<(), CmdErr> {
    match runner.run(prog, args) {
        Ok(out) if out.success => Ok(()),
        Ok(out) => Err(CmdErr::Failed(
            [out.stderr.trim(), out.stdout.trim()]
                .into_iter()
                .find(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("exit code {:?}", out.status_code)),
        )),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            Err(CmdErr::NotFound(format!("{prog} not found")))
        }
        Err(e) => Err(CmdErr::Failed(e.to_string())),
    }
}

fn remove_files(paths: &[&Path]) -> Result<Vec<PathBuf>> {
    let mut removed = Vec::new();
    for &path in paths {
        match std::fs::remove_file(path) {
            Ok(()) => removed.push(path.to_path_buf()),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("remove '{}'", path.display())),
        }
    }
    Ok(removed)
}

fn write_unit_files(dir: &Path, files: &[(&Path, &str)]) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("create '{}'", dir.display()))?;
    for &(path, body) in files {
        std::fs::write(path, body).with_context(|| format!("write '{}'", path.display()))?;
    }
    Ok(())
}

/// Install or uninstall `systemd --user` units in `dir` using `runner`.
pub fn install_systemd_timer_in(
    dir: &Path,
    exe: Option<&Path>,
    env: &str,
    uninstall: bool,
    runner: &dyn TimerCommandRunner,
) -> Result<TimerInstallResult> {
    AppConfig::validate_env_name(env)?;
    let stem = systemd_unit_stem(env);
    let svc_path = dir.join(format!("{stem}.service"));
    let tmr_name = format!("{stem}.timer");
    let tmr_path = dir.join(&tmr_name);

    if uninstall {
        let state = run_checked(
            runner,
            "systemctl",
            &["--user", "disable", "--now", &tmr_name],
        );
        let removed = remove_files(&[&tmr_path, &svc_path])?;
        if !matches!(state, Err(CmdErr::NotFound(_))) {
            let _ = run_checked(runner, "systemctl", &["--user", "daemon-reload"]);
        }
        let message = match (&removed[..], state) {
            ([], _) => format!(
                "No systemd unit files found for {tmr_name} in {}.",
                dir.display()
            ),
            (_, Ok(())) => format!("Disabled and removed systemd user timer {tmr_name}."),
            (_, Err(e)) => format!(
                "Removed unit files ({}, {}); systemctl --user unavailable ({}).",
                svc_path.display(),
                tmr_path.display(),
                e.reason()
            ),
        };
        return Ok(TimerInstallResult {
            backend: "systemd",
            installed: false,
            unit_paths: removed,
            message,
        });
    }

    let exe = exe.ok_or_else(|| anyhow!("executable path is required to install systemd timer"))?;
    let (svc_body, tmr_body) = (
        render_systemd_service(exe, env)?,
        render_systemd_timer(env)?,
    );
    write_unit_files(dir, &[(&svc_path, &svc_body), (&tmr_path, &tmr_body)])?;

    let act = run_checked(runner, "systemctl", &["--user", "daemon-reload"]).and_then(|()| {
        run_checked(
            runner,
            "systemctl",
            &["--user", "enable", "--now", &tmr_name],
        )
    });
    let message = match act {
        Ok(()) => format!(
            "Installed and enabled systemd user timer {tmr_name} ({}).",
            tmr_path.display()
        ),
        Err(e) => format!(
            "Wrote unit files ({}, {}); systemctl --user unavailable ({}).",
            svc_path.display(),
            tmr_path.display(),
            e.reason()
        ),
    };
    Ok(TimerInstallResult {
        backend: "systemd",
        installed: true,
        unit_paths: vec![svc_path, tmr_path],
        message,
    })
}

/// Install or uninstall a macOS `launchd` agent plist in `dir` using `runner`.
pub fn install_launchd_timer_in(
    dir: &Path,
    exe: Option<&Path>,
    env: &str,
    uninstall: bool,
    runner: &dyn TimerCommandRunner,
) -> Result<TimerInstallResult> {
    AppConfig::validate_env_name(env)?;
    let label = launchd_label(env);
    let plist_path = dir.join(format!("{label}.plist"));
    let plist_str = utf8_path_str(&plist_path)?;

    if uninstall {
        let state = run_checked(runner, "launchctl", &["unload", "-w", plist_str]);
        let removed = remove_files(&[&plist_path])?;
        let message = match (&removed[..], state) {
            ([], _) => format!("No launchd plist found at {}.", plist_path.display()),
            (_, Ok(())) => format!(
                "Unloaded and removed launchd agent {label} ({}).",
                plist_path.display()
            ),
            (_, Err(e)) => format!(
                "Removed plist {}; launchctl unavailable ({}).",
                plist_path.display(),
                e.reason()
            ),
        };
        return Ok(TimerInstallResult {
            backend: "launchd",
            installed: false,
            unit_paths: removed,
            message,
        });
    }

    let exe = exe.ok_or_else(|| anyhow!("executable path is required to install launchd plist"))?;
    let plist_body = render_launchd_plist(exe, env)?;
    write_unit_files(dir, &[(&plist_path, &plist_body)])?;

    let message = match run_checked(runner, "launchctl", &["load", "-w", plist_str]) {
        Ok(()) => format!(
            "Installed and loaded launchd agent {label} ({}).",
            plist_path.display()
        ),
        Err(e) => format!(
            "Wrote launchd plist {}, but launchctl unavailable ({}).",
            plist_path.display(),
            e.reason()
        ),
    };
    Ok(TimerInstallResult {
        backend: "launchd",
        installed: true,
        unit_paths: vec![plist_path],
        message,
    })
}
