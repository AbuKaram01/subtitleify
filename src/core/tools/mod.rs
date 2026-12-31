// SPDX-License-Identifier: MIT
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

mod archive;
mod assets;
mod checksum;
mod install;
mod locate;
mod platform;
mod record;
mod release;
mod tool;

pub use assets::supported;
pub use install::{install, run_version_check, Mode, Outcome};
pub use locate::{
    command, is_on_path, locate, managed_dirs, managed_root, pot_args, pot_installed, version_of,
    Dirs, Source,
};
pub use platform::{Arch, Os, Platform};
pub use record::installed_info;
pub use release::Fetch;
pub use tool::Tool;

/// Largest file `setup` will download, and largest single file it will
/// unpack (the biggest real ones are Deno, ~100 MB, and ffmpeg, ~175 MB).
pub const MAX_BYTES: u64 = 400 * 1024 * 1024;

/// Largest amount a `.tar.xz` may unpack to (the ffmpeg archive is ~520 MB).
const MAX_UNPACKED_BYTES: u64 = 1536 * 1024 * 1024;

#[cfg(test)]
mod tests;
