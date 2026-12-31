// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The subcommands: one module each, plus the helpers they share.
//!
//! A command turns parsed arguments into calls to `core`, prints progress as
//! it goes and reports how the run ended. It never exits the process itself:
//! a command that cannot continue returns an [`Error`], and one that ran but
//! did not fully succeed (some files failed) returns a failure
//! [`ExitCode`] after printing its own summary. `main` is the only place
//! that decides what the process exits with.

mod doctor;
mod download;
mod languages;
mod merge;
mod setup;
mod tool_display;

use console::style;
use std::process::ExitCode;

use crate::cli::{BrowserArg, Commands};
use crate::core::tools::{self, Tool};
use crate::core::youtube::{self, po_token, Browser, Playlist, YtDlp};
use crate::error::{Context, Error, Result};
use crate::ui;

/// Runs `command`. `verbose` shows the raw output of yt-dlp and ffmpeg.
pub fn run(command: Commands, verbose: bool) -> Result<ExitCode> {
    match command {
        Commands::Setup(args) => setup::run_setup(&args),
        Commands::Doctor => doctor::run(),
        Commands::Update => setup::run_update(),
        Commands::Languages(args) => languages::run(&args, verbose),
        Commands::Download(args) => download::run(&args, verbose),
        Commands::Merge { mode } => merge::run(mode, verbose),
    }
}

// ── shared helpers ────────────────────────────────────────────────────────────

/// Fails with a pointer to `subtitleify setup` unless `tool` can be found.
fn require(tool: Tool) -> Result<()> {
    if tools::locate(tool).is_some() {
        return Ok(());
    }

    Err(Error::new(match tool {
        Tool::Ffmpeg => "ffmpeg not found — `merge` needs it. Run `subtitleify setup` to \
                         install it, or install it with your package manager."
            .to_string(),
        other => format!(
            "{} not found — run `subtitleify setup` to install it (or see the README).",
            other.name()
        ),
    }))
}

/// `url` trimmed, if it looks like a YouTube address.
fn validated_url(url: &str) -> Result<&str> {
    let url = url.trim();
    if youtube::is_valid_youtube_url(url) {
        Ok(url)
    } else {
        Err(Error::new(format!(
            "Not a valid YouTube URL: {}",
            style(url).dim()
        )))
    }
}

/// Picks the browser whose cookies yt-dlp will use — `requested`, or the first
/// installed one — announces it, and warns up front about a missing PO Token
/// provider (some videos need one; better to say so now than after a
/// confusing "no subtitles" result).
fn start_session(requested: Option<BrowserArg>, verbose: bool) -> Result<YtDlp> {
    let browser = match requested {
        Some(arg) => Browser::from(arg),
        None => Browser::detect()
            .context("No supported browser found. Use --browser to specify one.")?,
    };
    ui::success(format!("browser  {}", style(browser).cyan().bold()));

    if !po_token::provider_available() {
        ui::warning(
            "No PO Token provider — run `subtitleify setup` (or see README Troubleshooting)",
        );
    }
    Ok(YtDlp::new(browser, verbose))
}

/// Fetches a playlist behind a spinner. An empty playlist is an error.
fn fetch_playlist(yt: &YtDlp, url: &str, verbose: bool) -> Result<Playlist> {
    let spinner = ui::make_spinner("Fetching playlist info…", verbose);
    let playlist = yt.playlist(url);
    spinner.finish_and_clear();

    let playlist = playlist?;
    if playlist.videos.is_empty() {
        return Err(Error::new("Playlist is empty."));
    }
    Ok(playlist)
}

/// Success if everything was saved, failure otherwise.
fn exit_code(saved: usize, total: usize) -> ExitCode {
    if saved == total {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_trimmed_and_checked() {
        assert_eq!(
            validated_url("  https://youtu.be/abc  ").unwrap(),
            "https://youtu.be/abc"
        );
        let error = validated_url("https://example.com/video").unwrap_err();
        assert!(error.to_string().contains("Not a valid YouTube URL"));
    }

    #[test]
    fn a_run_succeeds_only_when_everything_was_saved() {
        assert_eq!(exit_code(3, 3), ExitCode::SUCCESS);
        assert_eq!(exit_code(2, 3), ExitCode::FAILURE);
        assert_eq!(exit_code(0, 1), ExitCode::FAILURE);
    }
}
