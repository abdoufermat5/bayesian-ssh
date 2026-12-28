//! Release asset download, checksum manifest parsing, and cosign verification.

use super::{ApplyOptions, COSIGN_BUNDLE_ASSET, ReleaseInfo, SHA256SUMS_ASSET, UpdateProgress};
use crate::services::update::github::ReleaseAsset;
use crate::services::update::verify::{
    CosignStatus, is_cosign_available, parse_sha256sums, verify_cosign_bundle,
};
use anyhow::{Context, Result, bail};
use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::Duration;

pub(super) const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

pub(super) async fn download_and_verify_manifest(
    client: &reqwest::Client,
    release: &ReleaseInfo,
    stage_dir: &Path,
    opts: &ApplyOptions,
    on_progress: &(dyn Fn(UpdateProgress) + Send + Sync),
) -> Result<(HashMap<String, String>, CosignStatus)> {
    let sums_asset = release
        .find_asset(SHA256SUMS_ASSET)
        .with_context(|| format!("release {} is missing {SHA256SUMS_ASSET}", release.tag_name))?;
    let sums_path = stage_dir.join(SHA256SUMS_ASSET);
    download_asset_to(client, sums_asset, &sums_path, on_progress).await?;

    let cosign_status = if is_cosign_available() || opts.require_signature {
        match release.find_asset(COSIGN_BUNDLE_ASSET) {
            Some(bundle_asset) => {
                let bundle_path = stage_dir.join(COSIGN_BUNDLE_ASSET);
                download_asset_to(client, bundle_asset, &bundle_path, on_progress).await?;
                verify_cosign_bundle(&sums_path, &bundle_path, opts.require_signature)?
            }
            None if opts.require_signature => {
                bail!(
                    "release {} is missing {COSIGN_BUNDLE_ASSET}",
                    release.tag_name
                );
            }
            None => CosignStatus::SkippedNoCosign,
        }
    } else {
        CosignStatus::SkippedNoCosign
    };

    let raw =
        std::fs::read_to_string(&sums_path).context("failed to read downloaded SHA256SUMS")?;
    let sums = parse_sha256sums(&raw);
    if sums.is_empty() {
        bail!("downloaded {SHA256SUMS_ASSET} contained no valid checksums");
    }
    Ok((sums, cosign_status))
}

pub(super) async fn download_asset_to(
    client: &reqwest::Client,
    asset: &ReleaseAsset,
    dest: &Path,
    on_progress: &(dyn Fn(UpdateProgress) + Send + Sync),
) -> Result<()> {
    if !asset.download_url.starts_with("https://") {
        bail!("refusing non-HTTPS download URL for '{}'", asset.name);
    }
    let mut resp = client
        .get(&asset.download_url)
        .send()
        .await
        .with_context(|| format!("failed to download '{}'", asset.name))?;
    if !resp.status().is_success() {
        bail!(
            "download of '{}' failed with HTTP {}",
            asset.name,
            resp.status()
        );
    }
    let total = resp
        .content_length()
        .or((asset.size > 0).then_some(asset.size));
    let mut file =
        File::create(dest).with_context(|| format!("failed to create '{}'", dest.display()))?;
    let mut done = 0u64;
    while let Some(chunk) = resp
        .chunk()
        .await
        .with_context(|| format!("stream error downloading '{}'", asset.name))?
    {
        file.write_all(&chunk)
            .with_context(|| format!("failed to write '{}'", dest.display()))?;
        done = done.saturating_add(chunk.len() as u64);
        on_progress(UpdateProgress::Downloading {
            asset: asset.name.clone(),
            bytes_done: done,
            bytes_total: total,
        });
    }
    file.flush()
        .with_context(|| format!("failed to flush '{}'", dest.display()))
}
