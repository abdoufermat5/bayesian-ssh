//! Non-blocking background update checker, installer, and desktop update helpers.

mod runner;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};

#[cfg(test)]
use bayesian_ssh::services::update::UpdateCache;
use bayesian_ssh::services::update::{
    APP_INFO, ApplyOptions, ApplyOutcome, ElevationMode, InstallMethod, ReleaseInfo,
    UpdateProgress, VerificationReport, default_cache_path, detect_install_method, load_cache,
    update_check_disabled_by_env,
};
use chrono::{DateTime, Utc};

use self::runner::{apply_progress, hydrate_from_cache, run_check_job, run_install_job};
pub use self::runner::{open_external_url, spawn_restarted_app};
use crate::events::EventBus;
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

#[cfg(test)]
#[path = "../update_live_tests.rs"]
mod tests;
