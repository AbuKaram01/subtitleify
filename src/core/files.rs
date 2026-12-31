// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Filesystem helpers: safe file names, collision-free paths, the default
//! output folder and scratch space.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use std::{env, fs, io};

use crate::error::{Context, Result};

/// Characters no mainstream filesystem accepts in a file name.
const FORBIDDEN_IN_FILENAMES: &[char] = &['\\', '/', '*', '?', ':', '"', '<', '>', '|'];

/// Name used when nothing usable is left of a requested file name.
const FALLBACK_FILENAME: &str = "untitled";

/// Removes filesystem-unsafe characters from `name` for use as a file name.
/// Falls back to `"untitled"` if nothing usable remains.
pub fn clean_filename(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .filter(|c| !FORBIDDEN_IN_FILENAMES.contains(c))
        .collect();
    let cleaned = cleaned.trim();

    if cleaned.is_empty() {
        FALLBACK_FILENAME.to_string()
    } else {
        cleaned.to_string()
    }
}

/// Returns `path` unchanged if nothing exists there yet. Otherwise inserts
/// ` (1)`, ` (2)`, … before the extension until a free name is found, so
/// downloads and merges never silently overwrite an existing file.
pub fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let extension = path.extension().and_then(|e| e.to_str());

    (1u32..)
        .map(|n| match extension {
            Some(ext) => parent.join(format!("{stem} ({n}).{ext}")),
            None => parent.join(format!("{stem} ({n})")),
        })
        .find(|candidate| !candidate.exists())
        .expect("an unbounded counter always reaches a free name")
}

/// The last component of `path` for display, or the whole path if it has no
/// file name (a lossy conversion for names that are not valid UTF-8).
pub fn file_name_lossy(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// The operating system's Downloads folder, falling back to `~/Downloads`
/// and finally to the current folder.
pub fn downloads_dir() -> PathBuf {
    dirs::download_dir().unwrap_or_else(|| {
        env::var_os("HOME").map_or_else(
            || PathBuf::from("."),
            |home| PathBuf::from(home).join("Downloads"),
        )
    })
}

/// The folder results should be written to: `custom` (created if needed) or
/// the default Downloads folder.
pub fn resolve_output_dir(custom: Option<&Path>) -> Result<PathBuf> {
    match custom {
        Some(dir) => {
            fs::create_dir_all(dir)
                .with_context(|| format!("Could not create the folder {}", dir.display()))?;
            Ok(dir.to_path_buf())
        }
        None => Ok(downloads_dir()),
    }
}

/// A scratch folder that is deleted, with everything in it, when dropped —
/// on success and on every error path alike.
#[derive(Debug)]
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// Creates a new, empty folder under the system temp folder whose name
    /// starts with `prefix`.
    pub fn create(prefix: &str) -> io::Result<Self> {
        static COUNTER: AtomicU32 = AtomicU32::new(0);

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let unique = format!(
            "{prefix}-{}-{nanos:x}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );

        let path = env::temp_dir().join(unique);
        fs::create_dir_all(&path)?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_filename_strips_unsafe_characters() {
        assert_eq!(clean_filename("a/b\\c:d*e?f\"g<h>i|j"), "abcdefghij");
    }

    #[test]
    fn clean_filename_falls_back_when_empty() {
        assert_eq!(clean_filename("???"), "untitled");
        assert_eq!(clean_filename("   "), "untitled");
    }

    #[test]
    fn unique_path_increments_on_collision() {
        let dir = TempDir::create("subtitleify-test").unwrap();
        let target = dir.path().join("clip.srt");
        fs::write(&target, b"first").unwrap();
        fs::write(dir.path().join("clip (1).srt"), b"second").unwrap();

        assert_eq!(unique_path(&target), dir.path().join("clip (2).srt"));
    }

    #[test]
    fn a_temp_dir_removes_itself_with_its_contents() {
        let path = {
            let dir = TempDir::create("subtitleify-test").unwrap();
            fs::write(dir.path().join("file.txt"), b"x").unwrap();
            dir.path().to_path_buf()
        };
        assert!(!path.exists());
    }
}
