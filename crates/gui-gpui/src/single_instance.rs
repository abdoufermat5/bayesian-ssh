//! Single-instance lock and activation IPC for `bayesian-ssh-gpui`.
//!
//! Ensures launching `bssh gui` or clicking the desktop launcher while an instance
//! is already running (visible or closed to the system tray) brings the existing
//! window forward instead of spawning duplicate windows and tray icons.

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};

const ACTIVATE_MSG: &str = "SHOW\n";
const CONNECT_RETRY_WINDOW: Duration = Duration::from_millis(1500);
const CONNECT_RETRY_STEP: Duration = Duration::from_millis(50);

/// Holds the process-wide single-instance lock and activation socket.
pub struct InstanceGuard {
    _lock_file: File,
    socket_path: PathBuf,
}

impl InstanceGuard {
    /// Removes the IPC socket file on clean shutdown.
    pub fn cleanup(&self) {
        let _ = fs::remove_file(&self.socket_path);
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// Outcome of acquiring the single-instance lock at process startup.
pub enum AcquireOutcome {
    /// This process is the primary GUI instance; invoke `on_activate` whenever a secondary launches.
    Primary {
        guard: InstanceGuard,
        rx: tokio::sync::mpsc::UnboundedReceiver<()>,
    },
    /// Another instance is already running and has been asked to show its window.
    ForwardedToExisting,
}

/// Returns the per-user private runtime directory (`0700` on Unix) for the GUI lock and socket.
pub fn default_instance_dir() -> PathBuf {
    let base = dirs::runtime_dir()
        .or_else(dirs::data_local_dir)
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/state")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("bayesian-ssh")
}

/// Attempts to acquire the single-instance lock in `default_instance_dir()`.
///
/// On non-Unix platforms or unexpected filesystem errors, gracefully returns a primary
/// dummy guard or proceeds so the desktop app never fails to launch.
pub fn acquire_or_activate() -> std::io::Result<AcquireOutcome> {
    acquire_or_activate_in(&default_instance_dir())
}

/// Same as [`acquire_or_activate`] using an explicit directory (used by unit tests).
#[cfg(unix)]
pub fn acquire_or_activate_in(dir: &Path) -> std::io::Result<AcquireOutcome> {
    fs::create_dir_all(dir)?;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));

    let lock_path = dir.join("gui.lock");
    let socket_path = dir.join("gui.sock");

    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)?;
    let _ = fs::set_permissions(&lock_path, fs::Permissions::from_mode(0o600));

    match lock_file.try_lock() {
        Ok(()) => {
            // We own the exclusive lock: any pre-existing socket file is stale.
            let _ = fs::remove_file(&socket_path);
            let listener = UnixListener::bind(&socket_path)?;
            let _ = fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600));

            let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
            let _ = thread::Builder::new()
                .name("bssh-single-instance".to_string())
                .spawn(move || {
                    for stream in listener.incoming() {
                        let Ok(stream) = stream else {
                            continue;
                        };
                        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                        let mut line = String::new();
                        if BufReader::new(stream).read_line(&mut line).is_ok() {
                            let cmd = line.trim();
                            if (cmd.is_empty() || cmd.eq_ignore_ascii_case("SHOW"))
                                && tx.send(()).is_err()
                            {
                                break;
                            }
                        }
                    }
                });

            Ok(AcquireOutcome::Primary {
                guard: InstanceGuard {
                    _lock_file: lock_file,
                    socket_path,
                },
                rx,
            })
        }
        Err(_) => {
            // Another instance holds the lock; notify it (retrying briefly if it is still starting up).
            let deadline = Instant::now() + CONNECT_RETRY_WINDOW;
            loop {
                if let Ok(mut stream) = UnixStream::connect(&socket_path) {
                    let _ = stream.write_all(ACTIVATE_MSG.as_bytes());
                    let _ = stream.flush();
                    return Ok(AcquireOutcome::ForwardedToExisting);
                }
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(CONNECT_RETRY_STEP);
            }
            Ok(AcquireOutcome::ForwardedToExisting)
        }
    }
}

#[cfg(not(unix))]
pub fn acquire_or_activate_in(dir: &Path) -> std::io::Result<AcquireOutcome> {
    fs::create_dir_all(dir)?;
    let lock_file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(dir.join("gui.lock"))?;
    let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
    Ok(AcquireOutcome::Primary {
        guard: InstanceGuard {
            _lock_file: lock_file,
            socket_path: dir.join("gui.sock"),
        },
        rx,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("bssh-si-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&path).expect("create test dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn secondary_launch_forwards_show_to_primary() {
        let dir = TestDir::new();
        let AcquireOutcome::Primary { guard, mut rx } =
            acquire_or_activate_in(dir.path()).expect("primary acquire")
        else {
            panic!("expected primary outcome");
        };

        let second = acquire_or_activate_in(dir.path()).expect("secondary acquire");
        assert!(matches!(second, AcquireOutcome::ForwardedToExisting));

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut received = false;
        while Instant::now() < deadline {
            if rx.try_recv().is_ok() {
                received = true;
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(received, "primary must receive activation signal");

        let sock = dir.path().join("gui.sock");
        assert!(sock.exists());
        drop(guard);
        assert!(!sock.exists(), "socket must be cleaned up on drop");
    }

    #[test]
    fn stale_socket_is_replaced_when_no_primary_holds_lock() {
        let dir = TestDir::new();
        let sock = dir.path().join("gui.sock");
        fs::write(&sock, b"stale").expect("write stale socket");

        let outcome = acquire_or_activate_in(dir.path()).expect("acquire with stale socket");
        assert!(matches!(outcome, AcquireOutcome::Primary { .. }));
    }
}
