// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Where the tools live on this machine, and which copy gets used.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::Tool;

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

pub(super) fn is_executable(path: &Path) -> bool {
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
    let program = locate(tool).map_or_else(|| PathBuf::from(tool.file_name()), |found| found.path);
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
