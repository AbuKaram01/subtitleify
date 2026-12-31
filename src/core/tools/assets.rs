// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Which release file to download for a tool, and where it is published.

use super::{Arch, Os, Platform, Tool};

/// How a downloaded release file becomes what gets installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    /// The file *is* the executable.
    Binary,
    /// The file is kept as it is (the yt-dlp plugin zip).
    File,
    /// A `.zip` holding these executables (looked up by [`member_matches`]).
    Zip(&'static [&'static str]),
    /// A `.tar.xz` holding these executables.
    TarXz(&'static [&'static str]),
}

/// The file to download for a tool on a platform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub file: String,
    pub kind: AssetKind,
}

/// The GitHub project that publishes the PO Token provider and its plugin.
pub(super) const POT_REPO: &str = "jim60105/bgutil-ytdlp-pot-provider-rs";

/// `owner/repo` on GitHub that publishes `tool`.
pub(super) fn repo(tool: Tool) -> Option<&'static str> {
    match tool {
        Tool::YtDlp => Some("yt-dlp/yt-dlp"),
        Tool::Deno => Some("denoland/deno"),
        Tool::PotProvider | Tool::PotPlugin => Some(POT_REPO),
        Tool::Ffmpeg => Some("BtbN/FFmpeg-Builds"),
        Tool::Ffprobe => None,
    }
}

/// The release asset for `tool` on `platform` when its name is fixed, or
/// `None` if the project doesn't publish one. (The ffmpeg file name changes
/// with every ffmpeg release; see [`pick_ffmpeg_asset`].)
///
/// Only Linux x86_64 has been exercised end to end; the other platforms use
/// the asset names the projects publish.
pub fn asset_for(tool: Tool, platform: Platform) -> Option<Asset> {
    use Arch::*;
    use Os::*;
    let binary = |file: &str| {
        Some(Asset {
            file: file.to_string(),
            kind: AssetKind::Binary,
        })
    };
    match tool {
        Tool::YtDlp => match (platform.os, platform.arch) {
            (Linux, X86_64) => binary("yt-dlp_linux"),
            (Linux, Aarch64) => binary("yt-dlp_linux_aarch64"),
            (Mac, _) => binary("yt-dlp_macos"),
            (Windows, X86_64) => binary("yt-dlp.exe"),
            (Windows, Aarch64) => None,
        },
        Tool::Deno => {
            let file = match (platform.os, platform.arch) {
                (Linux, X86_64) => "deno-x86_64-unknown-linux-gnu.zip",
                (Linux, Aarch64) => "deno-aarch64-unknown-linux-gnu.zip",
                (Mac, X86_64) => "deno-x86_64-apple-darwin.zip",
                (Mac, Aarch64) => "deno-aarch64-apple-darwin.zip",
                (Windows, X86_64) => "deno-x86_64-pc-windows-msvc.zip",
                (Windows, Aarch64) => return None,
            };
            let members: &'static [&'static str] = if platform.os == Windows {
                &["deno.exe"]
            } else {
                &["deno"]
            };
            Some(Asset {
                file: file.to_string(),
                kind: AssetKind::Zip(members),
            })
        }
        Tool::PotProvider => match (platform.os, platform.arch) {
            (Linux, X86_64) => binary("bgutil-pot-linux-x86_64"),
            (Linux, Aarch64) => binary("bgutil-pot-linux-aarch64"),
            (Mac, X86_64) => binary("bgutil-pot-macos-x86_64"),
            (Mac, Aarch64) => binary("bgutil-pot-macos-aarch64"),
            (Windows, X86_64) => binary("bgutil-pot-windows-x86_64.exe"),
            (Windows, Aarch64) => None,
        },
        Tool::PotPlugin => Some(Asset {
            file: "bgutil-ytdlp-pot-provider-rs.zip".to_string(),
            kind: AssetKind::File,
        }),
        Tool::Ffmpeg | Tool::Ffprobe => None,
    }
}

/// How the ffmpeg build for `platform` is named and packaged
/// (`linux64` / `linuxarm64` / `win64`, `tar.xz` / `zip`), or `None` when
/// BtbN publishes no build for it.
pub(super) fn ffmpeg_flavour(
    platform: Platform,
) -> Option<(&'static str, &'static str, AssetKind)> {
    match (platform.os, platform.arch) {
        (Os::Linux, Arch::X86_64) => Some((
            "linux64",
            "tar.xz",
            AssetKind::TarXz(&["ffmpeg", "ffprobe"]),
        )),
        (Os::Linux, Arch::Aarch64) => Some((
            "linuxarm64",
            "tar.xz",
            AssetKind::TarXz(&["ffmpeg", "ffprobe"]),
        )),
        (Os::Windows, Arch::X86_64) => Some((
            "win64",
            "zip",
            AssetKind::Zip(&["ffmpeg.exe", "ffprobe.exe"]),
        )),
        _ => None,
    }
}

/// Whether `setup` has a download for `tool` on `platform`.
pub fn supported(tool: Tool, platform: Platform) -> bool {
    match tool {
        Tool::Ffmpeg => ffmpeg_flavour(platform).is_some(),
        Tool::Ffprobe => false,
        _ => asset_for(tool, platform).is_some(),
    }
}

/// The page that redirects to the newest release (`…/releases/tag/<tag>`).
/// ffmpeg has none: its builds live under a fixed rolling tag.
pub fn latest_url(tool: Tool) -> Option<String> {
    match tool {
        Tool::Ffmpeg | Tool::Ffprobe => None,
        _ => repo(tool).map(|r| format!("https://github.com/{r}/releases/latest")),
    }
}

/// Download URL of one file of release `tag`.
pub fn download_url(tool: Tool, tag: &str, file: &str) -> Option<String> {
    repo(tool).map(|r| format!("https://github.com/{r}/releases/download/{tag}/{file}"))
}

/// URL of the SHA-256 checksum list that covers `asset` in release `tag`:
/// yt-dlp publishes one `SHA2-256SUMS` list per release, Deno one
/// `<asset>.sha256sum` file per asset, ffmpeg one `checksums.sha256`. The
/// PO Token provider publishes none — its digests come from the release
/// page (see [`parse_release_page`]).
pub fn checksum_url(tool: Tool, tag: &str, asset: &str) -> Option<String> {
    match tool {
        Tool::YtDlp => download_url(tool, tag, "SHA2-256SUMS"),
        Tool::Deno => download_url(tool, tag, &format!("{asset}.sha256sum")),
        Tool::Ffmpeg => download_url(tool, tag, "checksums.sha256"),
        Tool::PotProvider | Tool::PotPlugin | Tool::Ffprobe => None,
    }
}

/// The tag ffmpeg builds are published under (a rolling release).
pub(super) const FFMPEG_TAG: &str = "latest";

/// The GitHub page that lists a release's files with their SHA-256 digests.
pub(super) fn release_page_url(repo: &str, tag: &str) -> String {
    format!("https://github.com/{repo}/releases/expanded_assets/{tag}")
}

/// The GitHub API address of a repository's newest release.
pub(super) fn release_api_url(repo: &str) -> String {
    format!("https://api.github.com/repos/{repo}/releases/latest")
}

/// Whether `tag` is safe to put into a URL: letters, digits, `.`, `-`, `_`.
pub(super) fn valid_tag(tag: &str) -> bool {
    !tag.is_empty()
        && tag.len() <= 64
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// Extracts the release tag from the `Location` of a `…/releases/latest`
/// redirect (`https://github.com/o/r/releases/tag/2026.12.12`). Returns
/// `None` for anything that doesn't look like a plain tag.
pub fn tag_from_location(location: &str) -> Option<String> {
    let rest = location.split("/releases/tag/").nth(1)?;
    let tag = rest.split(['/', '?', '#']).next()?;
    valid_tag(tag).then(|| tag.to_string())
}
