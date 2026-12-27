//! Detect how `bayesian-ssh` was installed so upgrades use the right path.

use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const KNOWN_PACKAGES: &[&str] = &["bayesian-ssh", "bayesian-ssh-cli"];

/// Installation channel of the currently running executable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallMethod {
    DebianPackage {
        package_name: String,
    },
    RpmPackage {
        package_name: String,
    },
    StandaloneBinary {
        install_dir: PathBuf,
        has_gui: bool,
        has_mux: bool,
        writable: bool,
    },
    Snap,
    Flatpak,
    Cargo,
    DevBuild,
}

impl InstallMethod {
    /// Human-readable description for CLI output and the desktop About panel.
    pub fn display_label(&self) -> String {
        match self {
            Self::DebianPackage { package_name } => format!("Debian Package ({package_name})"),
            Self::RpmPackage { package_name } => format!("RPM Package ({package_name})"),
            Self::StandaloneBinary { install_dir, .. } => {
                format!("Standalone Binary ({})", install_dir.display())
            }
            Self::Snap => "Snap".to_string(),
            Self::Flatpak => "Flatpak".to_string(),
            Self::Cargo => "Cargo".to_string(),
            Self::DevBuild => "Development Build".to_string(),
        }
    }

    /// Whether in-app/in-CLI download + install is supported for this method.
    pub fn supports_in_app_install(&self) -> bool {
        matches!(
            self,
            Self::DebianPackage { .. } | Self::RpmPackage { .. } | Self::StandaloneBinary { .. }
        )
    }

    /// Native command a user can run directly to upgrade this installation.
    pub fn native_upgrade_command(&self, target_tag: &str) -> Option<String> {
        let _ = target_tag;
        match self {
            Self::DebianPackage { package_name } => Some(format!(
                "sudo apt update && sudo apt install --only-upgrade {package_name}"
            )),
            Self::RpmPackage { package_name } => Some(format!("sudo dnf upgrade {package_name}")),
            Self::StandaloneBinary { .. } => {
                Some("curl -fsSL https://bssh.abdoufermat.dev/install.sh | bash".to_string())
            }
            Self::Snap => Some("sudo snap refresh bayesian-ssh".to_string()),
            Self::Flatpak => Some("flatpak update com.bayesianssh.App".to_string()),
            Self::Cargo => Some("cargo install bayesian-ssh".to_string()),
            Self::DevBuild => None,
        }
    }
}

/// Pure, hermetic install-method detector for unit testing.
pub fn detect_install_method_for(
    exe_path: &Path,
    env_lookup: impl Fn(&str) -> Option<String>,
    flatpak_info_exists: bool,
    dpkg_owner: impl Fn(&Path) -> Option<String>,
    rpm_owner: impl Fn(&Path) -> Option<String>,
    probe_dir: impl Fn(&Path) -> (bool, bool, bool),
) -> InstallMethod {
    if env_lookup("SNAP").is_some_and(|v| !v.is_empty()) || exe_path.starts_with("/snap/") {
        return InstallMethod::Snap;
    }

    if flatpak_info_exists || env_lookup("FLATPAK_ID").is_some_and(|v| !v.is_empty()) {
        return InstallMethod::Flatpak;
    }

    if is_cargo_bin(exe_path, &env_lookup) {
        return InstallMethod::Cargo;
    }

    if is_dev_build_path(exe_path) {
        return InstallMethod::DevBuild;
    }

    if let Some(pkg) = dpkg_owner(exe_path)
        && KNOWN_PACKAGES.contains(&pkg.as_str())
    {
        return InstallMethod::DebianPackage { package_name: pkg };
    }

    if let Some(pkg) = rpm_owner(exe_path)
        && KNOWN_PACKAGES.contains(&pkg.as_str())
    {
        return InstallMethod::RpmPackage { package_name: pkg };
    }

    let install_dir = exe_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    let (has_gui, has_mux, writable) = probe_dir(&install_dir);
    InstallMethod::StandaloneBinary {
        install_dir,
        has_gui,
        has_mux,
        writable,
    }
}

/// Detect the installation method of the currently running executable.
pub fn detect_install_method() -> InstallMethod {
    let exe_path = std::env::current_exe()
        .and_then(|p| p.canonicalize().or(Ok(p)))
        .unwrap_or_else(|_| PathBuf::from("bayesian-ssh"));

    detect_install_method_for(
        &exe_path,
        |key| std::env::var(key).ok(),
        Path::new("/.flatpak-info").exists(),
        query_dpkg_owner,
        query_rpm_owner,
        probe_install_dir,
    )
}

fn is_cargo_bin(exe_path: &Path, env_lookup: &impl Fn(&str) -> Option<String>) -> bool {
    if let Some(cargo_home) = env_lookup("CARGO_HOME").filter(|v| !v.is_empty())
        && exe_path.starts_with(Path::new(&cargo_home).join("bin"))
    {
        return true;
    }
    has_component_pair(exe_path, ".cargo", "bin")
}

fn is_dev_build_path(exe_path: &Path) -> bool {
    has_component_pair(exe_path, "target", "debug")
        || has_component_pair(exe_path, "target", "release")
}

fn has_component_pair(path: &Path, first: &str, second: &str) -> bool {
    let comps: Vec<_> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    comps.windows(2).any(|w| w[0] == first && w[1] == second)
}

fn query_dpkg_owner(exe_path: &Path) -> Option<String> {
    let out = Command::new("dpkg-query")
        .arg("-S")
        .arg(exe_path)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout.lines().next()?;
    let pkg_part = line.split_once(':')?.0.trim();
    // Strip optional multi-arch qualifier like `bayesian-ssh:amd64`.
    let pkg_name = pkg_part.split(':').next().unwrap_or(pkg_part).trim();
    KNOWN_PACKAGES
        .contains(&pkg_name)
        .then(|| pkg_name.to_string())
}

fn query_rpm_owner(exe_path: &Path) -> Option<String> {
    let out = Command::new("rpm")
        .args(["-qf", "--queryformat", "%{NAME}"])
        .arg(exe_path)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let pkg_name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    KNOWN_PACKAGES
        .contains(&pkg_name.as_str())
        .then_some(pkg_name)
}

fn probe_install_dir(dir: &Path) -> (bool, bool, bool) {
    let has_gui = dir.join("bayesian-ssh-gpui").exists();
    let has_mux = dir.join("bssh-mux").exists();
    let writable = tempfile::NamedTempFile::new_in(dir).is_ok();
    (has_gui, has_mux, writable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn no_owner(_: &Path) -> Option<String> {
        None
    }

    fn no_probe(_: &Path) -> (bool, bool, bool) {
        (false, false, false)
    }

    #[test]
    fn detects_snap_and_flatpak() {
        let m = detect_install_method_for(
            Path::new("/snap/bayesian-ssh/42/bin/bayesian-ssh"),
            no_env,
            false,
            no_owner,
            no_owner,
            no_probe,
        );
        assert_eq!(m, InstallMethod::Snap);
        assert!(!m.supports_in_app_install());
        assert_eq!(
            m.native_upgrade_command("v3.0.0").as_deref(),
            Some("sudo snap refresh bayesian-ssh")
        );

        let m2 = detect_install_method_for(
            Path::new("/app/bin/bayesian-ssh"),
            no_env,
            true,
            no_owner,
            no_owner,
            no_probe,
        );
        assert_eq!(m2, InstallMethod::Flatpak);
        assert!(!m2.supports_in_app_install());
        assert_eq!(
            m2.native_upgrade_command("v3.0.0").as_deref(),
            Some("flatpak update com.bayesianssh.App")
        );
    }

    #[test]
    fn detects_cargo_and_dev_build() {
        let cargo = detect_install_method_for(
            Path::new("/home/user/.cargo/bin/bayesian-ssh"),
            no_env,
            false,
            no_owner,
            no_owner,
            no_probe,
        );
        assert_eq!(cargo, InstallMethod::Cargo);
        assert_eq!(
            cargo.native_upgrade_command("v3.0.0").as_deref(),
            Some("cargo install bayesian-ssh")
        );

        let dev = detect_install_method_for(
            Path::new("/repo/target/debug/bayesian-ssh"),
            no_env,
            false,
            no_owner,
            no_owner,
            no_probe,
        );
        assert_eq!(dev, InstallMethod::DevBuild);
        assert_eq!(dev.display_label(), "Development Build");
        assert!(dev.native_upgrade_command("v3.0.0").is_none());
    }

    #[test]
    fn detects_deb_rpm_and_standalone() {
        let deb = detect_install_method_for(
            Path::new("/usr/bin/bayesian-ssh"),
            no_env,
            false,
            |_| Some("bayesian-ssh".into()),
            no_owner,
            no_probe,
        );
        assert_eq!(
            deb,
            InstallMethod::DebianPackage {
                package_name: "bayesian-ssh".into()
            }
        );
        assert!(deb.supports_in_app_install());
        assert_eq!(deb.display_label(), "Debian Package (bayesian-ssh)");
        assert_eq!(
            deb.native_upgrade_command("v3.0.0").as_deref(),
            Some("sudo apt update && sudo apt install --only-upgrade bayesian-ssh")
        );

        let rpm = detect_install_method_for(
            Path::new("/usr/bin/bayesian-ssh"),
            no_env,
            false,
            no_owner,
            |_| Some("bayesian-ssh-cli".into()),
            no_probe,
        );
        assert_eq!(
            rpm,
            InstallMethod::RpmPackage {
                package_name: "bayesian-ssh-cli".into()
            }
        );
        assert!(rpm.supports_in_app_install());
        assert_eq!(
            rpm.native_upgrade_command("v3.0.0").as_deref(),
            Some("sudo dnf upgrade bayesian-ssh-cli")
        );

        let standalone = detect_install_method_for(
            Path::new("/usr/local/bin/bayesian-ssh"),
            no_env,
            false,
            no_owner,
            no_owner,
            |_| (true, true, false),
        );
        assert_eq!(
            standalone,
            InstallMethod::StandaloneBinary {
                install_dir: PathBuf::from("/usr/local/bin"),
                has_gui: true,
                has_mux: true,
                writable: false,
            }
        );
        assert!(standalone.supports_in_app_install());
        assert_eq!(
            standalone.display_label(),
            "Standalone Binary (/usr/local/bin)"
        );
    }
}
