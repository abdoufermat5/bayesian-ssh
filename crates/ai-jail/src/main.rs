//! `bssh-jail [--read PATH]... -- COMMAND`
//!
//! Runs `sh -c COMMAND` under a Landlock ruleset: no writes anywhere (except `/dev/null`),
//! read and execute only under the system paths programs need plus every `--read PATH`,
//! no TCP bind or connect where the kernel's Landlock ABI supports it. It is the fallback
//! of `bssh ai` on hosts whose util-linux has no `setpriv --landlock-access` (< 2.40).
//! It lives in `~bssh-agent/.local/bin`, so it needs no root.
//!
//! If the kernel can't enforce the ruleset, the command does not run (exit 126).

use std::collections::HashSet;
use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

/// Keep in sync with `SYSTEM_READ_PATHS` in `crates/cli/src/services/ai/jail.rs`.
const SYSTEM_READ_PATHS: &[&str] = &[
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib32",
    "/lib64",
    "/libx32",
    "/etc/ld.so.cache",
    "/etc/ld.so.conf",
    "/etc/ld.so.conf.d",
    "/etc/passwd",
    "/etc/group",
    "/etc/nsswitch.conf",
    "/etc/localtime",
    "/etc/os-release",
    "/etc/hostname",
    "/proc",
    "/sys",
    "/dev/urandom",
    "/dev/random",
    "/dev/zero",
];

/// Exit code when the jail can't be enforced. The command did not run.
const EXIT_NO_JAIL: i32 = 126;

const USAGE: &str = "usage: bssh-jail [--allow-partial] [--read PATH]... -- COMMAND";

#[derive(Debug, PartialEq, Eq)]
enum ParseOutcome {
    Help,
    Run(Args),
}

#[derive(Debug, PartialEq, Eq)]
struct Args {
    allow_partial: bool,
    read: Vec<PathBuf>,
    command: OsString,
}

fn validate_read_path(path: &Path) -> Result<(), String> {
    let mut has_root = false;
    let mut has_normal = false;
    for component in path.components() {
        match component {
            Component::RootDir => has_root = true,
            Component::ParentDir => {
                return Err(format!("--read path must not contain `..`: {path:?}"));
            }
            Component::Normal(_) => has_normal = true,
            Component::CurDir | Component::Prefix(_) => {}
        }
    }
    if !has_root {
        return Err(format!("--read path must be absolute: {path:?}"));
    }
    if !has_normal {
        return Err(format!("--read path must not be `/`: {path:?}"));
    }
    Ok(())
}

fn parse_args(args: impl IntoIterator<Item = OsString>) -> Result<ParseOutcome, String> {
    let mut it = args.into_iter();
    let mut allow_partial = false;
    let mut read = Vec::new();
    let mut seen_read = HashSet::new();
    loop {
        let Some(arg) = it.next() else {
            return Err("missing `-- COMMAND`".into());
        };
        match arg.to_str() {
            Some("-h" | "--help") => return Ok(ParseOutcome::Help),
            Some("--allow-partial") => allow_partial = true,
            Some("--read") => {
                let raw = it.next().ok_or("--read needs a path")?;
                let path = PathBuf::from(raw);
                validate_read_path(&path)?;
                if seen_read.insert(path.clone()) {
                    read.push(path);
                }
            }
            Some("--") => break,
            _ => return Err(format!("unexpected argument {arg:?}")),
        }
    }
    let command = it.next().ok_or("missing command after `--`")?;
    if it.next().is_some() {
        return Err("exactly one command string is expected after `--`".into());
    }
    Ok(ParseOutcome::Run(Args {
        allow_partial,
        read,
        command,
    }))
}

#[cfg(target_os = "linux")]
fn close_inherited_fds_procfs() {
    const F_SETFD: std::ffi::c_int = 2;
    const FD_CLOEXEC: std::ffi::c_int = 1;

    // SAFETY: `fcntl` is a standard POSIX/Linux libc symbol linked by `std`.
    unsafe extern "C" {
        fn fcntl(fd: std::ffi::c_int, cmd: std::ffi::c_int, ...) -> std::ffi::c_int;
    }

    let Ok(entries) = std::fs::read_dir("/proc/self/fd") else {
        return;
    };
    for entry in entries.flatten() {
        let Some(fd) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<std::ffi::c_int>().ok())
        else {
            continue;
        };
        if fd >= 3 {
            // SAFETY: Setting `FD_CLOEXEC` via `F_SETFD` on an open fd is idempotent and
            // safe even for `read_dir`'s own fd; the kernel closes all marked fds on `exec()`.
            unsafe {
                fcntl(fd, F_SETFD, FD_CLOEXEC);
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn close_inherited_fds() {
    #[cfg(any(
        all(target_arch = "x86_64", target_pointer_width = "64"),
        target_arch = "aarch64",
        target_arch = "x86",
        target_arch = "arm",
        target_arch = "riscv64",
        target_arch = "powerpc64",
        target_arch = "s390x",
        target_arch = "loongarch64",
    ))]
    {
        const SYS_CLOSE_RANGE: std::ffi::c_long = 436;
        const CLOSE_RANGE_CLOEXEC: std::ffi::c_uint = 1 << 2;

        // SAFETY: `syscall` is a standard Linux libc symbol linked by `std`.
        unsafe extern "C" {
            fn syscall(number: std::ffi::c_long, ...) -> std::ffi::c_long;
        }

        // SAFETY: `SYS_close_range(3, u32::MAX, CLOSE_RANGE_CLOEXEC)` marks every open
        // descriptor >= 3 with `FD_CLOEXEC` in one kernel call without dereferencing
        // user memory or closing descriptors before `exec()`.
        let ret = unsafe {
            syscall(
                SYS_CLOSE_RANGE,
                3u32 as std::ffi::c_uint,
                u32::MAX as std::ffi::c_uint,
                CLOSE_RANGE_CLOEXEC,
            )
        };
        if ret == 0 {
            return;
        }
        let err = std::io::Error::last_os_error();
        if !matches!(
            err.kind(),
            std::io::ErrorKind::Unsupported | std::io::ErrorKind::InvalidInput
        ) {
            return;
        }
    }

    close_inherited_fds_procfs();
}

#[cfg(target_os = "linux")]
fn main() {
    use std::os::unix::process::CommandExt;

    let args = match parse_args(std::env::args_os().skip(1)) {
        Ok(ParseOutcome::Help) => {
            println!("{USAGE}");
            std::process::exit(0);
        }
        Ok(ParseOutcome::Run(a)) => a,
        Err(e) => {
            eprintln!("bssh-jail: {e}\n{USAGE}");
            std::process::exit(2);
        }
    };
    if let Err(e) = jail(&args.read, args.allow_partial) {
        eprintln!("bssh-jail: {e}");
        std::process::exit(EXIT_NO_JAIL);
    }
    close_inherited_fds();
    let err = std::process::Command::new("/bin/sh")
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", "/nonexistent")
        .env("LC_ALL", "C")
        .arg("-c")
        .arg(&args.command)
        .exec();
    eprintln!("bssh-jail: cannot run /bin/sh: {err}");
    std::process::exit(127);
}

#[cfg(target_os = "linux")]
fn detect_fs_abi() -> Result<landlock::ABI, String> {
    use landlock::{ABI, Access, AccessFs, CompatLevel, Compatible, Ruleset, RulesetAttr};

    for abi in [ABI::V6, ABI::V5, ABI::V4, ABI::V3, ABI::V2, ABI::V1] {
        if Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(AccessFs::from_all(abi))
            .is_ok()
        {
            return Ok(abi);
        }
    }

    match Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V1))
    {
        Ok(_) => Ok(ABI::V1),
        Err(e) => Err(format!(
            "mandatory Landlock filesystem restriction (AccessFs, ABI >= 1) is unavailable: {e}"
        )),
    }
}

#[cfg(target_os = "linux")]
fn jail(extra_read: &[PathBuf], allow_partial: bool) -> Result<(), String> {
    use landlock::{
        ABI, Access, AccessFs, AccessNet, CompatLevel, Compatible, PathBeneath, PathFd,
        PathFdError, Ruleset, RulesetAttr, RulesetCreatedAttr, RulesetStatus, Scope,
    };

    // Filesystem read-only confinement (`AccessFs`) is the mandatory baseline on all
    // Landlock-capable kernels (Linux 5.13+, ABI V1+). Network restrictions (ABI V4+,
    // Linux 6.7+) and IPC scopes (ABI V6+, Linux 6.12+) are layered opportunistically
    // so older kernels do not fail closed with `PartiallyEnforced`.
    let fs_abi = detect_fs_abi()?;
    let net_supported = fs_abi >= ABI::V4
        && Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .handle_access(AccessNet::from_all(fs_abi))
            .is_ok();
    let scope_supported = fs_abi >= ABI::V6
        && Ruleset::default()
            .set_compatibility(CompatLevel::HardRequirement)
            .scope(Scope::AbstractUnixSocket | Scope::Signal)
            .is_ok();

    let system_read = AccessFs::from_read(fs_abi); // execute, read file, read dir
    let extra_read_rights = AccessFs::ReadFile | AccessFs::ReadDir;

    let mut builder = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(fs_abi))
        .map_err(|e| format!("Landlock AccessFs (ABI v{fs_abi}) failed: {e}"))?;
    if net_supported {
        builder = builder
            .handle_access(AccessNet::from_all(fs_abi))
            .map_err(|e| format!("Landlock AccessNet (ABI v{fs_abi}) failed: {e}"))?;
    }
    if scope_supported {
        builder = builder
            .scope(Scope::AbstractUnixSocket | Scope::Signal)
            .map_err(|e| format!("Landlock Scope (ABI v{fs_abi}) failed: {e}"))?;
    }
    let mut ruleset = builder
        .create()
        .map_err(|e| format!("cannot create Landlock ruleset (ABI v{fs_abi}): {e}"))?;

    for path in SYSTEM_READ_PATHS {
        // A system path that doesn't exist on this host grants nothing.
        let Ok(fd) = PathFd::new(path) else { continue };
        ruleset = ruleset
            .add_rule(PathBeneath::new(fd, system_read))
            .map_err(|e| format!("cannot allow reading {path}: {e}"))?;
    }
    for path in extra_read {
        let fd = match PathFd::new(path) {
            Ok(fd) => fd,
            Err(PathFdError::OpenCall { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                continue;
            }
            Err(e) => {
                return Err(format!("cannot open --read path {}: {e}", path.display()));
            }
        };
        ruleset = ruleset
            .add_rule(PathBeneath::new(fd, extra_read_rights))
            .map_err(|e| format!("cannot allow reading {}: {e}", path.display()))?;
    }
    if let Ok(fd) = PathFd::new("/dev/null") {
        let mut rights = AccessFs::ReadFile | AccessFs::WriteFile;
        if fs_abi >= ABI::V3 {
            rights |= AccessFs::Truncate;
        }
        ruleset = ruleset
            .add_rule(PathBeneath::new(fd, rights))
            .map_err(|e| format!("cannot allow /dev/null: {e}"))?;
    }

    let status = ruleset
        .restrict_self()
        .map_err(|e| format!("cannot enforce Landlock ruleset (ABI v{fs_abi}): {e}"))?;
    match status.ruleset {
        RulesetStatus::FullyEnforced => Ok(()),
        RulesetStatus::PartiallyEnforced if allow_partial => Ok(()),
        RulesetStatus::PartiallyEnforced => Err(format!(
            "kernel only partially enforced Landlock (ABI v{fs_abi}, net={net_supported}, scope={scope_supported}, status={:?}; pass --allow-partial to allow)",
            status.landlock
        )),
        RulesetStatus::NotEnforced => Err(format!(
            "this kernel did not enforce Landlock (ABI v{fs_abi}, status={:?})",
            status.landlock
        )),
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    match parse_args(std::env::args_os().skip(1)) {
        Ok(ParseOutcome::Help) => {
            println!("{USAGE}");
            std::process::exit(0);
        }
        Ok(ParseOutcome::Run(_)) => {
            let _ = SYSTEM_READ_PATHS;
            eprintln!("bssh-jail: Landlock needs Linux");
            std::process::exit(EXIT_NO_JAIL);
        }
        Err(e) => {
            eprintln!("bssh-jail: {e}\n{USAGE}");
            std::process::exit(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<ParseOutcome, String> {
        parse_args(args.iter().map(OsString::from))
    }

    #[test]
    fn parses_reads_deduplicates_and_handles_help() {
        assert_eq!(
            p(&[
                "--read", "/var/log", "--read", "/etc", "--read", "/var/log", "--", "ls -l"
            ]),
            Ok(ParseOutcome::Run(Args {
                allow_partial: false,
                read: vec![PathBuf::from("/var/log"), PathBuf::from("/etc")],
                command: OsString::from("ls -l"),
            }))
        );
        assert_eq!(
            p(&["--allow-partial", "--read", "/var/log", "--", "true"]),
            Ok(ParseOutcome::Run(Args {
                allow_partial: true,
                read: vec![PathBuf::from("/var/log")],
                command: OsString::from("true"),
            }))
        );
        assert_eq!(p(&["--help"]), Ok(ParseOutcome::Help));
        assert_eq!(p(&["-h"]), Ok(ParseOutcome::Help));
        assert_eq!(
            p(&["--", "--help"]),
            Ok(ParseOutcome::Run(Args {
                allow_partial: false,
                read: vec![],
                command: OsString::from("--help"),
            })),
            "everything after -- is the command"
        );
    }

    #[test]
    fn refuses_malformed_calls() {
        assert!(p(&[]).is_err());
        assert!(p(&["--read"]).is_err());
        assert!(p(&["--read", "/x"]).is_err());
        assert!(p(&["--"]).is_err());
        assert!(p(&["--", "a", "b"]).is_err());
        assert!(p(&["-x", "--", "a"]).is_err());
    }

    #[test]
    fn refuses_unsafe_read_paths() {
        assert!(p(&["--read", "relative/path", "--", "true"]).is_err());
        assert!(p(&["--read", "./etc", "--", "true"]).is_err());
        assert!(p(&["--read", "/var/../etc", "--", "true"]).is_err());
        assert!(p(&["--read", "/..", "--", "true"]).is_err());
        assert!(p(&["--read", "/", "--", "true"]).is_err());
        assert!(p(&["--read", "//", "--", "true"]).is_err());
        assert!(p(&["--read", "/.", "--", "true"]).is_err());
    }
}
