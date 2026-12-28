use std::process::{Command, Stdio};
use std::sync::mpsc;

use anyhow::{Context, Result, anyhow};
use bayesian_ssh::services::update::{
    APP_INFO, ApplyOptions, ApplyOutcome, InstallMethod, ReleaseInfo, UpdateCache, UpdateProgress,
    check_for_update_sync, is_newer, perform_update_sync,
};

use super::{UpdateStateSnapshot, UpdateUiStatus, UpdaterMessage};
use crate::events::{CoreEvent, EventBus, ToastLevel};
use crate::settings_store::UpdateChannelSetting;

fn emit_toast(bus: &EventBus, level: ToastLevel, message: String) {
    bus.emit(CoreEvent::Toast { level, message });
}

pub(super) fn run_check_job(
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

pub(super) fn run_install_job(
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

pub(super) fn apply_progress(progress: UpdateProgress, state: &mut UpdateStateSnapshot) -> bool {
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

pub(super) fn hydrate_from_cache(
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
