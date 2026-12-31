// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The `yt-dlp` command-line client: video titles, playlists, available
//! subtitle languages and the subtitle download itself.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf, MAIN_SEPARATOR};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use super::{AutoLanguages, Browser};
use crate::core::files::clean_filename;
use crate::core::tools::{self, Tool};
use crate::error::{Context, Error, Result};

/// How often a failed subtitle download is retried: YouTube and yt-dlp
/// failures are often transient.
const MAX_DOWNLOAD_RETRIES: u32 = 3;

/// Seconds yt-dlp waits between its own requests when fetching a title, and
/// when downloading subtitles. Being gentle avoids YouTube's rate limiting.
const TITLE_SLEEP_SECONDS: &str = "2";
const DOWNLOAD_SLEEP_SECONDS: &str = "3";

/// Title used for playlists and videos that do not report one.
const FALLBACK_PLAYLIST_TITLE: &str = "playlist";
const FALLBACK_VIDEO_TITLE: &str = "video";

/// A video entry inside a playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistVideo {
    pub url: String,
    /// The title, already cleaned for use in a file name.
    pub title: String,
}

/// A YouTube playlist with its title and videos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    /// The title, already cleaned for use in a folder name.
    pub title: String,
    pub videos: Vec<PlaylistVideo>,
}

/// Passed to the `on_retry` callback of [`YtDlp::download_json3_with_retry`]
/// just before it waits and tries again.
#[derive(Debug, Clone, Copy)]
pub struct RetryNotice {
    /// The retry about to happen, counting from 1.
    pub attempt: u32,
    pub max_retries: u32,
    /// How long the next attempt is delayed.
    pub wait: Duration,
}

/// A `yt-dlp` that authenticates with the cookies of one browser.
pub struct YtDlp {
    browser: Browser,
    verbose: bool,
}

impl YtDlp {
    /// In `verbose` mode yt-dlp's own output reaches the terminal instead of
    /// being hidden.
    pub fn new(browser: Browser, verbose: bool) -> Self {
        Self { browser, verbose }
    }

    /// The video's title, cleaned for use in a file name, or `None` if it
    /// could not be fetched.
    pub fn video_title(&self, url: &str) -> Option<String> {
        let output = self
            .command(
                &["--get-title", "--sleep-requests", TITLE_SLEEP_SECONDS],
                url,
            )
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        Some(clean_filename(
            String::from_utf8_lossy(&output.stdout).trim(),
        ))
    }

    /// The playlist's title and videos. Entries without a URL or ID are
    /// skipped instead of failing the whole playlist.
    pub fn playlist(&self, url: &str) -> Result<Playlist> {
        let output = self
            .command(&["--flat-playlist", "-J"], url)
            .output()
            .context("Could not run yt-dlp")?;
        if !output.status.success() {
            return Err(Error::new("yt-dlp failed to fetch playlist info"));
        }

        let json: Value = serde_json::from_slice(&output.stdout)
            .context("Could not read yt-dlp's playlist info")?;
        Ok(parse_playlist(&json))
    }

    /// The auto-generated caption languages `url` (a single video) offers.
    ///
    /// An error means the video's availability could not be determined at
    /// all (it is private or deleted, yt-dlp failed, …) — which is different
    /// from a reachable video that simply has no auto-generated captions.
    pub fn auto_languages(&self, url: &str) -> Result<AutoLanguages> {
        let output = self
            .command(&["-j", "--ignore-errors"], url)
            .output()
            .context("Could not run yt-dlp")?;
        if output.stdout.is_empty() {
            return Err(Error::new("yt-dlp returned no output"));
        }

        let info: Value =
            serde_json::from_slice(&output.stdout).context("Could not read yt-dlp's video info")?;
        Ok(AutoLanguages::from_video_info(&info))
    }

    /// Downloads one auto-generated language as json3 into `workdir` and returns the path of
    /// the file, retrying with exponential back-off (2 s, 4 s, 8 s) when it
    /// fails. `on_retry` is told about each retry before the wait. Returns
    /// the last error if every attempt fails.
    pub fn download_json3_with_retry(
        &self,
        url: &str,
        language: &str,
        workdir: &Path,
        on_retry: &mut dyn FnMut(RetryNotice),
    ) -> Result<PathBuf> {
        let mut attempt = 0;
        loop {
            match self.download_json3(url, language, workdir) {
                Ok(path) => return Ok(path),
                Err(error) if attempt >= MAX_DOWNLOAD_RETRIES => return Err(error),
                Err(_) => {
                    attempt += 1;
                    let wait = Duration::from_secs(2u64.pow(attempt));
                    on_retry(RetryNotice {
                        attempt,
                        max_retries: MAX_DOWNLOAD_RETRIES,
                        wait,
                    });
                    thread::sleep(wait);
                }
            }
        }
    }

    /// One attempt at downloading `language` as json3 into `workdir`.
    fn download_json3(&self, url: &str, language: &str, workdir: &Path) -> Result<PathBuf> {
        // yt-dlp fills in `%(ext)s` itself; a literal `%` in the folder must be doubled.
        let folder = workdir.to_string_lossy().replace('%', "%%");
        let output_template = format!("{folder}{MAIN_SEPARATOR}subtitles.%(ext)s");

        let mut args = vec!["--skip-download"];
        // `--no-warnings` would silence exactly the messages `--verbose`
        // exists to surface (a missing PO Token, for example).
        if !self.verbose {
            args.push("--no-warnings");
        }
        args.extend([
            "--write-auto-subs",
            "--sub-langs",
            language,
            "--sub-format",
            "json3",
            "-o",
            &output_template,
            "--sleep-requests",
            DOWNLOAD_SLEEP_SECONDS,
            "--extractor-retries",
            "5",
            "--retry-sleep",
            "exp=1:30",
        ]);

        let mut command = self.command(&args, url);
        if !self.verbose {
            command.stdout(Stdio::null());
        }
        let status = command.status().context("Could not run yt-dlp")?;
        if !status.success() {
            return Err(Error::new("yt-dlp exited with a non-zero status"));
        }

        find_json3(workdir)
    }

    /// A yt-dlp command with the managed PO Token provider (if installed),
    /// `args`, the browser cookies and finally `url`.
    fn command(&self, args: &[&str], url: &str) -> Command {
        let mut command = tools::command(Tool::YtDlp);
        if let Some(dirs) = tools::managed_dirs() {
            command.args(tools::pot_args(&dirs));
        }
        command.args(args);
        if self.verbose {
            command.arg("-v");
        }
        command.args(["--cookies-from-browser", self.browser.name()]);
        // `--` ends the options, so `url` can never be read as a yt-dlp flag.
        command.arg("--").arg(url);

        // Hidden by default — subtitleify has its own progress and error
        // output. Leaving stderr unset would still capture it silently when
        // the command runs via `output()`, so inheriting must be explicit.
        command.stderr(if self.verbose {
            Stdio::inherit()
        } else {
            Stdio::null()
        });
        command
    }
}

/// The `.json3` file yt-dlp wrote into `dir`.
fn find_json3(dir: &Path) -> Result<PathBuf> {
    fs::read_dir(dir)
        .with_context(|| format!("Could not read {}", dir.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .find(|path| path.extension().is_some_and(|ext| ext == "json3"))
        .context("No json3 file was downloaded.")
}

fn parse_playlist(json: &Value) -> Playlist {
    let title = clean_filename(
        json.get("title")
            .and_then(Value::as_str)
            .unwrap_or(FALLBACK_PLAYLIST_TITLE),
    );
    let videos = json
        .get("entries")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(parse_playlist_entry)
        .collect();

    Playlist { title, videos }
}

fn parse_playlist_entry(entry: &Value) -> Option<PlaylistVideo> {
    let raw_url = entry
        .get("webpage_url")
        .or_else(|| entry.get("url"))
        .and_then(Value::as_str)?;
    // Flat playlists may list bare video IDs instead of URLs.
    let url = if raw_url.starts_with("http") {
        raw_url.to_string()
    } else {
        format!("https://www.youtube.com/watch?v={raw_url}")
    };
    let title = clean_filename(
        entry
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or(FALLBACK_VIDEO_TITLE),
    );

    Some(PlaylistVideo { url, title })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::files::TempDir;
    use serde_json::json;

    #[test]
    fn a_playlist_keeps_its_title_and_every_usable_entry() {
        let json = json!({
            "title": "My: Playlist?",
            "entries": [
                {"webpage_url": "https://www.youtube.com/watch?v=aaa", "title": "One"},
                {"url": "bbb", "title": "Tw/o"},
                {"url": "https://youtu.be/ccc"},
                {"title": "No address at all"},
            ],
        });

        let playlist = parse_playlist(&json);

        assert_eq!(playlist.title, "My Playlist");
        assert_eq!(
            playlist.videos,
            [
                PlaylistVideo {
                    url: "https://www.youtube.com/watch?v=aaa".into(),
                    title: "One".into()
                },
                PlaylistVideo {
                    url: "https://www.youtube.com/watch?v=bbb".into(),
                    title: "Two".into()
                },
                PlaylistVideo {
                    url: "https://youtu.be/ccc".into(),
                    title: "video".into()
                },
            ]
        );
    }

    #[test]
    fn the_downloaded_json3_file_is_found_among_other_files() {
        let dir = TempDir::create("subtitleify-ytdlp-test").unwrap();
        assert!(find_json3(dir.path()).is_err());

        fs::write(dir.path().join("notes.txt"), b"x").unwrap();
        let expected = dir.path().join("subtitles.en.json3");
        fs::write(&expected, b"{}").unwrap();

        assert_eq!(find_json3(dir.path()).unwrap(), expected);
    }
}
