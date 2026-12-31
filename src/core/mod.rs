// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The domain logic. Nothing in here prints, asks questions or exits the
//! process: every fallible operation reports failure through a `Result`, and
//! the `commands` layer decides what that failure means for the run.
//!
//! - [`subtitles`]: parsing YouTube's json3 captions into clean cues and
//!   writing them as SRT.
//! - [`youtube`]: asking `yt-dlp` what a video offers and downloading it.
//! - [`merge`]: pairing videos with subtitle files and embedding them with
//!   `ffmpeg`.
//! - [`tools`]: locating, installing and updating the external programs;
//!   [`net`] is the HTTPS client the installer downloads with.
//! - [`files`] and [`language`]: small shared helpers.

pub mod files;
pub mod language;
pub mod merge;
pub mod net;
pub mod subtitles;
pub mod tools;
pub mod youtube;
