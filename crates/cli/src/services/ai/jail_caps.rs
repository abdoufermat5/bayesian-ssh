//! Per-host cache of probed Landlock (`setpriv --landlock-access` vs `bssh-jail`)
//! capabilities.
//!
//! Without this cache, every Landlock-jailed command runs up to five
//! `setpriv --landlock-access <cap> true` probe subprocesses before executing the
//! real command. `jail::probe_with_agent` already probes Landlock on first contact
//! with a host, so it emits a capability marker line; subsequent jailed commands
//! skip all probe subprocesses and invoke `exec setpriv` (or `bssh-jail`) directly.

use super::jail::{
    EXIT_NO_JAIL, HELPER_REL_PATH, JailSpec, SYSTEM_READ_PATHS, quoted_list, shell_quote,
    user_roots, wrap_with,
};
use super::types::JailKind;
use crate::models::Connection;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const CAPS_PREFIX: &str = "bssh-landlock-caps:";
const CAPS_TTL: Duration = Duration::from_secs(15 * 60);
const MAX_CACHED_HOSTS: usize = 128;

/// Probed Landlock capabilities on a remote host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LandlockCaps {
    /// True when `setpriv --landlock-access fs:make-dir true` succeeded; false when
    /// the host relies on the `bssh-jail` helper instead.
    pub setpriv: bool,
    pub truncate: bool,
    pub ioctl_dev: bool,
    pub resolve_unix: bool,
    pub net: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct HostCapsKey {
    host: String,
    port: u16,
    user: String,
    bastion: Option<String>,
}

impl HostCapsKey {
    fn from_conn(conn: &Connection) -> Self {
        Self {
            host: conn.host.clone(),
            port: conn.port,
            user: conn.user.clone(),
            bastion: conn.bastion.clone(),
        }
    }
}

struct CachedCaps {
    caps: LandlockCaps,
    recorded_at: Instant,
}

static CAPS_CACHE: OnceLock<Mutex<HashMap<HostCapsKey, CachedCaps>>> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<HostCapsKey, CachedCaps>> {
    CAPS_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Look up cached Landlock capabilities for `conn` if still fresh.
pub(super) fn get(conn: &Connection) -> Option<LandlockCaps> {
    get_at(conn, Instant::now(), CAPS_TTL)
}

fn get_at(conn: &Connection, now: Instant, ttl: Duration) -> Option<LandlockCaps> {
    let key = HostCapsKey::from_conn(conn);
    let mut map = cache().lock().ok()?;
    match map.get(&key) {
        Some(entry) if now.saturating_duration_since(entry.recorded_at) <= ttl => Some(entry.caps),
        Some(_) => {
            map.remove(&key);
            None
        }
        None => None,
    }
}

/// Record probed Landlock capabilities for `conn`.
pub(super) fn record(conn: &Connection, caps: LandlockCaps) {
    record_at(conn, caps, Instant::now(), CAPS_TTL);
}

fn record_at(conn: &Connection, caps: LandlockCaps, now: Instant, ttl: Duration) {
    if let Ok(mut map) = cache().lock() {
        let key = HostCapsKey::from_conn(conn);
        if map.len() >= MAX_CACHED_HOSTS && !map.contains_key(&key) {
            map.retain(|_, v| now.saturating_duration_since(v.recorded_at) <= ttl);
            if map.len() >= MAX_CACHED_HOSTS
                && let Some(oldest) = map
                    .iter()
                    .min_by_key(|(_, v)| v.recorded_at)
                    .map(|(k, _)| k.clone())
            {
                map.remove(&oldest);
            }
        }
        map.insert(
            key,
            CachedCaps {
                caps,
                recorded_at: now,
            },
        );
    }
}

/// Parse the `bssh-landlock-caps:...` marker line emitted by [`wrap_landlock_probe`].
pub(super) fn parse_caps(stdout: &str) -> Option<LandlockCaps> {
    for line in stdout.lines() {
        let Some(rest) = line.trim().strip_prefix(CAPS_PREFIX) else {
            continue;
        };
        if rest == "helper" {
            return Some(LandlockCaps {
                setpriv: false,
                truncate: false,
                ioctl_dev: false,
                resolve_unix: false,
                net: false,
            });
        }
        let parts: Vec<&str> = rest.split(',').collect();
        if parts.len() == 5 && parts[0] == "setpriv" {
            let bit = |s: &str| match s {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            };
            return Some(LandlockCaps {
                setpriv: true,
                truncate: bit(parts[1])?,
                ioctl_dev: bit(parts[2])?,
                resolve_unix: bit(parts[3])?,
                net: bit(parts[4])?,
            });
        }
    }
    None
}

/// Parse and cache Landlock capabilities from `probe_with_agent` output.
pub(super) fn record_from_probe_output(conn: &Connection, stdout: &str) {
    if let Some(caps) = parse_caps(stdout) {
        record(conn, caps);
    }
}

/// Probe-time Landlock wrapper: identical enforcement to `jail::landlock_script`, plus
/// a single marker line reporting the detected capability bits so subsequent commands
/// can skip all `setpriv --landlock-access ... true` probes.
pub(super) fn wrap_landlock_probe(command: &str) -> anyhow::Result<String> {
    if command.contains('\0') {
        anyhow::bail!("command contains a NUL byte");
    }
    let all: Vec<String> = SYSTEM_READ_PATHS.iter().map(|s| s.to_string()).collect();
    let all = quoted_list(&all);
    let script = format!(
        r#"c=$1
has() {{ setpriv --landlock-access "$1" true >/dev/null 2>&1; }}
if has fs:make-dir; then
  set --
  for p in {all}; do
    [ -e "$p" ] && set -- "$@" --landlock-rule "path-beneath:execute,read-file,read-dir:$p"
  done
  d=read-file,write-file
  t=0; i=0; u=0; n=0
  has fs:truncate && d=$d,truncate && t=1
  has fs:ioctl-dev && d=$d,ioctl-dev && i=1
  set -- "$@" --landlock-rule "path-beneath:$d:/dev/null"
  if has fs:resolve-unix; then
    u=1
    for p in /run/dbus /run/systemd; do
      [ -e "$p" ] && set -- "$@" --landlock-rule "path-beneath:resolve-unix:$p"
    done
  fi
  if has net; then
    n=1
    echo "{CAPS_PREFIX}setpriv,$t,$i,$u,$n"
    exec setpriv --landlock-access fs --landlock-access net "$@" -- sh -c "$c"
  fi
  echo "{CAPS_PREFIX}setpriv,$t,$i,$u,$n"
  exec setpriv --landlock-access fs "$@" -- sh -c "$c"
fi
j="${{HOME:-/nonexistent}}/{HELPER_REL_PATH}"
if [ -x "$j" ]; then
  echo "{CAPS_PREFIX}helper"
  exec "$j" -- "$c"
fi
echo 'bssh: no read-only jail on this host (setpriv without Landlock, no bssh-jail)' >&2
exit {EXIT_NO_JAIL}
"#
    );
    Ok(format!(
        "sh -c {} bssh-jail {}",
        shell_quote(&script),
        shell_quote(command)
    ))
}

/// Fast-path Landlock wrapper when the host's capabilities are already known:
/// emits zero `setpriv ... true` probe subprocesses and fails closed on any error.
pub(super) fn landlock_fast_script(spec: &JailSpec, caps: LandlockCaps) -> String {
    let roots = user_roots(spec);
    if !caps.setpriv {
        let user = quoted_list(&roots);
        let helper_args = if roots.is_empty() {
            String::new()
        } else {
            format!("for p in {user}; do set -- \"$@\" --read \"$p\"; done\n  ")
        };
        return format!(
            r#"c=$1
j="${{HOME:-/nonexistent}}/{HELPER_REL_PATH}"
if [ -x "$j" ]; then
  set --
  {helper_args}exec "$j" "$@" -- "$c"
fi
echo 'bssh: no read-only jail on this host (setpriv without Landlock, no bssh-jail)' >&2
exit {EXIT_NO_JAIL}
"#
        );
    }

    let mut all: Vec<String> = SYSTEM_READ_PATHS.iter().map(|s| s.to_string()).collect();
    all.extend(roots.iter().cloned());
    let all = quoted_list(&all);

    let mut devnull = String::from("read-file,write-file");
    if caps.truncate {
        devnull.push_str(",truncate");
    }
    if caps.ioctl_dev {
        devnull.push_str(",ioctl-dev");
    }
    let unix_rules = if caps.resolve_unix {
        "for p in /run/dbus /run/systemd; do\n  [ -e \"$p\" ] && set -- \"$@\" --landlock-rule \"path-beneath:resolve-unix:$p\"\ndone\n"
    } else {
        ""
    };
    let net_flag = if caps.net {
        " --landlock-access net"
    } else {
        ""
    };

    format!(
        r#"c=$1
set --
for p in {all}; do
  [ -e "$p" ] && set -- "$@" --landlock-rule "path-beneath:execute,read-file,read-dir:$p"
done
set -- "$@" --landlock-rule "path-beneath:{devnull}:/dev/null"
{unix_rules}exec setpriv --landlock-access fs{net_flag} "$@" -- sh -c "$c"
"#
    )
}

/// Wrap `command` using cached Landlock capabilities for `conn` when available,
/// falling back to the self-probing wrapper otherwise.
pub(super) fn wrap_with_cached(
    conn: &Connection,
    kind: JailKind,
    spec: &JailSpec,
    command: &str,
) -> anyhow::Result<String> {
    if kind == JailKind::Landlock
        && let Some(caps) = get(conn)
    {
        if command.contains('\0') {
            anyhow::bail!("command contains a NUL byte");
        }
        let script = landlock_fast_script(spec, caps);
        return Ok(format!(
            "sh -c {} bssh-jail {}",
            shell_quote(&script),
            shell_quote(command)
        ));
    }
    wrap_with(kind, spec, command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn parse_caps_handles_setpriv_and_helper_markers() {
        assert_eq!(
            parse_caps("noise\nbssh-landlock-caps:setpriv,1,0,1,1\nmore"),
            Some(LandlockCaps {
                setpriv: true,
                truncate: true,
                ioctl_dev: false,
                resolve_unix: true,
                net: true,
            })
        );
        assert_eq!(
            parse_caps("bssh-landlock-caps:helper\n"),
            Some(LandlockCaps {
                setpriv: false,
                truncate: false,
                ioctl_dev: false,
                resolve_unix: false,
                net: false,
            })
        );
        assert_eq!(parse_caps("bssh-landlock-caps:setpriv,1,2,0,0"), None);
        assert_eq!(parse_caps("no marker here"), None);
    }

    #[test]
    fn fast_landlock_script_spawns_zero_probe_subprocesses() {
        let dir = tempfile::tempdir().unwrap();
        let setpriv = dir.path().join("setpriv");
        std::fs::write(
            &setpriv,
            "#!/bin/sh\necho \"$*\" >> \"$CALLS_LOG\"\n\
             while [ $# -gt 0 ]; do\n  if [ \"$1\" = -- ]; then shift; exec \"$@\"; fi\n  shift\ndone\nexit 1\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&setpriv, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let log = dir.path().join("calls.log");
        let conn = Connection::new("web-fast".into(), "web-fast.test".into(), "ops".into(), 22);
        let caps = LandlockCaps {
            setpriv: true,
            truncate: true,
            ioctl_dev: false,
            resolve_unix: false,
            net: true,
        };
        record(&conn, caps);
        let spec = JailSpec {
            read_paths: vec!["/var/log/**".into()],
            deny_paths: Vec::new(),
        };
        let wrapped = wrap_with_cached(&conn, JailKind::Landlock, &spec, "echo fast-ok").unwrap();
        let out = Command::new("sh")
            .arg("-c")
            .arg(&wrapped)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
            .env("CALLS_LOG", &log)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), "fast-ok\n");
        let calls: Vec<String> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        // Exactly ONE setpriv invocation (the real exec), ZERO probe calls!
        assert_eq!(calls.len(), 1, "expected 1 setpriv call, got {calls:?}");
        assert!(calls[0].contains("--landlock-access fs --landlock-access net"));
        assert!(calls[0].contains("path-beneath:read-file,write-file,truncate:/dev/null"));
        assert!(!calls[0].contains("ioctl-dev"));
        assert!(!calls[0].contains("resolve-unix"));
    }

    #[test]
    fn probe_script_emits_marker_and_caps_ttl_expires() {
        let dir = tempfile::tempdir().unwrap();
        let setpriv = dir.path().join("setpriv");
        std::fs::write(
            &setpriv,
            "#!/bin/sh\n\
             if [ \"$1\" = --landlock-access ] && [ \"$3\" = true ]; then\n\
               [ \"$2\" = net ] && exit 1\n\
               exit 0\n\
             fi\n\
             while [ $# -gt 0 ]; do\n  if [ \"$1\" = -- ]; then shift; exec \"$@\"; fi\n  shift\ndone\nexit 1\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&setpriv, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let wrapped = wrap_landlock_probe("echo trial-ran").unwrap();
        let out = Command::new("sh")
            .arg("-c")
            .arg(&wrapped)
            .env("PATH", format!("{}:/usr/bin:/bin", dir.path().display()))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("trial-ran"));
        let caps = parse_caps(&stdout).expect("caps marker parsed");
        assert_eq!(
            caps,
            LandlockCaps {
                setpriv: true,
                truncate: true,
                ioctl_dev: true,
                resolve_unix: true,
                net: false,
            }
        );

        // Verify TTL expiration on cache lookup.
        let conn = Connection::new("ttl-host".into(), "ttl.test".into(), "ops".into(), 22);
        let t0 = Instant::now();
        record_at(&conn, caps, t0, CAPS_TTL);
        assert_eq!(
            get_at(&conn, t0 + Duration::from_secs(60), CAPS_TTL),
            Some(caps)
        );
        assert_eq!(
            get_at(&conn, t0 + CAPS_TTL + Duration::from_secs(1), CAPS_TTL),
            None
        );
    }
}
