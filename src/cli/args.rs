// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The arguments of every subcommand.
//!
//! This file only defines *what* can be typed on the command line and turns
//! it into the domain types the commands work with — it never prints, exits
//! or touches the network or filesystem. `///` doc comments on the fields
//! double as the `--help` text clap generates, so they are written for users.

use clap::{Args, Subcommand, ValueEnum};
use std::path::PathBuf;

use crate::core::youtube::Browser;
use crate::error::{Error, Result};

// ── values with a fixed set of choices ────────────────────────────────────────

/// A browser to read cookies from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum BrowserArg {
    Firefox,
    Chrome,
    Brave,
    Edge,
    Chromium,
    Opera,
    Vivaldi,
}

impl From<BrowserArg> for Browser {
    fn from(arg: BrowserArg) -> Self {
        match arg {
            BrowserArg::Firefox => Browser::Firefox,
            BrowserArg::Chrome => Browser::Chrome,
            BrowserArg::Brave => Browser::Brave,
            BrowserArg::Edge => Browser::Edge,
            BrowserArg::Chromium => Browser::Chromium,
            BrowserArg::Opera => Browser::Opera,
            BrowserArg::Vivaldi => Browser::Vivaldi,
        }
    }
}

// ── tool management ───────────────────────────────────────────────────────────

/// Flags for `subtitleify setup`.
#[derive(Debug, Args)]
pub struct SetupArgs {
    /// Download and install the latest versions again, even if already installed
    #[arg(long)]
    pub force: bool,
    /// Do not install ffmpeg and ffprobe (about 350 MB; only `merge` needs them)
    #[arg(long)]
    pub no_ffmpeg: bool,
}

// ── languages & download ──────────────────────────────────────────────────────

/// Flags for `subtitleify languages`.
#[derive(Debug, Args)]
pub struct LanguagesArgs {
    /// YouTube video or playlist URL
    #[arg(long, value_name = "URL")]
    pub url: String,

    /// Check only the first video of a playlist (default: every video)
    #[arg(long)]
    pub first_video: bool,

    /// Browser for cookies (auto-detected if omitted)
    #[arg(short, long, value_name = "BROWSER")]
    pub browser: Option<BrowserArg>,
}

/// Flags for `subtitleify download`.
#[derive(Debug, Args)]
pub struct DownloadArgs {
    /// YouTube video or playlist URL
    #[arg(long, value_name = "URL")]
    pub url: String,

    /// Languages to download, comma-separated (e.g. en,ar)
    #[arg(
        short,
        long,
        value_name = "LANGS",
        value_delimiter = ',',
        required = true
    )]
    pub lang: Vec<String>,

    /// Output folder (default: Downloads)
    #[arg(short = 'o', long, value_name = "PATH")]
    pub output: Option<PathBuf>,

    /// Browser for cookies (auto-detected if omitted)
    #[arg(short, long, value_name = "BROWSER")]
    pub browser: Option<BrowserArg>,
}

impl DownloadArgs {
    /// The languages asked for: trimmed, without empty entries or repeats,
    /// in the order given.
    pub fn languages(&self) -> Result<Vec<String>> {
        let mut languages: Vec<String> = Vec::new();
        for language in self.lang.iter().map(|language| language.trim()) {
            if !language.is_empty() && !languages.iter().any(|known| known == language) {
                languages.push(language.to_string());
            }
        }

        if languages.is_empty() {
            return Err(Error::new(
                "--lang needs at least one language code, e.g. --lang en,ar",
            ));
        }
        Ok(languages)
    }
}

// ── merge ─────────────────────────────────────────────────────────────────────

/// The two ways `subtitleify merge` can be invoked.
#[derive(Debug, Subcommand)]
pub enum MergeCommand {
    /// Merge a folder of videos with a folder of subtitles
    Folder(FolderMergeArgs),
    /// Merge one video with one or more subtitle files
    Single(SingleMergeArgs),
}

/// Flags for `subtitleify merge folder`.
#[derive(Debug, Args)]
pub struct FolderMergeArgs {
    /// Videos folder path
    #[arg(long, value_name = "PATH")]
    pub videos_dir: PathBuf,

    /// Subtitles folder path
    #[arg(long, value_name = "PATH")]
    pub subs_dir: PathBuf,

    /// Output folder (default: alongside videos)
    #[arg(short = 'o', long, value_name = "PATH")]
    pub output: Option<PathBuf>,
}

/// Flags for `subtitleify merge single`.
#[derive(Debug, Args)]
pub struct SingleMergeArgs {
    /// Video file path
    #[arg(long, value_name = "PATH")]
    pub video: PathBuf,

    /// Subtitle file, repeatable
    #[arg(long = "sub", value_name = "PATH", required = true)]
    pub sub: Vec<PathBuf>,

    /// Output folder (default: alongside video)
    #[arg(short = 'o', long, value_name = "PATH")]
    pub output: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(lang: &[&str]) -> DownloadArgs {
        DownloadArgs {
            url: "https://youtu.be/x".to_string(),
            lang: lang.iter().map(|language| language.to_string()).collect(),
            output: None,
            browser: None,
        }
    }

    #[test]
    fn spaces_empty_entries_and_repeats_are_ignored() {
        assert_eq!(
            args(&[" en ", "", "ar", "en", " "]).languages().unwrap(),
            ["en", "ar"]
        );
    }

    #[test]
    fn at_least_one_language_is_needed() {
        assert!(args(&[]).languages().is_err());
        assert!(args(&[" ", ""]).languages().is_err());
    }
}
