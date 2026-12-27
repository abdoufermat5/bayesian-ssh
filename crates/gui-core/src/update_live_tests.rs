use super::*;
use bayesian_ssh::services::update::CosignStatus;

fn sample_release(version: &str) -> ReleaseInfo {
    ReleaseInfo {
        tag_name: format!("v{version}"),
        version: version.to_string(),
        prerelease: version.contains('-'),
        html_url: format!("https://github.com/abdoufermat5/bayesian-ssh/releases/tag/v{version}"),
        published_at: Some("2026-12-27T00:00:00Z".into()),
        body: "Release notes".into(),
        assets: Vec::new(),
    }
}

fn sample_verification() -> VerificationReport {
    VerificationReport {
        sha256_verified: true,
        cosign_status: CosignStatus::SkippedNoCosign,
    }
}

fn push_msg(updater: &LiveUpdater, mark_busy: bool, msg: UpdaterMessage) {
    if mark_busy {
        updater.busy.store(true, Ordering::Release);
    }
    updater.tx.send(msg).unwrap();
}

#[test]
fn snapshot_helpers_and_diagnostics() {
    let mut snap = UpdateStateSnapshot::idle_for_test(InstallMethod::DevBuild);
    assert_eq!(snap.available_version(), None);
    assert!(!snap.is_busy());
    assert!(!snap.is_ready_to_restart());

    for busy_status in [
        UpdateUiStatus::Checking,
        UpdateUiStatus::Downloading {
            asset: "bayesian-ssh".into(),
            bytes_done: 50,
            bytes_total: Some(100),
        },
        UpdateUiStatus::Verifying,
        UpdateUiStatus::Installing,
    ] {
        snap.status = busy_status;
        assert!(snap.is_busy());
        assert!(!snap.is_ready_to_restart());
    }

    snap.status = UpdateUiStatus::Available(sample_release("3.1.0"));
    assert_eq!(snap.available_version(), Some("3.1.0"));
    assert!(!snap.is_busy());
    assert!(!snap.is_ready_to_restart());

    snap.status = UpdateUiStatus::ReadyToRestart {
        version: "3.1.0".into(),
        verification: sample_verification(),
    };
    assert_eq!(snap.available_version(), Some("3.1.0"));
    assert!(snap.is_ready_to_restart());

    let diag = snap.diagnostics_text(UpdateChannelSetting::Prerelease);
    for needle in [
        APP_INFO.name,
        snap.current_version.as_str(),
        APP_INFO.os,
        APP_INFO.arch,
        "Development Build",
        "Pre-release",
        APP_INFO.maintainer,
        APP_INFO.repository_url,
    ] {
        assert!(diag.contains(needle), "missing {needle} in diagnostics");
    }
}

#[test]
fn hydrate_from_cache_respects_channel_and_semver() {
    let now = Utc::now();
    let newer = UpdateCache {
        checked_at: now,
        channel: UpdateChannelSetting::Stable.to_update_channel(),
        release: sample_release("99.0.0"),
    };
    let snap = hydrate_from_cache(
        "3.0.0",
        InstallMethod::Cargo,
        UpdateChannelSetting::Stable,
        Some(newer.clone()),
    );
    assert!(matches!(snap.status, UpdateUiStatus::Available(ref r) if r.version == "99.0.0"));
    assert_eq!(snap.last_checked_at, Some(now));

    let mismatch = hydrate_from_cache(
        "3.0.0",
        InstallMethod::Cargo,
        UpdateChannelSetting::Prerelease,
        Some(newer),
    );
    assert_eq!(mismatch.status, UpdateUiStatus::Idle);
    assert_eq!(mismatch.last_checked_at, None);

    let same = UpdateCache {
        checked_at: now,
        channel: UpdateChannelSetting::Stable.to_update_channel(),
        release: sample_release("3.0.0"),
    };
    let up_to_date = hydrate_from_cache(
        "3.0.0",
        InstallMethod::Cargo,
        UpdateChannelSetting::Stable,
        Some(same),
    );
    assert_eq!(up_to_date.status, UpdateUiStatus::UpToDate);
}

#[test]
fn poll_handles_check_progress_and_terminal_transitions() {
    let updater = LiveUpdater::new(EventBus::new());
    let mut state = UpdateStateSnapshot::idle_for_test(InstallMethod::DevBuild);
    assert!(!updater.poll(&mut state));

    let now = Utc::now();
    push_msg(
        &updater,
        true,
        UpdaterMessage::Checked {
            checked_at: now,
            update_available: true,
            latest: sample_release("3.2.0"),
            install_method: InstallMethod::Snap,
        },
    );
    assert!(updater.poll(&mut state));
    assert!(!updater.is_busy());
    assert_eq!(state.last_checked_at, Some(now));
    assert_eq!(state.install_method, InstallMethod::Snap);
    assert_eq!(state.available_version(), Some("3.2.0"));

    // Silent failure preserves Available status and clears busy.
    push_msg(
        &updater,
        true,
        UpdaterMessage::CheckFailed {
            error: "offline".into(),
            silent: true,
        },
    );
    assert!(!updater.poll(&mut state));
    assert!(!updater.is_busy());
    assert_eq!(state.available_version(), Some("3.2.0"));

    // Silent failure reverts Checking back to Idle.
    state.status = UpdateUiStatus::Checking;
    push_msg(
        &updater,
        true,
        UpdaterMessage::CheckFailed {
            error: "offline".into(),
            silent: true,
        },
    );
    assert!(updater.poll(&mut state));
    assert_eq!(state.status, UpdateUiStatus::Idle);

    // Explicit failure surfaces error message.
    push_msg(
        &updater,
        true,
        UpdaterMessage::CheckFailed {
            error: "rate limited".into(),
            silent: false,
        },
    );
    assert!(updater.poll(&mut state));
    assert_eq!(state.status, UpdateUiStatus::Error("rate limited".into()));

    // Progress updates followed by ReadyToRestart.
    push_msg(
        &updater,
        true,
        UpdaterMessage::Progress(UpdateProgress::Downloading {
            asset: "bayesian-ssh-linux-x86_64".into(),
            bytes_done: 1024,
            bytes_total: Some(4096),
        }),
    );
    assert!(updater.poll(&mut state));
    assert!(matches!(
        state.status,
        UpdateUiStatus::Downloading {
            bytes_done: 1024,
            ..
        }
    ));
    assert!(updater.is_busy());

    push_msg(
        &updater,
        false,
        UpdaterMessage::Progress(UpdateProgress::Verifying),
    );
    assert!(updater.poll(&mut state));
    assert_eq!(state.status, UpdateUiStatus::Verifying);

    push_msg(
        &updater,
        false,
        UpdaterMessage::Progress(UpdateProgress::Installing),
    );
    assert!(updater.poll(&mut state));
    assert_eq!(state.status, UpdateUiStatus::Installing);

    push_msg(
        &updater,
        false,
        UpdaterMessage::Progress(UpdateProgress::Complete {
            version: "3.2.0".into(),
            needs_restart: true,
        }),
    );
    assert!(!updater.poll(&mut state));
    assert_eq!(state.status, UpdateUiStatus::Installing);

    push_msg(
        &updater,
        false,
        UpdaterMessage::InstallFinished {
            version: "3.2.0".into(),
            outcome: ApplyOutcome::Installed {
                version: "3.2.0".into(),
                verification: sample_verification(),
                needs_restart: true,
            },
        },
    );
    assert!(updater.poll(&mut state));
    assert!(!updater.is_busy());
    assert!(state.is_ready_to_restart());

    // ManualRequired outcome.
    push_msg(
        &updater,
        true,
        UpdaterMessage::InstallFinished {
            version: "3.3.0".into(),
            outcome: ApplyOutcome::ManualCommandRequired {
                command: "sudo snap refresh bayesian-ssh".into(),
                downloaded_path: None,
                reason: "Snap manages updates".into(),
            },
        },
    );
    assert!(updater.poll(&mut state));
    assert!(!updater.is_busy());
    assert!(
        matches!(state.status, UpdateUiStatus::ManualRequired { ref version, .. } if version == "3.3.0")
    );

    // InstallFailed outcome.
    push_msg(
        &updater,
        true,
        UpdaterMessage::InstallFailed("checksum mismatch".into()),
    );
    assert!(updater.poll(&mut state));
    assert!(!updater.is_busy());
    assert_eq!(
        state.status,
        UpdateUiStatus::Error("checksum mismatch".into())
    );
}

#[test]
fn open_external_url_rejects_non_https() {
    assert!(open_external_url("http://example.com").is_err());
    assert!(open_external_url("file:///etc/passwd").is_err());
    assert!(open_external_url("javascript:alert(1)").is_err());
}

#[test]
fn should_show_update_pill_respects_dismissed_version_and_restart_state() {
    let mut core = crate::app_core::AppCore::with_test_fixtures();
    assert_eq!(core.should_show_update_pill(), None);

    core.update_state.status = UpdateUiStatus::Available(sample_release("3.1.0"));
    assert_eq!(core.should_show_update_pill(), Some(("3.1.0", false)));

    core.settings.dismissed_update_version = Some("3.1.0".into());
    assert_eq!(core.should_show_update_pill(), None);

    core.update_state.status = UpdateUiStatus::Available(sample_release("3.2.0"));
    assert_eq!(core.should_show_update_pill(), Some(("3.2.0", false)));

    core.update_state.status = UpdateUiStatus::ReadyToRestart {
        version: "3.1.0".into(),
        verification: sample_verification(),
    };
    assert_eq!(core.should_show_update_pill(), Some(("3.1.0", true)));
}
