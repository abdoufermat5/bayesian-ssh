//! Non-blocking background update checker, installer, and desktop update helpers.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use anyhow::{Context, Result, anyhow};
use bayesian_ssh::services::update::{
    APP_INFO, ApplyOptions, ApplyOutcome, ElevationMode, InstallMethod, ReleaseInfo, UpdateCache,
    UpdateProgress, VerificationReport, check_for_update_sync, default_cache_path,
    detect_install_method, is_newer, load_cache, perform_update_sync, update_check_disabled_by_env,
};
use chrono::{DateTime, Utc};

use crate::events::{CoreEvent, EventBus, ToastLevel};
use crate::settings_store::UpdateChannelSetting;

const CURRENT_VERSION: &str = APP_INFO.version;

/// UI-facing lifecycle state of the desktop auto-updater.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateUiStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading {
        asset: String,
        bytes_done: u64,
        bytes_total: Option<u64>,
    },
    Verifying,
    Installing,
    ReadyToRestart {
        version: String,
        verification: VerificationReport,
    },
    ManualRequired {
        version: String,
        command: String,
        downloaded_path: Option<PathBuf>,
        reason: String,
    },
    Error(String),
}

/// Snapshot of update state exposed synchronously to GPUI views.
#[derive(Debug, Clone)]
pub struct UpdateStateSnapshot {
    pub current_version: String,
    pub install_method: InstallMethod,
    pub status: UpdateUiStatus,
    pub last_checked_at: Option<DateTime<Utc>>,
}

impl UpdateStateSnapshot {
    #[cfg(test)]
    pub(crate) fn idle_for_test(install_method: InstallMethod) -> Self {
        Self {
            current_version: CURRENT_VERSION.to_string(),
            install_method,
            status: UpdateUiStatus::Idle,
            last_checked_at: None,
        }
    }

    /// Returns the available or ready-to-restart version string, if any.
    pub fn available_version(&self) -> Option<&str> {
        match &self.status {
            UpdateUiStatus::Available(release) => Some(release.version.as_str()),
            UpdateUiStatus::ReadyToRestart { version, .. } => Some(version.as_str()),
            _ => None,
        }
    }

    /// Returns `true` while an update check, download, verification, or install is running.
    pub fn is_busy(&self) -> bool {
        matches!(
            self.status,
            UpdateUiStatus::Checking
                | UpdateUiStatus::Downloading { .. }
                | UpdateUiStatus::Verifying
                | UpdateUiStatus::Installing
        )
    }

    /// Returns `true` once an update has been installed and awaits an app restart.
    pub fn is_ready_to_restart(&self) -> bool {
        matches!(self.status, UpdateUiStatus::ReadyToRestart { .. })
    }

    /// Multi-line diagnostics summary formatted for the "Copy Diagnostics" action.
    pub fn diagnostics_text(&self, channel: UpdateChannelSetting) -> String {
        format!(
            "{} v{}\nOS/Arch: {}/{}\nInstall Method: {}\nUpdate Channel: {}\nMaintainer: {} ({})\nRepository: {}",
            APP_INFO.name,
            self.current_version,
            APP_INFO.os,
            APP_INFO.arch,
            self.install_method.display_label(),
            channel.label(),
            APP_INFO.maintainer,
            APP_INFO.maintainer_url,
            APP_INFO.repository_url,
        )
    }
}

enum UpdaterMessage {
    Checked {
        checked_at: DateTime<Utc>,
        update_available: bool,
        latest: ReleaseInfo,
        install_method: InstallMethod,
    },
    CheckFailed {
        error: String,
        silent: bool,
    },
    Progress(UpdateProgress),
    InstallFinished {
        version: String,
        outcome: ApplyOutcome,
    },
    InstallFailed(String),
}

struct BusyGuard {
    busy: Arc<AtomicBool>,
    armed: bool,
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        if self.armed {
            self.busy.store(false, Ordering::Release);
        }
    }
}

/// Non-blocking handle coordinating background update checks and installations.
pub struct LiveUpdater {
    bus: EventBus,
    tx: mpsc::Sender<UpdaterMessage>,
    rx: Mutex<mpsc::Receiver<UpdaterMessage>>,
    busy: Arc<AtomicBool>,
}

impl LiveUpdater {
    pub fn new(bus: EventBus) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            bus,
            tx,
            rx: Mutex::new(rx),
            busy: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Returns `true` if a background check or install job is currently active.
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    fn try_claim_busy(&self) -> bool {
        self.busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    /// Fast, network-free initial hydration from local install detection and update cache.
    pub fn hydrate_initial(channel: UpdateChannelSetting) -> UpdateStateSnapshot {
        let install_method = detect_install_method();
        hydrate_from_cache(
            CURRENT_VERSION,
            install_method,
            channel,
            load_cache(&default_cache_path()),
        )
    }

    /// Returns `true` when an automatic background update check should run on launch.
    pub fn should_auto_check(channel: UpdateChannelSetting, auto_check_enabled: bool) -> bool {
        if !auto_check_enabled || update_check_disabled_by_env() {
            return false;
        }
        let target = channel.to_update_channel();
        load_cache(&default_cache_path()).is_none_or(|c| !c.is_fresh(target, Utc::now()))
    }

    fn spawn_job<F: FnOnce(&mpsc::Sender<UpdaterMessage>, &EventBus) + Send + 'static>(
        &self,
        name: &str,
        fail: impl FnOnce(String) -> UpdaterMessage,
        job: F,
    ) {
        if !self.try_claim_busy() {
            return;
        }
        let (tx, bus, busy) = (self.tx.clone(), self.bus.clone(), Arc::clone(&self.busy));
        let spawned = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let mut guard = BusyGuard { busy, armed: true };
                job(&tx, &bus);
                guard.armed = false;
            });
        if let Err(err) = spawned {
            self.busy.store(false, Ordering::Release);
            let _ = self
                .tx
                .send(fail(format!("failed to spawn {name} thread: {err}")));
        }
    }

    /// Checks GitHub Releases for updates on a background thread.
    pub fn check_async(
        &self,
        channel: UpdateChannelSetting,
        force_network: bool,
        silent_if_up_to_date: bool,
    ) {
        let ch = channel.to_update_channel();
        self.spawn_job(
            "bssh-update-check",
            |error| UpdaterMessage::CheckFailed {
                error,
                silent: silent_if_up_to_date,
            },
            move |tx, bus| run_check_job(ch, force_network, silent_if_up_to_date, tx, bus),
        );
    }

    /// Downloads, verifies, and installs `release` on a background thread.
    pub fn install_async(
        &self,
        release: ReleaseInfo,
        method: InstallMethod,
        require_signature: bool,
    ) {
        let opts = ApplyOptions {
            elevation: ElevationMode::GuiPkexec,
            include_gui: true,
            require_signature,
            force: false,
        };
        self.spawn_job(
            "bssh-update-install",
            UpdaterMessage::InstallFailed,
            move |tx, bus| run_install_job(release, method, opts, tx, bus),
        );
    }

    /// Drains queued background updater messages into `state` without blocking.
    ///
    /// Returns `true` if `state` changed.
    pub fn poll(&self, state: &mut UpdateStateSnapshot) -> bool {
        let mut changed = false;
        let rx = self.rx.lock().unwrap_or_else(|p| p.into_inner());
        while let Ok(msg) = rx.try_recv() {
            changed |= self.apply_message(msg, state);
        }
        changed
    }

    fn apply_message(&self, msg: UpdaterMessage, state: &mut UpdateStateSnapshot) -> bool {
        match msg {
            UpdaterMessage::Checked {
                checked_at,
                update_available,
                latest,
                install_method,
            } => {
                self.busy.store(false, Ordering::Release);
                state.last_checked_at = Some(checked_at);
                state.install_method = install_method;
                state.status = if update_available {
                    UpdateUiStatus::Available(latest)
                } else {
                    UpdateUiStatus::UpToDate
                };
                true
            }
            UpdaterMessage::CheckFailed { error, silent } => {
                self.busy.store(false, Ordering::Release);
                if !silent {
                    state.status = UpdateUiStatus::Error(error);
                    true
                } else if matches!(state.status, UpdateUiStatus::Checking) {
                    state.status = UpdateUiStatus::Idle;
                    true
                } else {
                    false
                }
            }
            UpdaterMessage::Progress(p) => apply_progress(p, state),
            UpdaterMessage::InstallFinished { version, outcome } => {
                self.busy.store(false, Ordering::Release);
                state.status = match outcome {
                    ApplyOutcome::Installed {
                        version,
                        verification,
                        ..
                    } => UpdateUiStatus::ReadyToRestart {
                        version,
                        verification,
                    },
                    ApplyOutcome::ManualCommandRequired {
                        command,
                        downloaded_path,
                        reason,
                    } => UpdateUiStatus::ManualRequired {
                        version,
                        command,
                        downloaded_path,
                        reason,
                    },
                    ApplyOutcome::AlreadyUpToDate { .. } => UpdateUiStatus::UpToDate,
                };
                true
            }
            UpdaterMessage::InstallFailed(error) => {
                self.busy.store(false, Ordering::Release);
                state.status = UpdateUiStatus::Error(error);
                true
            }
        }
    }
}

fn emit_toast(bus: &EventBus, level: ToastLevel, message: String) {
    bus.emit(CoreEvent::Toast { level, message });
}

fn run_check_job(
    channel: bayesian_ssh::services::update::UpdateChannel,
    force_network: bool,
    silent_if_up_to_date: bool,
    tx: &mpsc::Sender<UpdaterMessage>,
    bus: &EventBus,
) {
    match check_for_update_sync(channel, force_network) {
        Ok(res) => {
            let (version, current, avail) = (
                res.latest.version.clone(),
                res.current_version.clone(),
                res.update_available,
            );
            let _ = tx.send(UpdaterMessage::Checked {
                checked_at: res.checked_at,
                update_available: avail,
                latest: res.latest,
                install_method: res.install_method,
            });
            if avail {
                emit_toast(
                    bus,
                    ToastLevel::Info,
                    format!("{} v{version} is available", APP_INFO.name),
                );
            } else if !silent_if_up_to_date {
                emit_toast(
                    bus,
                    ToastLevel::Success,
                    format!("{} is up to date (v{current})", APP_INFO.name),
                );
            }
        }
        Err(err) => {
            let error = err.to_string();
            let _ = tx.send(UpdaterMessage::CheckFailed {
                error: error.clone(),
                silent: silent_if_up_to_date,
            });
            if !silent_if_up_to_date {
                emit_toast(
                    bus,
                    ToastLevel::Error,
                    format!("Update check failed: {error}"),
                );
            }
        }
    }
}

fn run_install_job(
    release: ReleaseInfo,
    method: InstallMethod,
    opts: ApplyOptions,
    tx: &mpsc::Sender<UpdaterMessage>,
    bus: &EventBus,
) {
    let progress_tx = tx.clone();
    let on_progress = move |progress: UpdateProgress| {
        let _ = progress_tx.send(UpdaterMessage::Progress(progress));
    };
    match perform_update_sync(&release, &method, &opts, &on_progress) {
        Ok(outcome) => {
            let (level, message) = match &outcome {
                ApplyOutcome::Installed { version, .. } => (
                    ToastLevel::Success,
                    format!("{} v{version} installed — restart to apply", APP_INFO.name),
                ),
                ApplyOutcome::ManualCommandRequired { reason, .. } => {
                    (ToastLevel::Warning, reason.clone())
                }
                ApplyOutcome::AlreadyUpToDate { version } => (
                    ToastLevel::Success,
                    format!("{} is already up to date (v{version})", APP_INFO.name),
                ),
            };
            let _ = tx.send(UpdaterMessage::InstallFinished {
                version: release.version,
                outcome,
            });
            emit_toast(bus, level, message);
        }
        Err(err) => {
            let error = err.to_string();
            let _ = tx.send(UpdaterMessage::InstallFailed(error.clone()));
            emit_toast(bus, ToastLevel::Error, format!("Update failed: {error}"));
        }
    }
}

fn apply_progress(progress: UpdateProgress, state: &mut UpdateStateSnapshot) -> bool {
    state.status = match progress {
        UpdateProgress::Checking => UpdateUiStatus::Checking,
        UpdateProgress::Downloading {
            asset,
            bytes_done,
            bytes_total,
        } => UpdateUiStatus::Downloading {
            asset,
            bytes_done,
            bytes_total,
        },
        UpdateProgress::Verifying => UpdateUiStatus::Verifying,
        UpdateProgress::Installing => UpdateUiStatus::Installing,
        UpdateProgress::Complete { .. } | UpdateProgress::Failed(_) => return false,
    };
    true
}

fn hydrate_from_cache(
    current_version: &str,
    install_method: InstallMethod,
    channel: UpdateChannelSetting,
    cache: Option<UpdateCache>,
) -> UpdateStateSnapshot {
    let target = channel.to_update_channel();
    let (status, last_checked_at) = match cache {
        Some(entry) if entry.channel == target => {
            let status = if is_newer(&entry.release.version, current_version) {
                UpdateUiStatus::Available(entry.release)
            } else {
                UpdateUiStatus::UpToDate
            };
            (status, Some(entry.checked_at))
        }
        _ => (UpdateUiStatus::Idle, None),
    };
    UpdateStateSnapshot {
        current_version: current_version.to_string(),
        install_method,
        status,
        last_checked_at,
    }
}

/// Opens an `https://` URL in the system default browser as a detached process.
pub fn open_external_url(url: &str) -> Result<()> {
    if !url.starts_with("https://") {
        return Err(anyhow!("refusing to open non-HTTPS URL: {url}"));
    }
    #[cfg(target_os = "linux")]
    let mut cmd = Command::new("xdg-open");
    #[cfg(target_os = "macos")]
    let mut cmd = Command::new("open");
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    return Err(anyhow!(
        "opening external URLs is not supported on this platform"
    ));

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    cmd.arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("failed to open external URL '{url}'"))
        .map(|_| ())
}

/// Spawns a detached instance of the current executable so the app can restart after updating.
pub fn spawn_restarted_app() -> Result<()> {
    let exe = std::env::current_exe().context("failed to resolve current executable path")?;
    Command::new(exe)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("failed to spawn restarted application process")
        .map(|_| ())
}

#[cfg(test)]
#[path = "update_live_tests.rs"]
mod tests;
