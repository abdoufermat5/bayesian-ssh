//! Read-only jail: Landlock (setpriv / bssh-jail helper) or bubblewrap wrappers.
//!
//!
//! `wrap` turns a command into one string that is safe to hand to `ssh host '<string>'`
//! (or to a certificate's `force-command`). Whatever shell the remote account uses
//! (bash, fish, csh), the string is a single `sh -c '<script>' bssh-jail '<command>'`:
//! the script is fixed text plus quoted paths, and the command travels as a positional
//! argument, so it is quoted exactly once and never spliced into code.
//!
//! What each jail guarantees:
//! - Landlock (`setpriv --landlock-access ...`, util-linux >= 2.40): no writes anywhere
//!   (except `/dev/null`), reads and execution only under the policy's read paths plus
//!   what programs need to start, no TCP bind/connect where the kernel's Landlock ABI is at
//!   least 4. UDP and unix sockets are not covered on older ABIs. Landlock can only allow,
//!   so the wrapper cannot mask deny paths: those are enforced by the low-privilege
//!   `bssh-agent` principal the jail runs as (`ExecMode::JailedAsAgent`), whose file
//!   permissions apply inside the jail. A Landlock jail running as the connection's login
//!   user therefore does **not** enforce `deny_paths`, and the policy asks before running
//!   anything that is not provably read-only.
//! - Bubblewrap: the whole filesystem read-only, no network or IPC namespace access, a
//!   private `/tmp`, and every literal deny path masked (`--tmpfs` over a directory, a
//!   `/dev/null` bind over a file). Reads are not limited to the read paths.
//! - The `bssh-jail` helper (`~bssh-agent/.local/bin/bssh-jail`, crate `crates/ai-jail`)
//!   does the Landlock job on hosts whose util-linux is too old.

use super::types::{ExecLimits, ExecMode, Executor, JailKind};
use crate::models::Connection;
use std::time::Duration;

/// Where the optional helper lives, relative to the agent user's `$HOME`.
pub const HELPER_REL_PATH: &str = ".local/bin/bssh-jail";

/// Exit code of the wrapper when no jail can be set up. The command did not run.
pub const EXIT_NO_JAIL: i32 = 126;

/// Read-only paths every program needs to start and run basic diagnostics.
pub(super) const SYSTEM_READ_PATHS: &[&str] = &[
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

/// POSIX single-quote `s`. Always quotes; an embedded `'` becomes `'\''`.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// What the jail should allow. `wrap` is `wrap_with` with no deny paths.
#[derive(Debug, Clone, Default)]
pub struct JailSpec {
    /// Policy `read_paths` (globs like `/var/log/**` are cut to their literal directory).
    pub read_paths: Vec<String>,
    /// Policy `deny_paths`. Only fully literal entries can be masked (bubblewrap).
    pub deny_paths: Vec<String>,
}

/// Wrap `command` so it runs read-only, without network, reads limited to `read_paths`.
/// Errors for `JailKind::None`.
///
/// Only the probe uses this. Executors pass the policy's deny paths through
/// [`wrap_with`]; otherwise bubblewrap's masking is never used.
pub fn wrap(kind: JailKind, read_paths: &[String], command: &str) -> anyhow::Result<String> {
    wrap_with(
        kind,
        &JailSpec {
            read_paths: read_paths.to_vec(),
            deny_paths: Vec::new(),
        },
        command,
    )
}

/// `wrap` with deny paths too.
pub fn wrap_with(kind: JailKind, spec: &JailSpec, command: &str) -> anyhow::Result<String> {
    if command.contains('\0') {
        anyhow::bail!("command contains a NUL byte");
    }
    let script = match kind {
        JailKind::Landlock => landlock_script(spec),
        JailKind::Bubblewrap => bubblewrap_script(spec),
        JailKind::None => anyhow::bail!("no jail on this host: nothing to wrap the command in"),
    };
    Ok(format!(
        "sh -c {} bssh-jail {}",
        shell_quote(&script),
        shell_quote(command)
    ))
}

/// The directory a read-path pattern lets the jail read: its literal leading components.
/// `/var/log/**` -> `/var/log`, `/etc/nginx/nginx.conf` -> itself, `**/x` or `rel/` -> none.
pub fn read_root(pattern: &str) -> Option<String> {
    if !pattern.starts_with('/') || pattern.contains('\0') {
        return None;
    }
    let mut root = String::new();
    for part in pattern.split('/').filter(|p| !p.is_empty()) {
        if part == ".." || part == "." {
            return None;
        }
        if part.contains(['*', '?', '[', ']', '{', '}']) {
            break;
        }
        root.push('/');
        root.push_str(part);
    }
    Some(if root.is_empty() { "/".into() } else { root })
}

/// A deny path that can be masked as is: absolute, no glob, no `..`.
fn literal_path(p: &str) -> Option<String> {
    let root = read_root(p)?;
    // `read_root` stops at the first glob: only the whole pattern counts as literal.
    let normalized: String = p
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| format!("/{s}"))
        .collect();
    (root == normalized && root != "/").then_some(root)
}

pub(super) fn quoted_list(paths: &[String]) -> String {
    paths
        .iter()
        .map(|p| shell_quote(p))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn user_roots(spec: &JailSpec) -> Vec<String> {
    let mut roots: Vec<String> = spec
        .read_paths
        .iter()
        .filter_map(|p| read_root(p))
        .collect();
    roots.sort();
    roots.dedup();
    roots
}

fn landlock_script(spec: &JailSpec) -> String {
    let roots = user_roots(spec);
    let mut all: Vec<String> = SYSTEM_READ_PATHS.iter().map(|s| s.to_string()).collect();
    all.extend(roots.iter().cloned());
    let all = quoted_list(&all);
    let user = quoted_list(&roots);
    let helper_args = if roots.is_empty() {
        String::new()
    } else {
        format!("for p in {user}; do set -- \"$@\" --read \"$p\"; done\n  ")
    };
    // `has X` asks setpriv whether this kernel and util-linux handle access class X. The
    // probe runs `true` *inside* the probed ruleset with no allow rules, so it may only
    // use classes `true` doesn't need (never plain `fs`: that would deny executing `true`).
    // Paths that don't exist are skipped: setpriv aborts on a rule it can't open.
    // Rights a ruleset ABI doesn't know are left out the same way (`fs:truncate`, ...).
    format!(
        r#"c=$1
has() {{ setpriv --landlock-access "$1" true >/dev/null 2>&1; }}
if has fs:make-dir; then
  set --
  for p in {all}; do
    [ -e "$p" ] && set -- "$@" --landlock-rule "path-beneath:execute,read-file,read-dir:$p"
  done
  d=read-file,write-file
  has fs:truncate && d=$d,truncate
  has fs:ioctl-dev && d=$d,ioctl-dev
  set -- "$@" --landlock-rule "path-beneath:$d:/dev/null"
  if has fs:resolve-unix; then
    for p in /run/dbus /run/systemd; do
      [ -e "$p" ] && set -- "$@" --landlock-rule "path-beneath:resolve-unix:$p"
    done
  fi
  if has net; then
    exec setpriv --landlock-access fs --landlock-access net "$@" -- sh -c "$c"
  fi
  exec setpriv --landlock-access fs "$@" -- sh -c "$c"
fi
j="${{HOME:-/nonexistent}}/{HELPER_REL_PATH}"
if [ -x "$j" ]; then
  set --
  {helper_args}exec "$j" "$@" -- "$c"
fi
echo 'bssh: no read-only jail on this host (setpriv without Landlock, no bssh-jail)' >&2
exit {EXIT_NO_JAIL}
"#
    )
}

fn bubblewrap_script(spec: &JailSpec) -> String {
    let mut deny: Vec<String> = spec
        .deny_paths
        .iter()
        .filter_map(|p| literal_path(p))
        .collect();
    deny.sort();
    deny.dedup();
    let masks = if deny.is_empty() {
        String::new()
    } else {
        format!(
            r#"for m in {}; do
  if [ -d "$m" ]; then set -- "$@" --tmpfs "$m"
  elif [ -e "$m" ]; then set -- "$@" --ro-bind /dev/null "$m"
  fi
done
"#,
            quoted_list(&deny)
        )
    };
    format!(
        r#"c=$1
set -- --ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --unshare-net --unshare-ipc --die-with-parent --new-session
{masks}exec bwrap "$@" -- sh -c "$c"
"#
    )
}

const OK_MARKER: &str = "bssh-jail-ok";
const READONLY_MARKER: &str = "bssh-jail-readonly";
const WRITABLE_MARKER: &str = "bssh-jail-writable";

/// Trial command: prints a marker, and says whether it could create a file.
/// `/var/tmp` is on the read-only side in both jails (bubblewrap only replaces `/tmp`).
fn trial_command() -> String {
    format!(
        "f=/var/tmp/.bssh-jail-probe-$$; echo {OK_MARKER}; \
         if (: > \"$f\") 2>/dev/null; then rm -f \"$f\"; echo {WRITABLE_MARKER}; \
         else echo {READONLY_MARKER}; fi"
    )
}

/// Find the best jail the host supports (runs a few probe commands via `exec`, Plain mode).
///
/// A jail counts only if the wrapped trial command ran and could not write. Transport
/// failures are errors; a jail that doesn't work is just not chosen.
pub async fn probe(conn: &Connection, exec: &dyn Executor) -> anyhow::Result<JailKind> {
    let limits = ExecLimits {
        timeout: Duration::from_secs(20),
        max_output_bytes: 4096,
    };
    for kind in [JailKind::Landlock, JailKind::Bubblewrap] {
        let wrapped = wrap(kind, &[], &trial_command())?;
        let res = exec.exec(conn, &wrapped, ExecMode::Plain, limits).await?;
        if res.exit_code == Some(0)
            && res.stdout.contains(OK_MARKER)
            && res.stdout.contains(READONLY_MARKER)
            && !res.stdout.contains(WRITABLE_MARKER)
        {
            return Ok(kind);
        }
    }
    Ok(JailKind::None)
}

const AGENT_YES: &str = "bssh-agent-uid:yes";
const AGENT_NO: &str = "bssh-agent-uid:no";

fn kind_tag(kind: JailKind) -> &'static str {
    match kind {
        JailKind::Landlock => "landlock",
        JailKind::Bubblewrap => "bubblewrap",
        JailKind::None => "none",
    }
}

/// Trial command tagged with the jail kind, for the combined probe below.
fn tagged_trial(kind: JailKind) -> String {
    let tag = kind_tag(kind);
    format!(
        "f=/var/tmp/.bssh-jail-probe-$$; echo bssh-jail-{tag}-ok; \
         if (: > \"$f\") 2>/dev/null; then rm -f \"$f\"; echo bssh-jail-{tag}-writable; \
         else echo bssh-jail-{tag}-readonly; fi"
    )
}

/// Did `kind`'s tagged trial run and prove the jail read-only?
fn tagged_trial_works(stdout: &str, kind: JailKind) -> bool {
    let tag = kind_tag(kind);
    stdout.contains(&format!("bssh-jail-{tag}-ok"))
        && stdout.contains(&format!("bssh-jail-{tag}-readonly"))
        && !stdout.contains(&format!("bssh-jail-{tag}-writable"))
}

/// [`probe`] plus the `bssh-agent` check in one remote script.
///
/// Through a bastion every extra exec pays for another login; first contact needs the
/// jail kind and the agent user together, so ask once. A jail counts under the same rule
/// as [`probe`]; the agent user exists when `id -u bssh-agent` succeeds.
pub async fn probe_with_agent(
    conn: &Connection,
    exec: &dyn Executor,
) -> anyhow::Result<(JailKind, bool)> {
    let limits = ExecLimits {
        // Two jail trials plus one `id`: the same total the separate probes got.
        timeout: Duration::from_secs(50),
        max_output_bytes: 8192,
    };
    let landlock = super::jail_caps::wrap_landlock_probe(&tagged_trial(JailKind::Landlock))?;
    let bw = JailKind::Bubblewrap;
    let bwrap = wrap(bw, &[], &tagged_trial(bw))?;
    let script = format!(
        "{landlock}; {bwrap}; \
         if id -u bssh-agent >/dev/null 2>&1; then echo {AGENT_YES}; else echo {AGENT_NO}; fi"
    );
    let res = exec.exec(conn, &script, ExecMode::Plain, limits).await?;
    if res.timed_out {
        anyhow::bail!("enforcement probe timed out");
    }
    if res.truncated {
        // The agent marker is at the end; a cut-off answer must not be cached as "no agent".
        anyhow::bail!("enforcement probe output was cut off");
    }
    let jail = if tagged_trial_works(&res.stdout, JailKind::Landlock) {
        super::jail_caps::record_from_probe_output(conn, &res.stdout);
        JailKind::Landlock
    } else if tagged_trial_works(&res.stdout, JailKind::Bubblewrap) {
        JailKind::Bubblewrap
    } else {
        JailKind::None
    };
    Ok((jail, res.stdout.contains(AGENT_YES)))
}

#[cfg(test)]
#[path = "jail_tests/mod.rs"]
mod tests;
