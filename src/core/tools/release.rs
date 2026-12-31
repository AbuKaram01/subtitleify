// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Resolving the newest release of a tool and the SHA-256 its file must have.

use std::path::Path;

use super::assets::{
    asset_for, checksum_url, ffmpeg_flavour, latest_url, release_api_url, release_page_url,
    tag_from_location, Asset, FFMPEG_TAG, POT_REPO,
};
use super::checksum::{
    digest_for, parse_checksum, parse_release_api, parse_release_page, pick_ffmpeg_asset,
};
use super::{Platform, Tool};
use crate::error::{Error, Result};

/// Network access used by the installer. Implemented over HTTPS in
/// `core::net`; tests use an in-memory fake.
pub trait Fetch {
    /// Downloads a small text file (a checksum list, a release page).
    fn get_text(&self, url: &str) -> Result<String>;
    /// The `Location` a URL redirects to, *without* following it.
    fn redirect_location(&self, url: &str) -> Result<String>;
    /// Downloads `url` into `dest`, calling `progress(done, total)` as bytes
    /// arrive.
    fn download(
        &self,
        url: &str,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<()>;
}

/// A published release of a tool, resolved for one platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub tool: Tool,
    pub tag: String,
    pub asset: Asset,
    /// SHA-256 the downloaded asset must have.
    pub sha256: String,
}

/// The tag of the newest release of `tool` (read from the redirect of its
/// `…/releases/latest` page).
pub(super) fn latest_tag(fetch: &dyn Fetch, tool: Tool) -> Result<String> {
    let latest = latest_url(tool).ok_or_else(|| format!("{} cannot be installed", tool.name()))?;
    let location = fetch.redirect_location(&latest)?;
    tag_from_location(&location).ok_or_else(|| {
        Error::new(format!(
            "Could not read the latest {} version from {location:?}",
            tool.name()
        ))
    })
}

pub(super) fn no_download(tool: Tool, platform: Platform) -> String {
    format!(
        "{} has no download for {} — install it yourself and make sure it is on PATH.",
        tool.name(),
        platform.label()
    )
}

/// Finds the newest release of `tool` and the checksum of its asset for
/// `platform`.
pub fn resolve_latest(fetch: &dyn Fetch, tool: Tool, platform: Platform) -> Result<Release> {
    match tool {
        Tool::YtDlp | Tool::Deno => {
            let asset = asset_for(tool, platform).ok_or_else(|| no_download(tool, platform))?;
            let tag = latest_tag(fetch, tool)?;
            let sums_url = checksum_url(tool, &tag, &asset.file).ok_or("no checksum URL")?;
            let sums = fetch.get_text(&sums_url)?;
            let sha256 = parse_checksum(&sums, &asset.file).ok_or_else(|| {
                format!(
                    "No valid SHA-256 for {} in the {} {tag} release checksums",
                    asset.file,
                    tool.name()
                )
            })?;
            Ok(Release {
                tool,
                tag,
                asset,
                sha256,
            })
        }
        Tool::PotProvider | Tool::PotPlugin => {
            let asset = asset_for(tool, platform).ok_or_else(|| no_download(tool, platform))?;
            let tag = latest_tag(fetch, tool)?;
            let sha256 = published_digest(fetch, POT_REPO, &tag, &asset.file)?;
            Ok(Release {
                tool,
                tag,
                asset,
                sha256,
            })
        }
        Tool::Ffmpeg => {
            let (_, _, kind) =
                ffmpeg_flavour(platform).ok_or_else(|| no_download(tool, platform))?;
            let sums_url = checksum_url(tool, FFMPEG_TAG, "").ok_or("no checksum URL")?;
            let sums = fetch.get_text(&sums_url)?;
            let (file, sha256) = pick_ffmpeg_asset(&sums, platform).ok_or_else(|| {
                format!(
                    "No ffmpeg build for {} found in the published checksums",
                    platform.label()
                )
            })?;
            Ok(Release {
                tool,
                tag: FFMPEG_TAG.to_string(),
                asset: Asset { file, kind },
                sha256,
            })
        }
        Tool::Ffprobe => Err(Error::new("ffprobe is installed together with ffmpeg")),
    }
}

/// The SHA-256 GitHub publishes for `file` in release `tag` of `repo`:
/// read from the release page, or — if the page doesn't show it — from the
/// API. Never guessed: with no published digest there is no install.
pub(super) fn published_digest(
    fetch: &dyn Fetch,
    repo: &str,
    tag: &str,
    file: &str,
) -> Result<String> {
    let page_error = match fetch.get_text(&release_page_url(repo, tag)) {
        Ok(html) => match digest_for(&parse_release_page(&html), file) {
            Some(d) => return Ok(d),
            None => "the release page shows no digest for it".to_string(),
        },
        Err(error) => error.to_string(),
    };
    match fetch
        .get_text(&release_api_url(repo))
        .and_then(|json| parse_release_api(&json))
    {
        Ok((api_tag, list)) if api_tag == tag => digest_for(&list, file).ok_or_else(|| {
            Error::new(format!(
                "No published SHA-256 for {file} ({page_error}; the GitHub API lists none either)"
            ))
        }),
        Ok(_) => Err(Error::new(format!(
            "A newer {repo} release came out while installing — please try again."
        ))),
        Err(api_error) => Err(Error::new(format!(
            "No published SHA-256 for {file} ({page_error}; GitHub API: {api_error})"
        ))),
    }
}
