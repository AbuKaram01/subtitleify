// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Unpacking the executables out of downloaded archives.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use super::install::TempFile;
use super::{MAX_BYTES, MAX_UNPACKED_BYTES};
use crate::error::{Error, Result};

/// Whether an archive entry named `entry` is the executable called `member`:
/// the exact name (Deno's zip), or `…/bin/<member>` (ffmpeg's archives, whose
/// top folder is named after the version). Entries are only ever *matched*
/// by name — output paths never come from an archive, so a malicious archive
/// cannot write anywhere else.
pub(super) fn member_matches(entry: &str, member: &str) -> bool {
    let entry = entry.replace('\\', "/");
    entry == member
        || entry == format!("bin/{member}")
        || entry.ends_with(&format!("/bin/{member}"))
}

/// Unpacks each of `members` from a zip into the matching path of `dests`.
pub(super) fn extract_zip_members(
    zip_path: &Path,
    members: &[&str],
    dests: &[&Path],
) -> Result<()> {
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
        let name = entry
            .name()
            .map_err(|e| format!("Bad entry name in the zip: {e}"))?
            .into_owned();
        let Some(slot) = members
            .iter()
            .enumerate()
            .position(|(i, m)| !found[i] && member_matches(&name, m))
        else {
            continue;
        };
        if entry.size() > MAX_BYTES {
            return Err(Error::new(format!(
                "The archive entry {name:?} is too large"
            )));
        }
        let mut out = File::create(dests[slot])
            .map_err(|e| format!("Could not create {}: {e}", members[slot]))?;
        io::copy(&mut (&mut entry).take(MAX_BYTES), &mut out)
            .map_err(|e| format!("Could not unpack {}: {e}", members[slot]))?;
        out.flush().map_err(|e| e.to_string())?;
        found[slot] = true;
    }
    match found.iter().position(|f| !f) {
        Some(missing) => Err(Error::new(format!(
            "The archive does not contain {:?}",
            members[missing]
        ))),
        None => Ok(()),
    }
}

/// A writer that stops (with an error) once more than `left` bytes arrive.
pub(super) struct LimitedWriter<W: Write> {
    pub(super) inner: W,
    pub(super) left: u64,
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
pub(super) fn extract_tar_xz_members(
    archive_path: &Path,
    members: &[&str],
    dests: &[&Path],
) -> Result<()> {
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
            return Err(Error::new(format!(
                "The archive entry {name:?} is too large"
            )));
        }
        let mut out = File::create(dests[slot])
            .map_err(|e| format!("Could not create {}: {e}", members[slot]))?;
        io::copy(&mut (&mut entry).take(MAX_BYTES), &mut out)
            .map_err(|e| format!("Could not unpack {}: {e}", members[slot]))?;
        out.flush().map_err(|e| e.to_string())?;
        found[slot] = true;
    }
    match found.iter().position(|f| !f) {
        Some(missing) => Err(Error::new(format!(
            "The archive does not contain {:?}",
            members[missing]
        ))),
        None => Ok(()),
    }
}
