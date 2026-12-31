// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! `subtitleify download`: fetch the auto-generated captions of a video or a
//! playlist, rebuild them into clean sentences and save them as SRT files.

use console::style;
use indicatif::ProgressBar;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use super::{exit_code, fetch_playlist, require, start_session, validated_url};
use crate::cli::DownloadArgs;
use crate::core::files::{file_name_lossy, resolve_output_dir, unique_path, TempDir};
use crate::core::subtitles::{load_cues, render, FILE_EXTENSION};
use crate::core::tools::Tool;
use crate::core::youtube::{is_playlist_url, AutoLanguages, RetryNotice, YtDlp};
use crate::error::{Context, Error, Result};
use crate::ui;

/// File name stem used when a video's title cannot be fetched.
const FALLBACK_TITLE: &str = "subtitles";

/// Runs the command. The exit code is a failure when any requested subtitle
/// could not be saved.
pub fn run(args: &DownloadArgs, verbose: bool) -> Result<ExitCode> {
    require(Tool::YtDlp)?;
    require(Tool::Deno)?;
    let url = validated_url(&args.url)?;
    let requested = args.languages()?;
    let yt = start_session(args.browser, verbose)?;

    let download = Download {
        yt: &yt,
        requested: &requested,
        output_dir: args.output.as_deref(),
        verbose,
    };
    let (saved, total) = if is_playlist_url(url) {
        download.playlist(url)?
    } else {
        download.video(url)?
    };

    ui::print_summary(saved, total);
    Ok(exit_code(saved, total))
}

/// Everything one `download` run is set up with.
struct Download<'a> {
    yt: &'a YtDlp,
    /// The language codes asked for, in the order given.
    requested: &'a [String],
    /// `--output`; the Downloads folder when absent.
    output_dir: Option<&'a Path>,
    verbose: bool,
}

/// A video whose subtitles are being downloaded.
struct Video<'a> {
    url: &'a str,
    /// Cleaned for use in file names.
    title: &'a str,
}

/// How a run is presented: a single video prints the full path of each file
/// (there is no folder heading to refer to), a playlist only the file name.
#[derive(Debug, Clone, Copy)]
enum Layout {
    SingleVideo,
    Playlist,
}

impl Layout {
    /// What the spinner says while a subtitle is being fetched.
    fn fetching_detail(self, video: &Video) -> String {
        match self {
            Layout::SingleVideo => "Downloading…".to_string(),
            Layout::Playlist => style(video.title).dim().to_string(),
        }
    }

    fn shown_path(self, path: &Path) -> String {
        match self {
            Layout::SingleVideo => path.display().to_string(),
            Layout::Playlist => file_name_lossy(path),
        }
    }
}

impl Download<'_> {
    /// Downloads the requested languages of a single video. Returns
    /// `(saved, total)`.
    fn video(&self, url: &str) -> Result<(usize, usize)> {
        ui::blank();
        let chosen = self.select_languages(
            url,
            None,
            "No auto-generated subtitles found for this video.",
        )?;

        ui::blank();
        let title = self.fetch_title(url);
        ui::heading(&title);
        ui::blank();
        ui::rule();
        ui::blank();

        let folder = resolve_output_dir(self.output_dir)?;
        let video = Video { url, title: &title };
        let saved = self.download_all(&[video], &chosen, &folder, Layout::SingleVideo);

        ui::blank();
        Ok((saved, chosen.len()))
    }

    /// Downloads the requested languages of every video in a playlist into
    /// a new `<playlist title> subs` folder. Which languages exist is judged
    /// by the first video. Returns `(saved, total)`.
    fn playlist(&self, url: &str) -> Result<(usize, usize)> {
        ui::blank();
        let playlist = fetch_playlist(self.yt, url, self.verbose)?;
        let video_count = playlist.videos.len();
        ui::heading_with_note(&playlist.title, format!("({video_count} videos)"));
        ui::blank();

        let note = format!("(based on first of {video_count} videos)");
        let chosen = self.select_languages(
            &playlist.videos[0].url,
            Some(&note),
            "No auto-generated subtitles found on the first video.",
        )?;

        let folder = resolve_output_dir(self.output_dir)?.join(format!("{} subs", playlist.title));
        fs::create_dir_all(&folder)
            .with_context(|| format!("Could not create the folder {}", folder.display()))?;
        ui::blank();
        ui::heading(folder.display());
        ui::blank();
        ui::rule();
        ui::blank();

        let videos: Vec<Video> = playlist
            .videos
            .iter()
            .map(|video| Video {
                url: &video.url,
                title: &video.title,
            })
            .collect();
        let saved = self.download_all(&videos, &chosen, &folder, Layout::Playlist);

        ui::blank();
        Ok((saved, videos.len() * chosen.len()))
    }

    /// Asks YouTube which of the requested languages `probe_url` offers,
    /// reports that, and returns those that can be downloaded. Fails when
    /// there is nothing to download at all.
    fn select_languages(
        &self,
        probe_url: &str,
        note: Option<&str>,
        none_found: &str,
    ) -> Result<Vec<String>> {
        let spinner = ui::make_spinner("Fetching available subtitles…", self.verbose);
        let languages = self.yt.auto_languages(probe_url);
        spinner.finish_and_clear();
        let languages = languages?;

        if languages.is_empty() {
            return Err(Error::new(none_found));
        }
        ui::success(availability_summary(&languages, note));
        ui::blank();

        let (chosen, missing) = languages.partition(self.requested);
        for language in &missing {
            ui::warning(format!(
                "language '{}' not available — skipping.",
                style(language).cyan()
            ));
        }
        if chosen.is_empty() {
            return Err(Error::new("None of the requested languages are available."));
        }

        ui::success(style(chosen.join("  ·  ")).cyan());
        Ok(chosen)
    }

    /// The video's title for file names, falling back to a generic one.
    fn fetch_title(&self, url: &str) -> String {
        let spinner = ui::make_spinner("Fetching video title…", self.verbose);
        let title = self.yt.video_title(url);
        spinner.finish_and_clear();

        title.unwrap_or_else(|| {
            ui::warning(format!(
                "Could not fetch the video title — using '{FALLBACK_TITLE}'."
            ));
            FALLBACK_TITLE.to_string()
        })
    }

    /// Downloads every language in `chosen` for every video, one progress
    /// line each. A failure is reported and the run carries on. Returns how
    /// many subtitles were saved.
    fn download_all(
        &self,
        videos: &[Video],
        chosen: &[String],
        folder: &Path,
        layout: Layout,
    ) -> usize {
        let total = videos.len() * chosen.len();
        let mut position = 0;
        let mut saved = 0;

        for video in videos {
            for language in chosen {
                position += 1;
                let prefix = format!(
                    "{}  {}",
                    style(format!("[{position}/{total}]")).dim(),
                    style(language).cyan().bold()
                );

                let spinner = ui::make_spinner(
                    format!("{prefix}  {}", layout.fetching_detail(video)),
                    self.verbose,
                );
                let result = self.download_one(
                    video,
                    language,
                    folder,
                    &spinner,
                    &format!("{prefix}  Processing…"),
                );
                spinner.finish_and_clear();

                let language = style(language).cyan().bold();
                match result {
                    Ok(path) => {
                        saved += 1;
                        ui::success(format!(
                            "{language}  {}",
                            style(layout.shown_path(&path)).dim()
                        ));
                    }
                    Err(error) => ui::failure(format!("{language}  {error}")),
                }
            }
        }
        saved
    }

    /// Downloads, cleans and saves one language of one video. Returns the
    /// file written. `processing_label` replaces the spinner text once the
    /// download itself is done.
    fn download_one(
        &self,
        video: &Video,
        language: &str,
        folder: &Path,
        spinner: &ProgressBar,
        processing_label: &str,
    ) -> Result<PathBuf> {
        let workdir =
            TempDir::create("subtitleify").context("Could not create a temporary folder")?;
        let json3 = self.yt.download_json3_with_retry(
            video.url,
            language,
            workdir.path(),
            &mut |notice| spinner.suspend(|| ui::warning(retry_message(notice))),
        )?;

        spinner.set_message(processing_label.to_string());
        let cues = load_cues(&json3)?;

        let path = unique_path(&folder.join(subtitle_file_name(video.title, language)));
        fs::write(&path, render(&cues))
            .with_context(|| format!("Could not write {}", path.display()))?;
        Ok(path)
    }
}

// ── wording & file names ──────────────────────────────────────────────────────

fn retry_message(notice: RetryNotice) -> String {
    format!(
        "retry {}/{} — waiting {}s…",
        notice.attempt,
        notice.max_retries,
        notice.wait.as_secs()
    )
}

/// "12 languages available", with a dim `note` after it when there is one.
fn availability_summary(languages: &AutoLanguages, note: Option<&str>) -> String {
    let count = languages.codes().len();
    let mut summary = format!(
        "{} auto-generated language{} available",
        style(count).cyan().bold(),
        ui::plural_suffix(count)
    );

    if let Some(note) = note {
        let _ = write!(summary, "  {}", style(note).dim());
    }
    summary
}

/// `<title> - <language>.srt` — the shape `merge` parses.
fn subtitle_file_name(title: &str, language: &str) -> String {
    format!("{title} - {language}.{FILE_EXTENSION}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_carry_the_title_the_language_and_the_srt_extension() {
        assert_eq!(subtitle_file_name("Clip", "en"), "Clip - en.srt");
        assert_eq!(subtitle_file_name("Clip", "ar-orig"), "Clip - ar-orig.srt");
    }
}
