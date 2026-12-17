// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The external programs subtitleify depends on: where they live, which copy
//! gets used, and how `subtitleify setup` / `update` install them.
//!
//! **Managed tools.** `setup` can install everything subtitleify needs into
//! its own folder (see [`managed_root`]), so nobody has to follow a manual
//! install guide:
//!
//! | Tool | What it is | Needed for |
//! |---|---|---|
//! | `yt-dlp` | downloads the captions | `download`, `languages` |
//! | `deno` | JavaScript runtime yt-dlp uses for YouTube | `download`, `languages` |
//! | `bgutil-pot` + plugin | creates YouTube "PO Tokens" | videos YouTube protects |
//! | `ffmpeg` + `ffprobe` | muxes subtitles into video | `merge` |
//!
//! The official release files are downloaded from GitHub and **checked
//! against a SHA-256 that is published with the same release** before they
//! are ever run or moved into place.
//!
//! **Lookup order.** A managed copy wins over one on `PATH` (the person ran
//! `setup` on purpose, and `update` keeps it fresh — YouTube breaks old
//! `yt-dlp` versions often).
//!
//! Like the rest of `core`, nothing here prints or exits. Network access goes
//! through the [`Fetch`] trait (implemented over HTTPS in `core::net`), which
//! is what lets the install logic be tested without a network.

use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

// ── the tools ─────────────────────────────────────────────────────────────────

/// An external program (or a file a program needs) subtitleify uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    YtDlp,
    Deno,
    /// `bgutil-pot`: creates PO Tokens, run by the plugin on demand.
    PotProvider,
    /// The yt-dlp plugin (a `.zip`) that talks to the provider.
    PotPlugin,
    Ffmpeg,
    /// Installed together with [`Tool::Ffmpeg`] (same archive).
    Ffprobe,
}

impl Tool {
    /// The tools `setup` and `update` manage.
    pub const MANAGED: [Tool; 5] = [
        Tool::YtDlp,
        Tool::Deno,
        Tool::PotProvider,
        Tool::PotPlugin,
        Tool::Ffmpeg,
    ];

    /// Short name (also the key in the install record).
    pub fn name(self) -> &'static str {
        match self {
            Tool::YtDlp => "yt-dlp",
            Tool::Deno => "deno",
            Tool::PotProvider => "bgutil-pot",
            Tool::PotPlugin => "pot-plugin",
            Tool::Ffmpeg => "ffmpeg",
            Tool::Ffprobe => "ffprobe",
        }
    }

    /// Name for messages.
    pub fn label(self) -> &'static str {
        match self {
            Tool::YtDlp => "yt-dlp",
            Tool::Deno => "Deno",
            Tool::PotProvider => "PO Token provider",
            Tool::PotPlugin => "PO Token plugin",
            Tool::Ffmpeg => "ffmpeg + ffprobe",
            Tool::Ffprobe => "ffprobe",
        }
    }

    /// File name on disk (`.exe` on Windows for programs).
    pub fn file_name(self) -> String {
        match self {
            Tool::PotPlugin => "bgutil-ytdlp-pot-provider-rs.zip".to_string(),
            _ if cfg!(windows) => format!("{}.exe", self.name()),
            _ => self.name().to_string(),
        }
    }

    /// Whether `download` and `languages` cannot work without it.
    pub fn is_required(self) -> bool {
        matches!(self, Tool::YtDlp | Tool::Deno)
    }

    /// The flag that makes the program print its version and exit.
    fn version_arg(self) -> &'static str {
        match self {
            Tool::Ffmpeg | Tool::Ffprobe => "-version",
            Tool::YtDlp | Tool::Deno | Tool::PotProvider | Tool::PotPlugin => "--version",
        }
    }
}

// ── platform ──────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    Mac,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
}

/// The operating system and CPU architecture release assets are chosen by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
}

impl Platform {
    /// The platform this binary is running on, or `None` if it isn't one
    /// the tools are published for.
    pub fn current() -> Option<Platform> {
        Platform::from_consts(std::env::consts::OS, std::env::consts::ARCH)
    }

    /// Maps Rust's `std::env::consts::{OS, ARCH}` strings to a [`Platform`].
    pub fn from_consts(os: &str, arch: &str) -> Option<Platform> {
        let os = match os {
            "linux" => Os::Linux,
            "macos" => Os::Mac,
            "windows" => Os::Windows,
            _ => return None,
        };
        let arch = match arch {
            "x86_64" => Arch::X86_64,
            "aarch64" => Arch::Aarch64,
            _ => return None,
        };
        Some(Platform { os, arch })
    }

    /// Human-readable, e.g. `linux x86_64`.
    pub fn label(self) -> String {
        let os = match self.os {
            Os::Linux => "linux",
            Os::Mac => "macos",
            Os::Windows => "windows",
        };
        let arch = match self.arch {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
        };
        format!("{os} {arch}")
    }
}

// ── release assets & URLs ─────────────────────────────────────────────────────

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
const POT_REPO: &str = "jim60105/bgutil-ytdlp-pot-provider-rs";

/// `owner/repo` on GitHub that publishes `tool`.
fn repo(tool: Tool) -> Option<&'static str> {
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
fn ffmpeg_flavour(platform: Platform) -> Option<(&'static str, &'static str, AssetKind)> {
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
const FFMPEG_TAG: &str = "latest";

/// The GitHub page that lists a release's files with their SHA-256 digests.
fn release_page_url(repo: &str, tag: &str) -> String {
    format!("https://github.com/{repo}/releases/expanded_assets/{tag}")
}

/// The GitHub API address of a repository's newest release.
fn release_api_url(repo: &str) -> String {
    format!("https://api.github.com/repos/{repo}/releases/latest")
}

/// Whether `tag` is safe to put into a URL: letters, digits, `.`, `-`, `_`.
fn valid_tag(tag: &str) -> bool {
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

// ── checksums ─────────────────────────────────────────────────────────────────

/// Lowercase hex SHA-256 of `bytes` (tests only; real files are hashed by
/// [`sha256_file`]).
#[cfg(test)]
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// Lowercase hex SHA-256 of a file, read in chunks.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// Finds the checksum for `file` in `sha256sum`-style text (`<hash>  <name>`,
/// with an optional `*` before the name for binary mode). Returns it
/// lowercased, or `None` if the file isn't listed or the hash isn't 64 hex
/// digits.
pub fn parse_checksum(text: &str, file: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(name)) = (parts.next(), parts.next()) else {
            continue;
        };
        if name.trim_start_matches('*') == file {
            return is_sha256(hash).then(|| hash.to_ascii_lowercase());
        }
    }
    None
}

/// File names and SHA-256 digests shown on a GitHub release page
/// (`…/releases/expanded_assets/<tag>`), which lists `sha256:<hex>` beside
/// every asset. The page is read, not the API, because the API only allows
/// 60 requests an hour per address (a shared office or VPN address runs out
/// quickly).
pub fn parse_release_page(html: &str) -> Vec<(String, String)> {
    let link = Regex::new(r#"href="[^"]*/releases/download/[^/"]+/([^"]+)""#).unwrap();
    let digest = Regex::new(r"sha256:([0-9a-fA-F]{64})").unwrap();
    let links: Vec<(usize, usize, String)> = link
        .captures_iter(html)
        .map(|c| {
            let whole = c.get(0).unwrap();
            (whole.start(), whole.end(), c[1].to_string())
        })
        .collect();

    let mut out = Vec::new();
    for (k, (_, end, name)) in links.iter().enumerate() {
        let next_start = links.get(k + 1).map(|l| l.0).unwrap_or(html.len());
        if let Some(m) = digest.captures(&html[*end..next_start]) {
            out.push((name.clone(), m[1].to_ascii_lowercase()));
        }
    }
    out
}

/// The tag and the `(file, sha256)` pairs of a GitHub API "release" answer
/// (`assets[].digest` is `sha256:<hex>`).
pub fn parse_release_api(json: &str) -> Result<(String, Vec<(String, String)>), String> {
    let value: Value =
        serde_json::from_str(json).map_err(|e| format!("unreadable GitHub answer: {e}"))?;
    let Some(tag) = value.get("tag_name").and_then(Value::as_str) else {
        let why = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("no release information");
        return Err(why.to_string());
    };
    let mut out = Vec::new();
    for asset in value
        .get("assets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        let name = asset.get("name").and_then(Value::as_str);
        let digest = asset
            .get("digest")
            .and_then(Value::as_str)
            .and_then(|d| d.strip_prefix("sha256:"));
        if let (Some(name), Some(digest)) = (name, digest) {
            if is_sha256(digest) {
                out.push((name.to_string(), digest.to_ascii_lowercase()));
            }
        }
    }
    Ok((tag.to_string(), out))
}

fn digest_for(list: &[(String, String)], file: &str) -> Option<String> {
    list.iter().find(|(n, _)| n == file).map(|(_, d)| d.clone())
}

/// Picks the ffmpeg build to install from BtbN's `checksums.sha256`: the
/// newest numbered release branch (`ffmpeg-n9.1-latest-linux64-gpl-9.1…`),
/// or the `master` build if there is none. Returns the file name and its
/// SHA-256.
pub fn pick_ffmpeg_asset(sums: &str, platform: Platform) -> Option<(String, String)> {
    let (plat, ext, _) = ffmpeg_flavour(platform)?;
    let ext_pattern = ext.replace('.', r"\.");
    let branch = Regex::new(&format!(
        r"^ffmpeg-n(\d+)\.(\d+)-latest-{plat}-gpl-\d+\.\d+\.{ext_pattern}$"
    ))
    .ok()?;

    let mut best: Option<((u32, u32), String)> = None;
    for line in sums.lines() {
        let Some(name) = line.split_whitespace().nth(1) else {
            continue;
        };
        let name = name.trim_start_matches('*');
        if let Some(c) = branch.captures(name) {
            let version = (c[1].parse().ok()?, c[2].parse().ok()?);
            if best.as_ref().is_none_or(|(v, _)| version > *v) {
                best = Some((version, name.to_string()));
            }
        }
    }
    let file = match best {
        Some((_, file)) => file,
        None => format!("ffmpeg-master-latest-{plat}-gpl.{ext}"),
    };
    let sha = parse_checksum(sums, &file)?;
    Some((file, sha))
}

// ── where tools live ──────────────────────────────────────────────────────────

/// The folders subtitleify installs into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    /// Programs (`yt-dlp`, `deno`, `bgutil-pot`, `ffmpeg`, …) and the install
    /// record.
    pub bin: PathBuf,
    /// yt-dlp plugins (the PO Token plugin zip).
    pub plugins: PathBuf,
}

impl Dirs {
    /// `bin` and `plugins` folders under `root`.
    pub fn under(root: &Path) -> Dirs {
        Dirs {
            bin: root.join("bin"),
            plugins: root.join("plugins"),
        }
    }

    /// The folder `tool` is installed into.
    pub fn for_tool(&self, tool: Tool) -> &Path {
        match tool {
            Tool::PotPlugin => &self.plugins,
            _ => &self.bin,
        }
    }
}

/// `$SUBTITLEIFY_HOME` if that variable is set, otherwise
/// `<user data dir>/subtitleify` (`~/.local/share/subtitleify` on Linux).
pub fn managed_root() -> Option<PathBuf> {
    match std::env::var_os("SUBTITLEIFY_HOME") {
        Some(p) if !p.is_empty() => Some(PathBuf::from(p)),
        _ => Some(dirs::data_local_dir()?.join("subtitleify")),
    }
}

/// The folders under [`managed_root`].
pub fn managed_dirs() -> Option<Dirs> {
    managed_root().map(|r| Dirs::under(&r))
}

/// Where a located tool came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Installed by `subtitleify setup`.
    Managed,
    /// Found on `PATH`.
    System,
}

/// A tool found on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    pub path: PathBuf,
    pub source: Source,
}

/// Looks up `tool`: the managed copy first, then `PATH`.
pub fn locate(tool: Tool) -> Option<Located> {
    locate_in(
        tool,
        managed_dirs().as_ref(),
        std::env::var_os("PATH").as_deref(),
    )
}

/// [`locate`] with the managed folders and `PATH` value given explicitly.
/// The plugin is a data file, never searched for on `PATH`.
pub fn locate_in(tool: Tool, managed: Option<&Dirs>, path_var: Option<&OsStr>) -> Option<Located> {
    if let Some(dirs) = managed {
        let candidate = dirs.for_tool(tool).join(tool.file_name());
        let found = if tool == Tool::PotPlugin {
            candidate.is_file()
        } else {
            is_executable(&candidate)
        };
        if found {
            return Some(Located {
                path: candidate,
                source: Source::Managed,
            });
        }
    }
    if tool == Tool::PotPlugin {
        return None;
    }
    find_in_path(&tool.file_name(), path_var).map(|path| Located {
        path,
        source: Source::System,
    })
}

/// Searches the directories of `path_var` for an executable called `name`
/// (on Windows also trying the usual executable extensions).
pub fn find_in_path(name: &str, path_var: Option<&OsStr>) -> Option<PathBuf> {
    let path_var = path_var?;
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
        if cfg!(windows) && Path::new(name).extension().is_none() {
            for ext in ["exe", "cmd", "bat", "com"] {
                let with_ext = dir.join(format!("{name}.{ext}"));
                if is_executable(&with_ext) {
                    return Some(with_ext);
                }
            }
        }
    }
    None
}

/// Whether `exe` is on `PATH`.
pub fn is_on_path(exe: &str) -> bool {
    find_in_path(exe, std::env::var_os("PATH").as_deref()).is_some()
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// `PATH` with `dir` put first, so a program started from subtitleify (e.g.
/// `yt-dlp` looking for `deno`) finds the managed copies.
pub fn prepend_to_path(dir: &Path, path_var: Option<OsString>) -> Option<OsString> {
    let existing = path_var.unwrap_or_default();
    std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&existing)))
        .ok()
}

/// A [`Command`] for `tool`, using the managed or system copy found by
/// [`locate`] (or the bare name if there is none, so the OS reports the
/// usual "not found"). The managed folder is put first on the child's
/// `PATH`.
pub fn command(tool: Tool) -> Command {
    let program = locate(tool)
        .map(|l| l.path)
        .unwrap_or_else(|| PathBuf::from(tool.file_name()));
    let mut cmd = Command::new(program);
    if let Some(dirs) = managed_dirs().filter(|d| d.bin.is_dir()) {
        if let Some(path) = prepend_to_path(&dirs.bin, std::env::var_os("PATH")) {
            cmd.env("PATH", path);
        }
    }
    cmd
}

/// Whether the managed PO Token provider *and* its plugin are installed.
pub fn pot_installed(dirs: &Dirs) -> bool {
    is_executable(&dirs.bin.join(Tool::PotProvider.file_name()))
        && dirs.plugins.join(Tool::PotPlugin.file_name()).is_file()
}

/// The yt-dlp arguments that switch on the managed PO Token provider: load
/// the plugin zip, and tell its command-line provider where `bgutil-pot` is.
/// Empty if the provider or the plugin isn't installed.
pub fn pot_args(dirs: &Dirs) -> Vec<String> {
    if !pot_installed(dirs) {
        return Vec::new();
    }
    vec![
        "--plugin-dirs".to_string(),
        dirs.plugins.to_string_lossy().into_owned(),
        "--extractor-args".to_string(),
        format!(
            "youtubepot-bgutilcli:cli_path={}",
            dirs.bin.join(Tool::PotProvider.file_name()).display()
        ),
    ]
}

/// The first line of `<tool> --version` (or `-version`), if it runs.
pub fn version_of(tool: Tool, path: &Path) -> Option<String> {
    let output = Command::new(path).arg(tool.version_arg()).output().ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .next()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
}

// ── record of what was installed ──────────────────────────────────────────────

const RECORD_FILE: &str = "tools.json";

/// What `setup`/`update` last installed for one tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    /// Release tag, e.g. `2026.12.12` or `v2.9.9`.
    pub tag: String,
    /// SHA-256 of the downloaded release file.
    pub sha256: String,
}

fn read_record(dir: &Path) -> BTreeMap<String, Installed> {
    let mut out = BTreeMap::new();
    let Ok(text) = fs::read_to_string(dir.join(RECORD_FILE)) else {
        return out;
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&text) else {
        return out;
    };
    for (name, entry) in map {
        if let (Some(tag), Some(sha256)) = (
            entry.get("tag").and_then(Value::as_str),
            entry.get("sha256").and_then(Value::as_str),
        ) {
            out.insert(
                name,
                Installed {
                    tag: tag.to_string(),
                    sha256: sha256.to_string(),
                },
            );
        }
    }
    out
}

/// What was installed into `dir` (the `bin` folder) for `tool`, if the
/// record knows.
pub fn installed_info(dir: &Path, tool: Tool) -> Option<Installed> {
    read_record(dir).remove(tool.name())
}

fn write_record(dir: &Path, record: &BTreeMap<String, Installed>) -> Result<(), String> {
    let mut map = serde_json::Map::new();
    for (name, info) in record {
        map.insert(
            name.clone(),
            json!({ "tag": info.tag, "sha256": info.sha256 }),
        );
    }
    let text = serde_json::to_string_pretty(&Value::Object(map)).map_err(|e| e.to_string())?;
    fs::write(dir.join(RECORD_FILE), text + "\n")
        .map_err(|e| format!("Could not write {RECORD_FILE}: {e}"))
}

// ── installing ────────────────────────────────────────────────────────────────

/// Largest file `setup` will download, and largest single file it will
/// unpack (the biggest real ones are Deno, ~100 MB, and ffmpeg, ~175 MB).
pub const MAX_BYTES: u64 = 400 * 1024 * 1024;

/// Largest amount a `.tar.xz` may unpack to (the ffmpeg archive is ~520 MB).
const MAX_UNPACKED_BYTES: u64 = 1536 * 1024 * 1024;

/// Network access used by the installer. Implemented over HTTPS in
/// `core::net`; tests use an in-memory fake.
pub trait Fetch {
    /// Downloads a small text file (a checksum list, a release page).
    fn get_text(&self, url: &str) -> Result<String, String>;
    /// The `Location` a URL redirects to, *without* following it.
    fn redirect_location(&self, url: &str) -> Result<String, String>;
    /// Downloads `url` into `dest`, calling `progress(done, total)` as bytes
    /// arrive.
    fn download(
        &self,
        url: &str,
        dest: &Path,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<(), String>;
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
fn latest_tag(fetch: &dyn Fetch, tool: Tool) -> Result<String, String> {
    let latest = latest_url(tool).ok_or_else(|| format!("{} cannot be installed", tool.name()))?;
    let location = fetch.redirect_location(&latest)?;
    tag_from_location(&location).ok_or_else(|| {
        format!(
            "Could not read the latest {} version from {location:?}",
            tool.name()
        )
    })
}

fn no_download(tool: Tool, platform: Platform) -> String {
    format!(
        "{} has no download for {} — install it yourself and make sure it is on PATH.",
        tool.name(),
        platform.label()
    )
}

/// Finds the newest release of `tool` and the checksum of its asset for
/// `platform`.
pub fn resolve_latest(
    fetch: &dyn Fetch,
    tool: Tool,
    platform: Platform,
) -> Result<Release, String> {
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
        Tool::Ffprobe => Err("ffprobe is installed together with ffmpeg".to_string()),
    }
}

/// The SHA-256 GitHub publishes for `file` in release `tag` of `repo`:
/// read from the release page, or — if the page doesn't show it — from the
/// API. Never guessed: with no published digest there is no install.
fn published_digest(
    fetch: &dyn Fetch,
    repo: &str,
    tag: &str,
    file: &str,
) -> Result<String, String> {
    let page_error = match fetch.get_text(&release_page_url(repo, tag)) {
        Ok(html) => match digest_for(&parse_release_page(&html), file) {
            Some(d) => return Ok(d),
            None => "the release page shows no digest for it".to_string(),
        },
        Err(e) => e,
    };
    match fetch
        .get_text(&release_api_url(repo))
        .and_then(|json| parse_release_api(&json))
    {
        Ok((api_tag, list)) if api_tag == tag => digest_for(&list, file).ok_or_else(|| {
            format!(
                "No published SHA-256 for {file} ({page_error}; the GitHub API lists none either)"
            )
        }),
        Ok(_) => Err(format!(
            "A newer {repo} release came out while installing — please try again."
        )),
        Err(api_error) => Err(format!(
            "No published SHA-256 for {file} ({page_error}; GitHub API: {api_error})"
        )),
    }
}

/// How [`install`] should treat a tool that is already installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// `setup`: install if missing; reinstall the latest even if present
    /// only when `force` is set.
    Setup { force: bool },
    /// `update`: replace an installed tool with a newer release; never
    /// installs a tool that isn't there yet.
    Update,
}

/// What [`install`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Downloaded, verified and put in place.
    Installed { tag: String, version: String },
    /// `setup` found it already installed and left it alone.
    AlreadyInstalled { tag: Option<String> },
    /// `update` found the installed release is the newest one.
    UpToDate { tag: String },
    /// `update` found nothing installed to update.
    NotInstalled,
}

/// Removes a file when dropped — keeps half-downloaded files from piling up
/// in the managed folder on any error path.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Installs (or updates) `tool` into `dirs`.
///
/// The release file is downloaded to a temporary name, its SHA-256 is
/// compared with the published one, the executables are unpacked if they came
/// in an archive, `verify` is run on each (the real one executes
/// `--version`), and only then are they moved over their final names — so an
/// existing working copy is never replaced by something that failed a check.
pub fn install(
    fetch: &dyn Fetch,
    tool: Tool,
    platform: Platform,
    dirs: &Dirs,
    mode: Mode,
    verify: &dyn Fn(&Path) -> Result<String, String>,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Outcome, String> {
    let dir = dirs.for_tool(tool);
    let final_path = dir.join(tool.file_name());
    let present = final_path.is_file();
    let record = installed_info(&dirs.bin, tool);

    match mode {
        Mode::Setup { force: false } if present => {
            return Ok(Outcome::AlreadyInstalled {
                tag: record.map(|r| r.tag),
            });
        }
        Mode::Update if !present => return Ok(Outcome::NotInstalled),
        _ => {}
    }

    let release = resolve_latest(fetch, tool, platform)?;
    if mode == Mode::Update {
        if let Some(rec) = &record {
            if rec.tag == release.tag && rec.sha256 == release.sha256 {
                return Ok(Outcome::UpToDate { tag: release.tag });
            }
        }
    }

    for d in [&dirs.bin, &dirs.plugins] {
        if d.as_path() == dir || d == &dirs.bin {
            fs::create_dir_all(d).map_err(|e| format!("Could not create {}: {e}", d.display()))?;
        }
    }

    let url = download_url(tool, &release.tag, &release.asset.file).ok_or("no download URL")?;
    let downloaded = TempFile(dir.join(format!(".{}.download", release.asset.file)));
    fetch.download(&url, &downloaded.0, progress)?;

    let actual = sha256_file(&downloaded.0)
        .map_err(|e| format!("Could not read the download to check it: {e}"))?;
    if actual != release.sha256 {
        return Err(format!(
            "Checksum mismatch for {} (expected {}, got {actual}) — the download was discarded.",
            release.asset.file, release.sha256
        ));
    }

    // What ends up on disk: (final file name, is it an executable?).
    let outputs: Vec<(String, bool)> = match release.asset.kind {
        AssetKind::Binary => vec![(tool.file_name(), true)],
        AssetKind::File => vec![(tool.file_name(), false)],
        AssetKind::Zip(members) | AssetKind::TarXz(members) => {
            members.iter().map(|m| (m.to_string(), true)).collect()
        }
    };
    let staged: Vec<TempFile> = outputs
        .iter()
        .map(|(name, _)| TempFile(dir.join(format!(".{name}.new"))))
        .collect();

    match release.asset.kind {
        AssetKind::Binary | AssetKind::File => fs::copy(&downloaded.0, &staged[0].0)
            .map(|_| ())
            .map_err(|e| format!("Could not stage {}: {e}", tool.name()))?,
        AssetKind::Zip(members) => {
            let dests: Vec<&Path> = staged.iter().map(|t| t.0.as_path()).collect();
            extract_zip_members(&downloaded.0, members, &dests)?
        }
        AssetKind::TarXz(members) => {
            let dests: Vec<&Path> = staged.iter().map(|t| t.0.as_path()).collect();
            extract_tar_xz_members(&downloaded.0, members, &dests)?
        }
    }

    let mut version = None;
    for ((name, executable), tmp) in outputs.iter().zip(&staged) {
        if *executable {
            make_executable(&tmp.0)?;
        }
        let found = verify(&tmp.0)
            .map_err(|e| format!("The downloaded {name} does not work on this machine: {e}"))?;
        version.get_or_insert(found);
    }

    for ((name, _), tmp) in outputs.iter().zip(&staged) {
        replace_file(&tmp.0, &dir.join(name))?;
    }

    let mut record = read_record(&dirs.bin);
    record.insert(
        tool.name().to_string(),
        Installed {
            tag: release.tag.clone(),
            sha256: release.sha256,
        },
    );
    write_record(&dirs.bin, &record)?;

    Ok(Outcome::Installed {
        tag: release.tag,
        version: version.unwrap_or_default(),
    })
}

/// Whether an archive entry named `entry` is the executable called `member`:
/// the exact name (Deno's zip), or `…/bin/<member>` (ffmpeg's archives, whose
/// top folder is named after the version). Entries are only ever *matched*
/// by name — output paths never come from an archive, so a malicious archive
/// cannot write anywhere else.
fn member_matches(entry: &str, member: &str) -> bool {
    let entry = entry.replace('\\', "/");
    entry == member
        || entry == format!("bin/{member}")
        || entry.ends_with(&format!("/bin/{member}"))
}

/// Unpacks each of `members` from a zip into the matching path of `dests`.
fn extract_zip_members(zip_path: &Path, members: &[&str], dests: &[&Path]) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|e| format!("Could not open the archive: {e}"))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|e| format!("The download is not a valid zip: {e}"))?;
    let mut found = vec![false; members.len()];

    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|e| format!("Could not read the zip: {e}"))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().to_string();
        let Some(slot) = members
            .iter()
            .enumerate()
            .position(|(i, m)| !found[i] && member_matches(&name, m))
        else {
            continue;
        };
        if entry.size() > MAX_BYTES {
            return Err(format!("The archive entry {name:?} is too large"));
        }
        let mut out = File::create(dests[slot])
            .map_err(|e| format!("Could not create {}: {e}", members[slot]))?;
        io::copy(&mut (&mut entry).take(MAX_BYTES), &mut out)
            .map_err(|e| format!("Could not unpack {}: {e}", members[slot]))?;
        out.flush().map_err(|e| e.to_string())?;
        found[slot] = true;
    }
    match found.iter().position(|f| !f) {
        Some(missing) => Err(format!(
            "The archive does not contain {:?}",
            members[missing]
        )),
        None => Ok(()),
    }
}

/// A writer that stops (with an error) once more than `left` bytes arrive.
struct LimitedWriter<W: Write> {
    inner: W,
    left: u64,
}

impl<W: Write> Write for LimitedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() as u64 > self.left {
            return Err(io::Error::other("the archive unpacks to more than allowed"));
        }
        self.left -= buf.len() as u64;
        self.inner.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Unpacks each of `members` from a `.tar.xz` into the matching path of
/// `dests`. The xz layer is decoded into a temporary `.tar` next to the
/// archive first (deleted afterwards), then that is read entry by entry.
fn extract_tar_xz_members(
    archive_path: &Path,
    members: &[&str],
    dests: &[&Path],
) -> Result<(), String> {
    let tar_path = PathBuf::from(format!("{}.tar", archive_path.display()));
    let _cleanup = TempFile(tar_path.clone());
    {
        let mut input = BufReader::new(
            File::open(archive_path).map_err(|e| format!("Could not open the archive: {e}"))?,
        );
        let out = File::create(&tar_path)
            .map_err(|e| format!("Could not create a temporary file: {e}"))?;
        let mut out = LimitedWriter {
            inner: BufWriter::new(out),
            left: MAX_UNPACKED_BYTES,
        };
        lzma_rs::xz_decompress(&mut input, &mut out)
            .map_err(|e| format!("The download is not a valid .tar.xz: {e}"))?;
        out.flush().map_err(|e| e.to_string())?;
    }

    let mut archive = tar::Archive::new(BufReader::new(
        File::open(&tar_path).map_err(|e| format!("Could not reopen the unpacked archive: {e}"))?,
    ));
    let mut found = vec![false; members.len()];
    let entries = archive
        .entries()
        .map_err(|e| format!("Could not read the archive: {e}"))?;
    for entry in entries {
        let mut entry = entry.map_err(|e| format!("Could not read the archive: {e}"))?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let name = entry
            .path()
            .map_err(|e| format!("Bad name in the archive: {e}"))?
            .to_string_lossy()
            .into_owned();
        let Some(slot) = members
            .iter()
            .enumerate()
            .position(|(i, m)| !found[i] && member_matches(&name, m))
        else {
            continue;
        };
        if entry.size() > MAX_BYTES {
            return Err(format!("The archive entry {name:?} is too large"));
        }
        let mut out = File::create(dests[slot])
            .map_err(|e| format!("Could not create {}: {e}", members[slot]))?;
        io::copy(&mut (&mut entry).take(MAX_BYTES), &mut out)
            .map_err(|e| format!("Could not unpack {}: {e}", members[slot]))?;
        out.flush().map_err(|e| e.to_string())?;
        found[slot] = true;
    }
    match found.iter().position(|f| !f) {
        Some(missing) => Err(format!(
            "The archive does not contain {:?}",
            members[missing]
        )),
        None => Ok(()),
    }
}

fn make_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("Could not make {} executable: {e}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Moves `from` over `to`. On Unix a rename replaces the target atomically;
/// elsewhere an existing target is removed first.
fn replace_file(from: &Path, to: &Path) -> Result<(), String> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let _ = fs::remove_file(to);
    fs::rename(from, to).map_err(|e| format!("Could not put {} in place: {e}", to.display()))
}

/// Checks that `path` is a yt-dlp plugin zip: it has the `yt_dlp_plugins/`
/// folder yt-dlp looks for.
fn check_plugin_zip(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let archive = zip::ZipArchive::new(file).map_err(|e| format!("not a valid zip: {e}"))?;
    if archive
        .file_names()
        .any(|n| n.starts_with("yt_dlp_plugins/"))
    {
        Ok("plugin".to_string())
    } else {
        Err("it has no yt_dlp_plugins folder".to_string())
    }
}

/// The real `verify` step for [`install`]: runs the staged program with its
/// version flag and returns the first line it prints (the plugin zip is
/// checked for the folder yt-dlp needs instead).
pub fn run_version_check(tool: Tool) -> impl Fn(&Path) -> Result<String, String> {
    move |path| {
        if tool == Tool::PotPlugin {
            return check_plugin_zip(path);
        }
        version_of(tool, path)
            .ok_or_else(|| format!("`{} {}` failed", tool.name(), tool.version_arg()))
    }
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    const LINUX: Platform = Platform {
        os: Os::Linux,
        arch: Arch::X86_64,
    };

    /// A unique, empty temp directory removed on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> TempDir {
            let dir = std::env::temp_dir().join(format!(
                "subtitleify_tools_{label}_{}_{:x}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// `bin` is the given folder itself; plugins go in a sub-folder.
    fn dirs_at(bin: &Path) -> Dirs {
        Dirs {
            bin: bin.to_path_buf(),
            plugins: bin.join("plugins"),
        }
    }

    /// The tests install "into a folder"; this lets them pass just its path.
    fn install(
        fetch: &dyn Fetch,
        tool: Tool,
        platform: Platform,
        bin: &Path,
        mode: Mode,
        verify: &dyn Fn(&Path) -> Result<String, String>,
        progress: &mut dyn FnMut(u64, Option<u64>),
    ) -> Result<Outcome, String> {
        super::install(fetch, tool, platform, &dirs_at(bin), mode, verify, progress)
    }

    #[cfg(unix)]
    fn write_exe(path: &Path, contents: &[u8], executable: bool) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, contents).unwrap();
        let mode = if executable { 0o755 } else { 0o644 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    // ── platform / assets / urls ──

    #[test]
    fn platform_is_mapped_from_rust_constants() {
        assert_eq!(Platform::from_consts("linux", "x86_64"), Some(LINUX));
        assert_eq!(
            Platform::from_consts("macos", "aarch64"),
            Some(Platform {
                os: Os::Mac,
                arch: Arch::Aarch64
            })
        );
        assert_eq!(Platform::from_consts("freebsd", "x86_64"), None);
        assert_eq!(Platform::from_consts("linux", "riscv64"), None);
        assert_eq!(LINUX.label(), "linux x86_64");
    }

    #[test]
    fn assets_follow_the_official_release_names() {
        let linux_arm = Platform::from_consts("linux", "aarch64").unwrap();
        let mac = Platform::from_consts("macos", "aarch64").unwrap();
        let win = Platform::from_consts("windows", "x86_64").unwrap();

        assert_eq!(asset_for(Tool::YtDlp, LINUX).unwrap().file, "yt-dlp_linux");
        assert_eq!(
            asset_for(Tool::YtDlp, linux_arm).unwrap().file,
            "yt-dlp_linux_aarch64"
        );
        assert_eq!(asset_for(Tool::YtDlp, mac).unwrap().file, "yt-dlp_macos");
        assert_eq!(asset_for(Tool::YtDlp, win).unwrap().file, "yt-dlp.exe");
        assert_eq!(
            asset_for(Tool::YtDlp, LINUX).unwrap().kind,
            AssetKind::Binary
        );

        let deno = asset_for(Tool::Deno, LINUX).unwrap();
        assert_eq!(deno.file, "deno-x86_64-unknown-linux-gnu.zip");
        assert_eq!(deno.kind, AssetKind::Zip(&["deno"]));
        assert_eq!(
            asset_for(Tool::Deno, mac).unwrap().file,
            "deno-aarch64-apple-darwin.zip"
        );
        assert_eq!(
            asset_for(Tool::Deno, win).unwrap().kind,
            AssetKind::Zip(&["deno.exe"])
        );

        assert!(
            asset_for(Tool::Ffmpeg, LINUX).is_none(),
            "ffmpeg is never downloaded"
        );
        assert!(asset_for(
            Tool::YtDlp,
            Platform::from_consts("windows", "aarch64").unwrap()
        )
        .is_none());
    }

    #[test]
    fn urls_point_at_the_official_repositories() {
        assert_eq!(
            latest_url(Tool::YtDlp).unwrap(),
            "https://github.com/yt-dlp/yt-dlp/releases/latest"
        );
        assert_eq!(
            download_url(Tool::Deno, "v2.9.9", "deno-x86_64-unknown-linux-gnu.zip").unwrap(),
            "https://github.com/denoland/deno/releases/download/v2.9.9/deno-x86_64-unknown-linux-gnu.zip"
        );
        assert_eq!(
            checksum_url(Tool::YtDlp, "2026.12.12", "yt-dlp_linux").unwrap(),
            "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/SHA2-256SUMS"
        );
        assert_eq!(
            checksum_url(Tool::Deno, "v2.9.9", "deno-x86_64-unknown-linux-gnu.zip").unwrap(),
            "https://github.com/denoland/deno/releases/download/v2.9.9/deno-x86_64-unknown-linux-gnu.zip.sha256sum"
        );
        assert!(latest_url(Tool::Ffmpeg).is_none());
    }

    #[test]
    fn tags_are_read_from_redirects_and_validated() {
        assert_eq!(
            tag_from_location("https://github.com/yt-dlp/yt-dlp/releases/tag/2026.12.12")
                .as_deref(),
            Some("2026.12.12")
        );
        assert_eq!(
            tag_from_location("/denoland/deno/releases/tag/v2.9.9").as_deref(),
            Some("v2.9.9")
        );
        assert_eq!(
            tag_from_location("https://github.com/o/r/releases/tag/1.2.3?x=1").as_deref(),
            Some("1.2.3")
        );
        assert_eq!(tag_from_location("https://github.com/o/r/releases"), None);
        assert_eq!(
            tag_from_location("https://github.com/o/r/releases/tag/"),
            None
        );
        assert_eq!(
            tag_from_location("https://github.com/o/r/releases/tag/a%2Fb"),
            None
        );
        assert_eq!(
            tag_from_location("https://github.com/o/r/releases/tag/a b"),
            None
        );
    }

    // ── checksums ──

    #[test]
    fn sha256_matches_the_known_value() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let dir = TempDir::new("sha");
        let file = dir.path().join("f");
        fs::write(&file, b"abc").unwrap();
        assert_eq!(sha256_file(&file).unwrap(), sha256_hex(b"abc"));
        assert!(sha256_file(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn checksum_lists_are_parsed() {
        let h1 = "a".repeat(64);
        let h2 = "B".repeat(64);
        let list = format!("{h1}  yt-dlp\n{h2} *yt-dlp_linux\nnot a line\n");
        assert_eq!(parse_checksum(&list, "yt-dlp").unwrap(), h1);
        assert_eq!(
            parse_checksum(&list, "yt-dlp_linux").unwrap(),
            "b".repeat(64)
        );
        assert_eq!(parse_checksum(&list, "other"), None);
        assert_eq!(
            parse_checksum("abc123  file", "file"),
            None,
            "hash too short"
        );
        assert_eq!(
            parse_checksum(&format!("{}  file", "z".repeat(64)), "file"),
            None,
            "not hex"
        );
    }

    // ── lookup ──

    #[cfg(unix)]
    #[test]
    fn path_search_finds_executables_only() {
        let a = TempDir::new("pa");
        let b = TempDir::new("pb");
        write_exe(&a.path().join("tool"), b"x", false);
        write_exe(&b.path().join("tool"), b"x", true);
        let path = std::env::join_paths([a.path(), b.path()]).unwrap();

        assert_eq!(
            find_in_path("tool", Some(&path)),
            Some(b.path().join("tool")),
            "a file without the executable bit is skipped"
        );
        assert_eq!(find_in_path("nothing", Some(&path)), None);
        assert_eq!(find_in_path("tool", None), None);
    }

    #[cfg(unix)]
    #[test]
    fn first_executable_on_path_wins() {
        let a = TempDir::new("w1");
        let b = TempDir::new("w2");
        write_exe(&a.path().join("tool"), b"1", true);
        write_exe(&b.path().join("tool"), b"2", true);
        let path = std::env::join_paths([a.path(), b.path()]).unwrap();
        assert_eq!(
            find_in_path("tool", Some(&path)),
            Some(a.path().join("tool"))
        );
    }

    #[cfg(unix)]
    #[test]
    fn managed_copy_beats_path() {
        let managed = TempDir::new("managed");
        let system = TempDir::new("system");
        let dirs = dirs_at(managed.path());
        for name in ["yt-dlp", "ffmpeg"] {
            write_exe(&managed.path().join(name), b"m", true);
            write_exe(&system.path().join(name), b"s", true);
        }
        let path = std::env::join_paths([system.path()]).unwrap();

        let yt = locate_in(Tool::YtDlp, Some(&dirs), Some(&path)).unwrap();
        assert_eq!(yt.source, Source::Managed);
        assert_eq!(yt.path, managed.path().join("yt-dlp"));
        let ff = locate_in(Tool::Ffmpeg, Some(&dirs), Some(&path)).unwrap();
        assert_eq!(
            ff.source,
            Source::Managed,
            "a downloaded ffmpeg is preferred too"
        );

        let none = TempDir::new("empty");
        let empty = dirs_at(none.path());
        let fallback = locate_in(Tool::YtDlp, Some(&empty), Some(&path)).unwrap();
        assert_eq!(fallback.source, Source::System);
        assert!(locate_in(Tool::Deno, Some(&empty), Some(&path)).is_none());
        assert!(locate_in(Tool::YtDlp, None, Some(&path)).is_some());
    }

    #[cfg(unix)]
    #[test]
    fn the_plugin_is_found_only_in_the_plugins_folder() {
        let managed = TempDir::new("plugin");
        let dirs = dirs_at(managed.path());
        let path = std::env::join_paths([managed.path()]).unwrap();
        assert!(locate_in(Tool::PotPlugin, Some(&dirs), Some(&path)).is_none());

        fs::create_dir_all(&dirs.plugins).unwrap();
        fs::write(dirs.plugins.join(Tool::PotPlugin.file_name()), b"zip").unwrap();
        let found = locate_in(Tool::PotPlugin, Some(&dirs), Some(&path)).unwrap();
        assert_eq!(found.source, Source::Managed);
        assert!(locate_in(Tool::PotPlugin, None, Some(&path)).is_none());
    }

    #[test]
    fn managed_folder_goes_first_on_the_child_path() {
        let joined =
            prepend_to_path(Path::new("/managed"), Some(OsString::from("/usr/bin:/bin"))).unwrap();
        let parts: Vec<PathBuf> = std::env::split_paths(&joined).collect();
        assert_eq!(parts[0], PathBuf::from("/managed"));
        assert_eq!(parts.len(), 3);
    }

    // ── installing, with an in-memory "network" ──

    /// Serves canned responses and counts calls.
    struct FakeFetch {
        tag: RefCell<String>,
        files: RefCell<HashMap<String, Vec<u8>>>,
        sums: RefCell<HashMap<String, String>>,
        downloads: RefCell<u32>,
        lookups: RefCell<u32>,
    }

    impl FakeFetch {
        fn new(tag: &str) -> FakeFetch {
            FakeFetch {
                tag: RefCell::new(tag.to_string()),
                files: RefCell::new(HashMap::new()),
                sums: RefCell::new(HashMap::new()),
                downloads: RefCell::new(0),
                lookups: RefCell::new(0),
            }
        }

        /// Publishes `bytes` as the yt-dlp Linux asset of the current tag.
        fn publish_yt_dlp(&self, bytes: &[u8]) {
            let tag = self.tag.borrow().clone();
            let url = download_url(Tool::YtDlp, &tag, "yt-dlp_linux").unwrap();
            self.files.borrow_mut().insert(url, bytes.to_vec());
            self.sums.borrow_mut().insert(
                checksum_url(Tool::YtDlp, &tag, "yt-dlp_linux").unwrap(),
                format!("{}  yt-dlp_linux\n", sha256_hex(bytes)),
            );
        }

        fn publish_deno(&self, zip_bytes: &[u8], listed_hash: &str) {
            let tag = self.tag.borrow().clone();
            let asset = "deno-x86_64-unknown-linux-gnu.zip";
            self.files.borrow_mut().insert(
                download_url(Tool::Deno, &tag, asset).unwrap(),
                zip_bytes.to_vec(),
            );
            self.sums.borrow_mut().insert(
                checksum_url(Tool::Deno, &tag, asset).unwrap(),
                format!("{listed_hash}  {asset}\n"),
            );
        }
    }

    impl Fetch for FakeFetch {
        fn get_text(&self, url: &str) -> Result<String, String> {
            self.sums
                .borrow()
                .get(url)
                .cloned()
                .ok_or_else(|| format!("404 {url}"))
        }
        fn redirect_location(&self, url: &str) -> Result<String, String> {
            *self.lookups.borrow_mut() += 1;
            let repo = if url.contains("yt-dlp/yt-dlp") {
                "yt-dlp/yt-dlp"
            } else if url.contains("denoland/deno") {
                "denoland/deno"
            } else {
                POT_REPO
            };
            Ok(format!(
                "https://github.com/{repo}/releases/tag/{}",
                self.tag.borrow()
            ))
        }
        fn download(
            &self,
            url: &str,
            dest: &Path,
            progress: &mut dyn FnMut(u64, Option<u64>),
        ) -> Result<(), String> {
            *self.downloads.borrow_mut() += 1;
            let bytes = self
                .files
                .borrow()
                .get(url)
                .cloned()
                .ok_or_else(|| format!("404 {url}"))?;
            fs::write(dest, &bytes).map_err(|e| e.to_string())?;
            progress(bytes.len() as u64, Some(bytes.len() as u64));
            Ok(())
        }
    }

    fn accept_all(_: &Path) -> Result<String, String> {
        Ok("test-version".to_string())
    }

    fn run(
        fetch: &FakeFetch,
        tool: Tool,
        dir: &Path,
        mode: Mode,
        verify: &dyn Fn(&Path) -> Result<String, String>,
    ) -> Result<Outcome, String> {
        install(fetch, tool, LINUX, dir, mode, verify, &mut |_, _| {})
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .filter(|n| n.starts_with('.'))
            .collect()
    }

    #[test]
    fn setup_downloads_verifies_and_installs() {
        let fetch = FakeFetch::new("2026.12.12");
        fetch.publish_yt_dlp(b"pretend this is yt-dlp");
        let dir = TempDir::new("setup");
        let mut progress_calls = 0;
        let outcome = install(
            &fetch,
            Tool::YtDlp,
            LINUX,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
            &mut |_, _| progress_calls += 1,
        )
        .unwrap();

        assert_eq!(
            outcome,
            Outcome::Installed {
                tag: "2026.12.12".into(),
                version: "test-version".into()
            }
        );
        assert!(progress_calls > 0);
        let installed = dir.path().join("yt-dlp");
        assert_eq!(fs::read(&installed).unwrap(), b"pretend this is yt-dlp");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&installed).unwrap().permissions().mode() & 0o111,
                0o111
            );
        }
        let info = installed_info(dir.path(), Tool::YtDlp).unwrap();
        assert_eq!(info.tag, "2026.12.12");
        assert_eq!(info.sha256, sha256_hex(b"pretend this is yt-dlp"));
        assert!(
            leftovers(dir.path()).is_empty(),
            "no temp files are left behind"
        );
    }

    #[test]
    fn setup_leaves_an_existing_install_alone_without_touching_the_network() {
        let fetch = FakeFetch::new("2026.12.12");
        fetch.publish_yt_dlp(b"v1");
        let dir = TempDir::new("again");
        run(
            &fetch,
            Tool::YtDlp,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap();
        let (lookups, downloads) = (*fetch.lookups.borrow(), *fetch.downloads.borrow());

        let outcome = run(
            &fetch,
            Tool::YtDlp,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap();
        assert_eq!(
            outcome,
            Outcome::AlreadyInstalled {
                tag: Some("2026.12.12".into())
            }
        );
        assert_eq!(
            (*fetch.lookups.borrow(), *fetch.downloads.borrow()),
            (lookups, downloads)
        );

        let forced = run(
            &fetch,
            Tool::YtDlp,
            dir.path(),
            Mode::Setup { force: true },
            &accept_all,
        )
        .unwrap();
        assert!(matches!(forced, Outcome::Installed { .. }));
        assert_eq!(*fetch.downloads.borrow(), downloads + 1);
    }

    #[test]
    fn update_replaces_only_when_a_newer_release_exists() {
        let fetch = FakeFetch::new("2026.01.01");
        fetch.publish_yt_dlp(b"old build");
        let dir = TempDir::new("update");

        assert_eq!(
            run(&fetch, Tool::YtDlp, dir.path(), Mode::Update, &accept_all).unwrap(),
            Outcome::NotInstalled
        );
        run(
            &fetch,
            Tool::YtDlp,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap();
        assert_eq!(
            run(&fetch, Tool::YtDlp, dir.path(), Mode::Update, &accept_all).unwrap(),
            Outcome::UpToDate {
                tag: "2026.01.01".into()
            }
        );

        *fetch.tag.borrow_mut() = "2026.02.02".to_string();
        fetch.publish_yt_dlp(b"new build");
        let outcome = run(&fetch, Tool::YtDlp, dir.path(), Mode::Update, &accept_all).unwrap();
        assert!(matches!(outcome, Outcome::Installed { ref tag, .. } if tag == "2026.02.02"));
        assert_eq!(fs::read(dir.path().join("yt-dlp")).unwrap(), b"new build");
        assert_eq!(
            installed_info(dir.path(), Tool::YtDlp).unwrap().tag,
            "2026.02.02"
        );
    }

    #[test]
    fn a_checksum_mismatch_is_rejected_and_keeps_the_old_install() {
        let fetch = FakeFetch::new("2026.01.01");
        fetch.publish_yt_dlp(b"good build");
        let dir = TempDir::new("mismatch");
        run(
            &fetch,
            Tool::YtDlp,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap();

        // The next release's file does not match the checksum published for it.
        *fetch.tag.borrow_mut() = "2026.02.02".to_string();
        fetch.publish_yt_dlp(b"tampered build");
        let tag = fetch.tag.borrow().clone();
        fetch.sums.borrow_mut().insert(
            checksum_url(Tool::YtDlp, &tag, "yt-dlp_linux").unwrap(),
            format!(
                "{}  yt-dlp_linux\n",
                sha256_hex(b"what the publisher signed")
            ),
        );

        let err = run(&fetch, Tool::YtDlp, dir.path(), Mode::Update, &accept_all).unwrap_err();
        assert!(err.contains("Checksum mismatch"), "{err}");
        assert_eq!(fs::read(dir.path().join("yt-dlp")).unwrap(), b"good build");
        assert_eq!(
            installed_info(dir.path(), Tool::YtDlp).unwrap().tag,
            "2026.01.01"
        );
        assert!(leftovers(dir.path()).is_empty());
    }

    #[test]
    fn a_download_that_does_not_run_is_not_installed() {
        let fetch = FakeFetch::new("2026.01.01");
        fetch.publish_yt_dlp(b"broken");
        let dir = TempDir::new("noverify");
        let err = run(
            &fetch,
            Tool::YtDlp,
            dir.path(),
            Mode::Setup { force: false },
            &|_| Err("exec format error".to_string()),
        )
        .unwrap_err();
        assert!(err.contains("does not work"), "{err}");
        assert!(!dir.path().join("yt-dlp").exists());
        assert!(leftovers(dir.path()).is_empty());
    }

    #[test]
    fn missing_checksums_or_files_fail_cleanly() {
        let fetch = FakeFetch::new("2026.01.01");
        let dir = TempDir::new("missing");
        let err = run(
            &fetch,
            Tool::YtDlp,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap_err();
        assert!(err.contains("404"), "{err}");

        // Checksum list present but the asset is not in it.
        fetch.sums.borrow_mut().insert(
            checksum_url(Tool::YtDlp, "2026.01.01", "yt-dlp_linux").unwrap(),
            format!("{}  something_else\n", "a".repeat(64)),
        );
        let err = run(
            &fetch,
            Tool::YtDlp,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap_err();
        assert!(err.contains("No valid SHA-256"), "{err}");

        let unsupported = install(
            &fetch,
            Tool::YtDlp,
            Platform::from_consts("windows", "aarch64").unwrap(),
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(unsupported.contains("no download"), "{unsupported}");
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = io::Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buf);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            for (name, data) in entries {
                writer.start_file(*name, options).unwrap();
                writer.write_all(data).unwrap();
            }
            writer.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn zip_assets_are_unpacked_by_exact_entry_name() {
        let zip_bytes = make_zip(&[("../deno", b"evil"), ("deno", b"real deno binary")]);
        let fetch = FakeFetch::new("v2.9.9");
        fetch.publish_deno(&zip_bytes, &sha256_hex(&zip_bytes));
        let dir = TempDir::new("zip");
        let outcome = run(
            &fetch,
            Tool::Deno,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap();
        assert!(matches!(outcome, Outcome::Installed { .. }));
        assert_eq!(
            fs::read(dir.path().join("deno")).unwrap(),
            b"real deno binary"
        );
        assert!(
            !dir.path().parent().unwrap().join("deno").exists(),
            "nothing escapes the folder"
        );
        assert!(leftovers(dir.path()).is_empty());
    }

    #[test]
    fn zip_without_the_expected_entry_is_rejected() {
        let zip_bytes = make_zip(&[("README", b"hello")]);
        let fetch = FakeFetch::new("v2.9.9");
        fetch.publish_deno(&zip_bytes, &sha256_hex(&zip_bytes));
        let dir = TempDir::new("zipbad");
        let err = run(
            &fetch,
            Tool::Deno,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap_err();
        assert!(err.contains("does not contain"), "{err}");
        assert!(!dir.path().join("deno").exists());
        assert!(leftovers(dir.path()).is_empty());
    }

    #[test]
    fn a_zip_with_the_wrong_checksum_is_rejected_before_unpacking() {
        let zip_bytes = make_zip(&[("deno", b"real deno binary")]);
        let fetch = FakeFetch::new("v2.9.9");
        fetch.publish_deno(&zip_bytes, &"0".repeat(64));
        let dir = TempDir::new("zipsum");
        let err = run(
            &fetch,
            Tool::Deno,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap_err();
        assert!(err.contains("Checksum mismatch"), "{err}");
        assert!(!dir.path().join("deno").exists());
    }

    // ── the install record ──

    #[test]
    fn the_record_survives_a_round_trip_and_bad_files() {
        let dir = TempDir::new("record");
        assert!(read_record(dir.path()).is_empty());

        let mut record = BTreeMap::new();
        record.insert(
            "yt-dlp".to_string(),
            Installed {
                tag: "1".into(),
                sha256: "a".repeat(64),
            },
        );
        write_record(dir.path(), &record).unwrap();
        assert_eq!(read_record(dir.path()), record);
        assert_eq!(installed_info(dir.path(), Tool::YtDlp).unwrap().tag, "1");
        assert!(installed_info(dir.path(), Tool::Deno).is_none());

        fs::write(dir.path().join(RECORD_FILE), "not json").unwrap();
        assert!(read_record(dir.path()).is_empty());
    }

    // ── the PO Token provider and plugin, ffmpeg ──

    /// `<li>`s shaped like GitHub's release page: link, size, `sha256:<hex>`;
    /// plus a source-archive link without a digest.
    fn page_html(repo: &str, tag: &str, files: &[(&str, &[u8])], with_digests: bool) -> String {
        let mut html = String::from("<ul class=\"list-style-none\">");
        for (name, data) in files {
            let digest = if with_digests {
                format!(
                    "<span class=\"Truncate-text\">sha256:{}</span>",
                    sha256_hex(data)
                )
            } else {
                String::new()
            };
            html.push_str(&format!(
                "<li><a href=\"/{repo}/releases/download/{tag}/{name}\" rel=\"nofollow\" \
                 data-turbo=\"false\"><span class=\"Truncate-text text-bold\">{name}</span></a>\
                 <span>{} Bytes</span>{digest}</li>",
                data.len()
            ));
        }
        html.push_str(&format!(
            "<li><a href=\"/{repo}/archive/refs/tags/{tag}.zip\" rel=\"nofollow\">Source code (zip)</a></li></ul>"
        ));
        html
    }

    fn api_json(tag: &str, files: &[(&str, &[u8])]) -> String {
        let assets: Vec<Value> = files
            .iter()
            .map(|(name, data)| json!({ "name": name, "digest": format!("sha256:{}", sha256_hex(data)) }))
            .collect();
        json!({ "tag_name": tag, "assets": assets }).to_string()
    }

    impl FakeFetch {
        /// Serves `files` as assets of `repo`'s release `tag`, listed on the
        /// release page (with or without digests) and/or in the API answer.
        fn publish_release(
            &self,
            tool: Tool,
            tag: &str,
            files: &[(&str, &[u8])],
            page_digests: bool,
            api: bool,
        ) {
            *self.tag.borrow_mut() = tag.to_string();
            let repo = repo(tool).unwrap();
            for (name, data) in files {
                self.files
                    .borrow_mut()
                    .insert(download_url(tool, tag, name).unwrap(), data.to_vec());
            }
            self.sums.borrow_mut().insert(
                release_page_url(repo, tag),
                page_html(repo, tag, files, page_digests),
            );
            if api {
                self.sums
                    .borrow_mut()
                    .insert(release_api_url(repo), api_json(tag, files));
            }
        }

        /// Serves ffmpeg builds `files` under BtbN's rolling `latest` tag,
        /// with a `checksums.sha256` listing them all.
        fn publish_ffmpeg(&self, files: &[(&str, &[u8])]) {
            let mut sums = String::new();
            for (name, data) in files {
                self.files.borrow_mut().insert(
                    download_url(Tool::Ffmpeg, FFMPEG_TAG, name).unwrap(),
                    data.to_vec(),
                );
                sums.push_str(&format!("{}  {name}\n", sha256_hex(data)));
            }
            self.sums
                .borrow_mut()
                .insert(checksum_url(Tool::Ffmpeg, FFMPEG_TAG, "").unwrap(), sums);
        }
    }

    fn make_tar_xz(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar_bytes = Vec::new();
        {
            let mut builder = tar::Builder::new(&mut tar_bytes);
            for (name, data) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_size(data.len() as u64);
                header.set_mode(0o755);
                builder.append_data(&mut header, name, *data).unwrap();
            }
            builder.finish().unwrap();
        }
        let mut out = Vec::new();
        lzma_rs::xz_compress(&mut io::Cursor::new(tar_bytes), &mut out).unwrap();
        out
    }

    const LINUX_ARM: Platform = Platform {
        os: Os::Linux,
        arch: Arch::Aarch64,
    };

    #[test]
    fn provider_plugin_and_ffmpeg_have_assets_where_they_are_published() {
        let mac = Platform::from_consts("macos", "aarch64").unwrap();
        let win = Platform::from_consts("windows", "x86_64").unwrap();
        let win_arm = Platform::from_consts("windows", "aarch64").unwrap();

        assert_eq!(
            asset_for(Tool::PotProvider, LINUX).unwrap().file,
            "bgutil-pot-linux-x86_64"
        );
        assert_eq!(
            asset_for(Tool::PotProvider, mac).unwrap().file,
            "bgutil-pot-macos-aarch64"
        );
        assert_eq!(
            asset_for(Tool::PotProvider, win).unwrap().file,
            "bgutil-pot-windows-x86_64.exe"
        );
        assert!(asset_for(Tool::PotProvider, win_arm).is_none());
        let plugin = asset_for(Tool::PotPlugin, mac).unwrap();
        assert_eq!(plugin.file, "bgutil-ytdlp-pot-provider-rs.zip");
        assert_eq!(plugin.kind, AssetKind::File);

        assert!(supported(Tool::Ffmpeg, LINUX));
        assert!(supported(Tool::Ffmpeg, LINUX_ARM));
        assert!(supported(Tool::Ffmpeg, win));
        assert!(
            !supported(Tool::Ffmpeg, mac),
            "no ffmpeg build is published for macOS"
        );
        assert!(
            !supported(Tool::Ffprobe, LINUX),
            "ffprobe comes with ffmpeg"
        );
        assert!(supported(Tool::YtDlp, LINUX));
    }

    #[test]
    fn digests_are_read_from_a_release_page() {
        let html = page_html(
            "o/r",
            "v1",
            &[("tool-linux", b"aaa"), ("tool-mac", b"bbb")],
            true,
        );
        assert_eq!(
            parse_release_page(&html),
            vec![
                ("tool-linux".to_string(), sha256_hex(b"aaa")),
                ("tool-mac".to_string(), sha256_hex(b"bbb")),
            ]
        );
        // A file whose digest is missing does not borrow the next file's.
        let partial = format!(
            "{}{}",
            page_html("o/r", "v1", &[("first", b"1")], false),
            page_html("o/r", "v1", &[("second", b"2")], true)
        );
        assert_eq!(
            parse_release_page(&partial),
            vec![("second".to_string(), sha256_hex(b"2"))]
        );
        assert!(parse_release_page("<html>nothing here</html>").is_empty());
    }

    #[test]
    fn api_answers_are_parsed_and_errors_explained() {
        let (tag, list) = parse_release_api(&api_json("v2", &[("a", b"x"), ("b", b"y")])).unwrap();
        assert_eq!(tag, "v2");
        assert_eq!(digest_for(&list, "b").unwrap(), sha256_hex(b"y"));
        assert_eq!(digest_for(&list, "zzz"), None);

        let limited =
            r#"{"message":"API rate limit exceeded for 1.2.3.4.","documentation_url":"x"}"#;
        assert_eq!(
            parse_release_api(limited).unwrap_err(),
            "API rate limit exceeded for 1.2.3.4."
        );
        assert!(parse_release_api("not json").is_err());
        let no_digest =
            r#"{"tag_name":"v1","assets":[{"name":"a"},{"name":"b","digest":"md5:12"}]}"#;
        assert!(parse_release_api(no_digest).unwrap().1.is_empty());
    }

    #[test]
    fn the_newest_ffmpeg_release_branch_is_chosen() {
        let line = |name: &str| format!("{}  {name}\n", sha256_hex(name.as_bytes()));
        let mut sums = String::new();
        for name in [
            "ffmpeg-master-latest-linux64-gpl.tar.xz",
            "ffmpeg-n8.1-latest-linux64-gpl-8.1.tar.xz",
            "ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz",
            "ffmpeg-n9.10-latest-linux64-gpl-9.10.tar.xz",
            "ffmpeg-n9.2-latest-linux64-gpl-9.2.tar.xz",
            "ffmpeg-n9.1-latest-linuxarm64-gpl-9.1.tar.xz",
            "ffmpeg-master-latest-win64-gpl.zip",
            "ffmpeg-n8.1-latest-win64-gpl-8.1.zip",
            "ffmpeg-n9.1-latest-linux64-lgpl-9.1.tar.xz",
            "ffmpeg-n9.1-latest-linux64-gpl-shared-9.1.tar.xz",
        ] {
            sums.push_str(&line(name));
        }

        let (file, sha) = pick_ffmpeg_asset(&sums, LINUX).unwrap();
        assert_eq!(
            file, "ffmpeg-n9.10-latest-linux64-gpl-9.10.tar.xz",
            "9.10 is newer than 9.2"
        );
        assert_eq!(sha, sha256_hex(file.as_bytes()));
        assert_eq!(
            pick_ffmpeg_asset(&sums, LINUX_ARM).unwrap().0,
            "ffmpeg-n9.1-latest-linuxarm64-gpl-9.1.tar.xz"
        );
        let win = Platform::from_consts("windows", "x86_64").unwrap();
        assert_eq!(
            pick_ffmpeg_asset(&sums, win).unwrap().0,
            "ffmpeg-n8.1-latest-win64-gpl-8.1.zip"
        );
        let mac = Platform::from_consts("macos", "aarch64").unwrap();
        assert!(pick_ffmpeg_asset(&sums, mac).is_none());

        let only_master = line("ffmpeg-master-latest-linux64-gpl.tar.xz");
        assert_eq!(
            pick_ffmpeg_asset(&only_master, LINUX).unwrap().0,
            "ffmpeg-master-latest-linux64-gpl.tar.xz"
        );
        assert!(pick_ffmpeg_asset("", LINUX).is_none());
        assert!(
            pick_ffmpeg_asset("abc  ffmpeg-master-latest-linux64-gpl.tar.xz\n", LINUX).is_none()
        );
    }

    #[test]
    fn member_names_match_only_inside_a_bin_folder_or_at_the_root() {
        assert!(member_matches("deno", "deno"));
        assert!(member_matches("bin/ffmpeg", "ffmpeg"));
        assert!(member_matches(
            "ffmpeg-n9.1-linux64-gpl/bin/ffmpeg",
            "ffmpeg"
        ));
        assert!(member_matches(
            "ffmpeg-n9.1-win64-gpl\\bin\\ffmpeg.exe",
            "ffmpeg.exe"
        ));
        assert!(!member_matches("ffmpeg-n9.1/doc/ffmpeg", "ffmpeg"));
        assert!(!member_matches("../deno", "deno"));
        assert!(!member_matches("bin/ffmpeg-extra", "ffmpeg"));
        assert!(!member_matches("ffprobe", "ffmpeg"));
    }

    #[test]
    fn the_unpack_limit_is_enforced() {
        let mut writer = LimitedWriter {
            inner: Vec::new(),
            left: 10,
        };
        writer.write_all(b"12345").unwrap();
        writer.write_all(b"67890").unwrap();
        assert!(writer.write_all(b"x").is_err());
        assert_eq!(writer.inner, b"1234567890");
    }

    #[test]
    fn the_provider_is_installed_using_the_digest_on_the_release_page() {
        let fetch = FakeFetch::new("v0.8.1");
        fetch.publish_release(
            Tool::PotProvider,
            "v0.8.1",
            &[
                ("bgutil-pot-linux-x86_64", b"provider build"),
                ("bgutil-pot-linux-aarch64", b"other build"),
            ],
            true,
            false,
        );
        let dir = TempDir::new("provider");
        let outcome = run(
            &fetch,
            Tool::PotProvider,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap();
        assert!(matches!(outcome, Outcome::Installed { ref tag, .. } if tag == "v0.8.1"));
        assert_eq!(
            fs::read(dir.path().join("bgutil-pot")).unwrap(),
            b"provider build"
        );
        let info = installed_info(dir.path(), Tool::PotProvider).unwrap();
        assert_eq!(info.sha256, sha256_hex(b"provider build"));
        assert!(leftovers(dir.path()).is_empty());
    }

    #[test]
    fn the_api_is_used_when_the_page_shows_no_digest() {
        let fetch = FakeFetch::new("v0.8.1");
        fetch.publish_release(
            Tool::PotProvider,
            "v0.8.1",
            &[("bgutil-pot-linux-x86_64", b"provider build")],
            false,
            true,
        );
        let dir = TempDir::new("provider_api");
        let outcome = run(
            &fetch,
            Tool::PotProvider,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap();
        assert!(matches!(outcome, Outcome::Installed { .. }));
    }

    #[test]
    fn nothing_is_installed_without_a_published_digest() {
        let fetch = FakeFetch::new("v0.8.1");
        fetch.publish_release(
            Tool::PotProvider,
            "v0.8.1",
            &[("bgutil-pot-linux-x86_64", b"provider build")],
            false,
            false,
        );
        let dir = TempDir::new("provider_nodigest");
        let err = run(
            &fetch,
            Tool::PotProvider,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap_err();
        assert!(err.contains("No published SHA-256"), "{err}");
        assert_eq!(*fetch.downloads.borrow(), 0, "nothing was even downloaded");
        assert!(!dir.path().join("bgutil-pot").exists());
    }

    #[test]
    fn a_release_that_changed_midway_is_reported() {
        let fetch = FakeFetch::new("v0.8.1");
        fetch.publish_release(
            Tool::PotProvider,
            "v0.8.1",
            &[("bgutil-pot-linux-x86_64", b"build")],
            false,
            false,
        );
        // The API already reports a newer release than the page we read.
        fetch.sums.borrow_mut().insert(
            release_api_url(POT_REPO),
            api_json("v0.9.0", &[("bgutil-pot-linux-x86_64", b"newer")]),
        );
        let dir = TempDir::new("provider_race");
        let err = run(
            &fetch,
            Tool::PotProvider,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap_err();
        assert!(err.contains("try again"), "{err}");
    }

    #[test]
    fn the_plugin_zip_is_checked_and_stored_in_the_plugins_folder() {
        let good = make_zip(&[("yt_dlp_plugins/provider/getpot.py", b"print(1)")]);
        let fetch = FakeFetch::new("v0.8.1");
        fetch.publish_release(
            Tool::PotPlugin,
            "v0.8.1",
            &[("bgutil-ytdlp-pot-provider-rs.zip", &good)],
            true,
            false,
        );
        let dir = TempDir::new("plugin_ok");
        let verify = run_version_check(Tool::PotPlugin);
        let outcome = run(
            &fetch,
            Tool::PotPlugin,
            dir.path(),
            Mode::Setup { force: false },
            &verify,
        )
        .unwrap();
        assert!(matches!(outcome, Outcome::Installed { .. }));
        let stored = dir
            .path()
            .join("plugins")
            .join("bgutil-ytdlp-pot-provider-rs.zip");
        assert_eq!(fs::read(&stored).unwrap(), good);
        assert!(leftovers(&dir.path().join("plugins")).is_empty());

        // A zip without the plugin folder is refused.
        let bad = make_zip(&[("README.md", b"hello")]);
        let fetch = FakeFetch::new("v0.8.1");
        fetch.publish_release(
            Tool::PotPlugin,
            "v0.8.1",
            &[("bgutil-ytdlp-pot-provider-rs.zip", &bad)],
            true,
            false,
        );
        let dir = TempDir::new("plugin_bad");
        let err = run(
            &fetch,
            Tool::PotPlugin,
            dir.path(),
            Mode::Setup { force: false },
            &verify,
        )
        .unwrap_err();
        assert!(err.contains("yt_dlp_plugins"), "{err}");
        assert!(!dir
            .path()
            .join("plugins")
            .join("bgutil-ytdlp-pot-provider-rs.zip")
            .exists());
    }

    #[cfg(unix)]
    #[test]
    fn yt_dlp_is_only_told_about_the_provider_when_both_parts_exist() {
        let dir = TempDir::new("potargs");
        let dirs = dirs_at(dir.path());
        assert!(!pot_installed(&dirs));
        assert!(pot_args(&dirs).is_empty());

        write_exe(&dir.path().join("bgutil-pot"), b"x", true);
        assert!(pot_args(&dirs).is_empty(), "the plugin is missing");

        fs::create_dir_all(&dirs.plugins).unwrap();
        fs::write(
            dirs.plugins.join("bgutil-ytdlp-pot-provider-rs.zip"),
            b"zip",
        )
        .unwrap();
        assert!(pot_installed(&dirs));
        let args = pot_args(&dirs);
        assert_eq!(args[0], "--plugin-dirs");
        assert_eq!(args[1], dirs.plugins.to_string_lossy());
        assert_eq!(args[2], "--extractor-args");
        assert_eq!(
            args[3],
            format!(
                "youtubepot-bgutilcli:cli_path={}",
                dir.path().join("bgutil-pot").display()
            )
        );

        write_exe(&dir.path().join("bgutil-pot"), b"x", false);
        assert!(
            !pot_installed(&dirs),
            "a provider that cannot run does not count"
        );
    }

    #[test]
    fn ffmpeg_and_ffprobe_come_out_of_the_tar_xz_together() {
        let archive = make_tar_xz(&[
            ("ffmpeg-n9.1-linux64-gpl/LICENSE.txt", b"license"),
            ("ffmpeg-n9.1-linux64-gpl/bin/ffmpeg", b"ffmpeg program"),
            ("ffmpeg-n9.1-linux64-gpl/bin/ffprobe", b"ffprobe program"),
            ("ffmpeg-n9.1-linux64-gpl/bin/ffplay", b"ffplay program"),
        ]);
        let fetch = FakeFetch::new("latest");
        fetch.publish_ffmpeg(&[("ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz", &archive)]);
        let dir = TempDir::new("ffmpeg");

        let outcome = run(
            &fetch,
            Tool::Ffmpeg,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap();
        assert!(matches!(outcome, Outcome::Installed { ref tag, .. } if tag == "latest"));
        assert_eq!(
            fs::read(dir.path().join("ffmpeg")).unwrap(),
            b"ffmpeg program"
        );
        assert_eq!(
            fs::read(dir.path().join("ffprobe")).unwrap(),
            b"ffprobe program"
        );
        assert!(
            !dir.path().join("ffplay").exists(),
            "only what subtitleify uses is kept"
        );
        assert!(
            leftovers(dir.path()).is_empty(),
            "the temporary .tar is gone too"
        );

        // Same build: up to date. A rebuilt "latest" (same tag, new bytes): replaced.
        assert_eq!(
            run(&fetch, Tool::Ffmpeg, dir.path(), Mode::Update, &accept_all).unwrap(),
            Outcome::UpToDate {
                tag: "latest".into()
            }
        );
        let rebuilt = make_tar_xz(&[
            ("ffmpeg-n9.1-linux64-gpl/bin/ffmpeg", b"ffmpeg v2"),
            ("ffmpeg-n9.1-linux64-gpl/bin/ffprobe", b"ffprobe v2"),
        ]);
        fetch.publish_ffmpeg(&[("ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz", &rebuilt)]);
        let outcome = run(&fetch, Tool::Ffmpeg, dir.path(), Mode::Update, &accept_all).unwrap();
        assert!(matches!(outcome, Outcome::Installed { .. }));
        assert_eq!(fs::read(dir.path().join("ffmpeg")).unwrap(), b"ffmpeg v2");
        assert_eq!(fs::read(dir.path().join("ffprobe")).unwrap(), b"ffprobe v2");
    }

    #[test]
    fn an_archive_missing_ffprobe_installs_nothing() {
        let archive = make_tar_xz(&[("ffmpeg-n9.1-linux64-gpl/bin/ffmpeg", b"ffmpeg program")]);
        let fetch = FakeFetch::new("latest");
        fetch.publish_ffmpeg(&[("ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz", &archive)]);
        let dir = TempDir::new("ffmpeg_partial");
        let err = run(
            &fetch,
            Tool::Ffmpeg,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap_err();
        assert!(err.contains("does not contain"), "{err}");
        assert!(!dir.path().join("ffmpeg").exists());
        assert!(leftovers(dir.path()).is_empty());
    }

    #[test]
    fn a_corrupt_tar_xz_is_rejected() {
        let junk = b"this is definitely not xz data".to_vec();
        let fetch = FakeFetch::new("latest");
        fetch.publish_ffmpeg(&[("ffmpeg-n9.1-latest-linux64-gpl-9.1.tar.xz", &junk)]);
        let dir = TempDir::new("ffmpeg_junk");
        let err = run(
            &fetch,
            Tool::Ffmpeg,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
        )
        .unwrap_err();
        assert!(err.contains("not a valid .tar.xz"), "{err}");
        assert!(leftovers(dir.path()).is_empty());
    }

    #[test]
    fn the_windows_ffmpeg_zip_is_unpacked_by_member_name() {
        let win = Platform::from_consts("windows", "x86_64").unwrap();
        let archive = make_zip(&[
            (
                "ffmpeg-n9.1-win64-gpl/bin/ffmpeg.exe",
                b"ffmpeg.exe program",
            ),
            (
                "ffmpeg-n9.1-win64-gpl/bin/ffprobe.exe",
                b"ffprobe.exe program",
            ),
            (
                "ffmpeg-n9.1-win64-gpl/bin/ffplay.exe",
                b"ffplay.exe program",
            ),
        ]);
        let fetch = FakeFetch::new("latest");
        fetch.publish_ffmpeg(&[("ffmpeg-n9.1-latest-win64-gpl-9.1.zip", &archive)]);
        let dir = TempDir::new("ffmpeg_win");
        let outcome = install(
            &fetch,
            Tool::Ffmpeg,
            win,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
            &mut |_, _| {},
        )
        .unwrap();
        assert!(matches!(outcome, Outcome::Installed { .. }));
        assert_eq!(
            fs::read(dir.path().join("ffmpeg.exe")).unwrap(),
            b"ffmpeg.exe program"
        );
        assert!(dir.path().join("ffprobe.exe").exists());
        assert!(!dir.path().join("ffplay.exe").exists());
    }

    #[test]
    fn ffmpeg_has_no_download_where_none_is_published() {
        let mac = Platform::from_consts("macos", "aarch64").unwrap();
        let fetch = FakeFetch::new("latest");
        let dir = TempDir::new("ffmpeg_mac");
        let err = install(
            &fetch,
            Tool::Ffmpeg,
            mac,
            dir.path(),
            Mode::Setup { force: false },
            &accept_all,
            &mut |_, _| {},
        )
        .unwrap_err();
        assert!(err.contains("no download"), "{err}");
    }
}
