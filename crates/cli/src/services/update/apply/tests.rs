use super::*;
use crate::services::update::detect::InstallMethod;

fn sample_opts() -> ApplyOptions {
    ApplyOptions {
        elevation: ElevationMode::CliSudo,
        include_gui: false,
        require_signature: false,
        force: false,
    }
}

fn sample_release(tag: &str, version: &str) -> ReleaseInfo {
    ReleaseInfo {
        tag_name: tag.into(),
        version: version.into(),
        prerelease: version.contains('-'),
        html_url: String::new(),
        published_at: None,
        body: String::new(),
        assets: Vec::new(),
    }
}

#[test]
fn non_in_app_install_returns_manual_command() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let out = rt
        .block_on(apply_release(
            &sample_release("v99.0.0", "99.0.0"),
            &InstallMethod::Snap,
            &sample_opts(),
            &|_| {},
        ))
        .unwrap();
    assert!(
        matches!(out, ApplyOutcome::ManualCommandRequired { ref command, .. } if command == "sudo snap refresh bayesian-ssh")
    );
}

#[test]
fn same_version_short_circuits_as_up_to_date() {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let ver = env!("CARGO_PKG_VERSION");
    let out = rt
        .block_on(apply_release(
            &sample_release(&format!("v{ver}"), ver),
            &InstallMethod::Snap,
            &sample_opts(),
            &|_| {},
        ))
        .unwrap();
    assert_eq!(
        out,
        ApplyOutcome::AlreadyUpToDate {
            version: ver.to_string()
        }
    );
}
