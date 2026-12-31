// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Installing and updating the managed tools.

use std::fs::{self, File};
use std::path::{Path, PathBuf};

use super::archive::{extract_tar_xz_members, extract_zip_members};
use super::assets::{download_url, AssetKind};
use super::checksum::sha256_file;
use super::locate::{version_of, Dirs};
use super::record::{installed_info, read_record, write_record, Installed};
use super::release::{resolve_latest, Fetch};
use super::{Platform, Tool};
use crate::error::{Context, Error, Result};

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
pub(super) struct TempFile(pub(super) PathBuf);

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
    verify: &dyn Fn(&Path) -> Result<String>,
    progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Outcome> {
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
        return Err(Error::new(format!(
            "Checksum mismatch for {} (expected {}, got {actual}) — the download was discarded.",
            release.asset.file, release.sha256
        )));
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
            extract_zip_members(&downloaded.0, members, &dests)?;
        }
        AssetKind::TarXz(members) => {
            let dests: Vec<&Path> = staged.iter().map(|t| t.0.as_path()).collect();
            extract_tar_xz_members(&downloaded.0, members, &dests)?;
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

pub(super) fn make_executable(path: &Path) -> Result<()> {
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
pub(super) fn replace_file(from: &Path, to: &Path) -> Result<()> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let _ = fs::remove_file(to);
    fs::rename(from, to).with_context(|| format!("Could not put {} in place", to.display()))
}

/// Checks that `path` is a yt-dlp plugin zip: it has the `yt_dlp_plugins/`
/// folder yt-dlp looks for.
pub(super) fn check_plugin_zip(path: &Path) -> Result<String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let archive = zip::ZipArchive::new(file).map_err(|e| format!("not a valid zip: {e}"))?;
    if archive
        .file_names()
        .any(|n| n.is_ok_and(|n| n.starts_with("yt_dlp_plugins/")))
    {
        Ok("plugin".to_string())
    } else {
        Err(Error::new("it has no yt_dlp_plugins folder"))
    }
}

/// The real `verify` step for [`install`]: runs the staged program with its
/// version flag and returns the first line it prints (the plugin zip is
/// checked for the folder yt-dlp needs instead).
pub fn run_version_check(tool: Tool) -> impl Fn(&Path) -> Result<String> {
    move |path| {
        if tool == Tool::PotPlugin {
            return check_plugin_zip(path);
        }
        version_of(tool, path)
            .ok_or_else(|| Error::new(format!("`{} {}` failed", tool.name(), tool.version_arg())))
    }
}
