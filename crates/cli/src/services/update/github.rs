//! GitHub Releases API client, channel selection, and asset naming helpers.

use super::semver::{SemVer, is_valid_release_tag};
use anyhow::{Context, Result, bail};
use reqwest::header::{ACCEPT, HeaderMap, HeaderValue};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const GITHUB_REPO: &str = "abdoufermat5/bayesian-ssh";
const GITHUB_API_BASE: &str = "https://api.github.com";

/// Release channel selected by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Prerelease,
}

impl UpdateChannel {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "prerelease" | "pre" | "rc" | "beta" | "alpha" => Self::Prerelease,
            _ => Self::Stable,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Prerelease => "prerelease",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => "Stable",
            Self::Prerelease => "Prerelease",
        }
    }
}

/// Downloadable asset attached to a GitHub release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

/// Normalised release metadata returned by GitHub Releases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    pub tag_name: String,
    pub version: String,
    pub prerelease: bool,
    pub html_url: String,
    pub published_at: Option<String>,
    pub body: String,
    pub assets: Vec<ReleaseAsset>,
}

impl ReleaseInfo {
    pub fn find_asset(&self, name: &str) -> Option<&ReleaseAsset> {
        self.assets.iter().find(|a| a.name == name)
    }
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    html_url: String,
    published_at: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

impl From<GhRelease> for ReleaseInfo {
    fn from(r: GhRelease) -> Self {
        let version = r
            .tag_name
            .strip_prefix('v')
            .or_else(|| r.tag_name.strip_prefix('V'))
            .unwrap_or(&r.tag_name)
            .to_string();
        Self {
            tag_name: r.tag_name,
            version,
            prerelease: r.prerelease,
            html_url: r.html_url,
            published_at: r.published_at,
            body: r.body.unwrap_or_default(),
            assets: r
                .assets
                .into_iter()
                .map(|a| ReleaseAsset {
                    name: a.name,
                    download_url: a.browser_download_url,
                    size: a.size,
                })
                .collect(),
        }
    }
}

/// Construct a TLS-hardened reqwest client for GitHub API and asset downloads.
pub fn build_github_client(timeout: Duration) -> Result<reqwest::Client> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );
    reqwest::Client::builder()
        .timeout(timeout)
        .user_agent(format!("bayesian-ssh/{}", env!("CARGO_PKG_VERSION")))
        .default_headers(headers)
        .build()
        .context("failed to build HTTP client for GitHub updates")
}

/// Fetch the latest release matching `channel` from GitHub Releases.
pub async fn fetch_latest_release(channel: UpdateChannel) -> Result<ReleaseInfo> {
    let client = build_github_client(Duration::from_secs(15))?;
    match channel {
        UpdateChannel::Stable => {
            let url = format!("{GITHUB_API_BASE}/repos/{GITHUB_REPO}/releases/latest");
            let resp = client
                .get(&url)
                .send()
                .await
                .context("failed to reach GitHub Releases API")?;
            check_github_status(&resp)?;
            let rel: GhRelease = resp
                .json()
                .await
                .context("failed to parse GitHub latest release JSON")?;
            Ok(rel.into())
        }
        UpdateChannel::Prerelease => {
            let url = format!("{GITHUB_API_BASE}/repos/{GITHUB_REPO}/releases?per_page=15");
            let resp = client
                .get(&url)
                .send()
                .await
                .context("failed to reach GitHub Releases API")?;
            check_github_status(&resp)?;
            let list: Vec<GhRelease> = resp
                .json()
                .await
                .context("failed to parse GitHub releases list JSON")?;
            pick_latest_release(list, channel)
        }
    }
}

/// Fetch a specific release by validated tag name (e.g. `"v3.0.0-rc.2"`).
pub async fn fetch_release_by_tag(tag: &str) -> Result<ReleaseInfo> {
    if !is_valid_release_tag(tag) {
        bail!("invalid release tag '{tag}'");
    }
    let client = build_github_client(Duration::from_secs(15))?;
    let url = format!("{GITHUB_API_BASE}/repos/{GITHUB_REPO}/releases/tags/{tag}");
    let resp = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("failed to fetch GitHub release '{tag}'"))?;
    check_github_status(&resp)?;
    let rel: GhRelease = resp
        .json()
        .await
        .with_context(|| format!("failed to parse GitHub release '{tag}'"))?;
    Ok(rel.into())
}

fn check_github_status(resp: &reqwest::Response) -> Result<()> {
    let status = resp.status();
    if status.is_success() {
        return Ok(());
    }
    if status.as_u16() == 403 || status.as_u16() == 429 {
        bail!("GitHub API rate limit reached (HTTP {status}); try again later");
    }
    bail!("GitHub Releases API returned HTTP {status}");
}

fn pick_latest_release(releases: Vec<GhRelease>, channel: UpdateChannel) -> Result<ReleaseInfo> {
    releases
        .into_iter()
        .filter(|r| !r.draft && (channel == UpdateChannel::Prerelease || !r.prerelease))
        .filter_map(|r| SemVer::parse(&r.tag_name).map(|v| (v, r)))
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, r)| r.into())
        .context("no matching published releases found on GitHub")
}

/// Return the `(os, arch)` pair matching `.github/workflows/release.yml` assets.
pub fn target_os_arch() -> Result<(&'static str, &'static str)> {
    let os = if cfg!(target_os = "linux") {
        "linux"
    } else {
        bail!("unsupported operating system for in-app updates");
    };
    let arch = if cfg!(target_arch = "x86_64") {
        "x86_64"
    } else if cfg!(target_arch = "aarch64") {
        "aarch64"
    } else {
        bail!("unsupported CPU architecture for in-app updates");
    };
    Ok((os, arch))
}

/// Map a Rust/RPM architecture name to the Debian architecture suffix.
pub fn deb_arch(arch: &str) -> &'static str {
    match arch {
        "aarch64" | "arm64" => "arm64",
        _ => "amd64",
    }
}

pub fn standalone_asset_name(bin: &str, os: &str, arch: &str) -> String {
    format!("{bin}-{os}-{arch}")
}

pub fn deb_asset_name(pkg: &str, version: &str, arch: &str) -> String {
    format!("{pkg}_{version}_{}.deb", deb_arch(arch))
}

pub fn rpm_asset_name(pkg: &str, version: &str, arch: &str) -> String {
    format!("{pkg}-{version}-1.{arch}.rpm")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_release(tag: &str, prerelease: bool, draft: bool) -> GhRelease {
        GhRelease {
            tag_name: tag.into(),
            prerelease,
            draft,
            html_url: format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}"),
            published_at: None,
            body: Some("notes".into()),
            assets: Vec::new(),
        }
    }

    #[test]
    fn channel_parsing_and_labels() {
        assert_eq!(
            UpdateChannel::from_str_lossy("stable"),
            UpdateChannel::Stable
        );
        assert_eq!(
            UpdateChannel::from_str_lossy("unknown"),
            UpdateChannel::Stable
        );
        assert_eq!(
            UpdateChannel::from_str_lossy("PRERELEASE"),
            UpdateChannel::Prerelease
        );
        assert_eq!(
            UpdateChannel::from_str_lossy("rc"),
            UpdateChannel::Prerelease
        );
        assert_eq!(UpdateChannel::Stable.as_str(), "stable");
        assert_eq!(UpdateChannel::Prerelease.label(), "Prerelease");
    }

    #[test]
    fn picks_highest_semver_and_skips_drafts() {
        let list = vec![
            fake_release("v2.10.0", false, false),
            fake_release("v3.0.0-rc.1", true, false),
            fake_release("v3.0.0-rc.2", true, false),
            fake_release("v3.1.0", false, true),
        ];
        let pre = pick_latest_release(list, UpdateChannel::Prerelease).unwrap();
        assert_eq!(pre.tag_name, "v3.0.0-rc.2");
        assert_eq!(pre.version, "3.0.0-rc.2");

        let list2 = vec![
            fake_release("v2.9.0", false, false),
            fake_release("v2.10.0", false, false),
            fake_release("v3.0.0-rc.2", true, false),
        ];
        let stable = pick_latest_release(list2, UpdateChannel::Stable).unwrap();
        assert_eq!(stable.tag_name, "v2.10.0");
    }

    #[test]
    fn asset_name_builders_match_release_workflow() {
        assert_eq!(
            standalone_asset_name("bayesian-ssh", "linux", "x86_64"),
            "bayesian-ssh-linux-x86_64"
        );
        assert_eq!(
            deb_asset_name("bayesian-ssh", "3.0.0-rc.1", "x86_64"),
            "bayesian-ssh_3.0.0-rc.1_amd64.deb"
        );
        assert_eq!(
            deb_asset_name("bayesian-ssh-cli", "3.0.0", "aarch64"),
            "bayesian-ssh-cli_3.0.0_arm64.deb"
        );
        assert_eq!(
            rpm_asset_name("bayesian-ssh", "3.0.0", "x86_64"),
            "bayesian-ssh-3.0.0-1.x86_64.rpm"
        );
    }

    #[test]
    fn find_asset_locates_exact_name() {
        let info = ReleaseInfo {
            tag_name: "v3.0.0".into(),
            version: "3.0.0".into(),
            prerelease: false,
            html_url: String::new(),
            published_at: None,
            body: String::new(),
            assets: vec![ReleaseAsset {
                name: "SHA256SUMS".into(),
                download_url: "https://example.com/SHA256SUMS".into(),
                size: 128,
            }],
        };
        assert!(info.find_asset("SHA256SUMS").is_some());
        assert!(info.find_asset("missing").is_none());
    }
}
