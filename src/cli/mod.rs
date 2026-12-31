// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The command line: what can be typed, and nothing else.
//!
//! [`Cli`] and [`Commands`] are the `clap` definition of the whole program;
//! the arguments of each subcommand live in [`args`], and [`help`] draws the
//! grouped command list of `--help`. Nothing here prints (apart from what
//! clap itself prints for `--help` and usage errors), touches the network or
//! the filesystem, or knows what the commands do — that is `commands`' job.
//! `///` doc comments on the definitions double as the `--help` text, so
//! they are written for users.

mod args;
mod help;

pub use args::{
    BrowserArg, DownloadArgs, FolderMergeArgs, LanguagesArgs, MergeCommand, SetupArgs,
    SingleMergeArgs,
};

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};

/// The whole command line. A subcommand is required — there is no bare
/// `subtitleify` invocation — so clap prints usage on its own without one.
#[derive(Parser)]
#[command(
    name = "subtitleify",
    version,
    about = "Download & clean YouTube subtitles",
    long_about = "\
Every subcommand is driven entirely by flags — no interactive prompts.\n\n\
  Install tools   : subtitleify setup\n\
  Check the setup : subtitleify doctor\n\
  Update tools    : subtitleify update\n\n\
  List languages  : subtitleify languages --url <URL>\n\
  Download        : subtitleify download --url <URL> --lang <LANGS>\n\
  Merge folder    : subtitleify merge folder --videos-dir <PATH> --subs-dir <PATH>\n\
  Merge single    : subtitleify merge single --video <PATH> --sub <PATH> [--sub <PATH> ...]"
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,

    /// Show yt-dlp/ffmpeg's raw output instead of hiding it
    #[arg(short, long, global = true)]
    pub verbose: bool,
}

impl Cli {
    /// Parses the process arguments like [`Parser::parse`], but with the
    /// grouped command list in `--help` (see [`help`]). Prints usage or help
    /// and exits when the invocation is incomplete or asks for it.
    pub fn parse_args() -> Cli {
        let mut matches = help::with_grouped_commands(Cli::command()).get_matches();
        Cli::from_arg_matches_mut(&mut matches).unwrap_or_else(|error| error.exit())
    }
}

/// Everything subtitleify can do. The order here is the order `--help` lists
/// the commands in (see [`help`], which also draws the group separators).
#[derive(Subcommand)]
pub enum Commands {
    /// Install everything subtitleify needs (yt-dlp, Deno, PO Token provider, ffmpeg) into its own folder
    Setup(SetupArgs),
    /// Check that everything subtitleify needs is installed and working
    Doctor,
    /// Update the tools installed by `setup` to their latest versions
    Update,

    /// List available subtitle languages for a URL
    Languages(LanguagesArgs),
    /// Download subtitles from a video or playlist
    Download(DownloadArgs),
    /// Merge subtitles into videos using ffmpeg
    Merge {
        #[command(subcommand)]
        mode: MergeCommand,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    fn parse(argv: &[&str]) -> Result<Cli, clap::Error> {
        let mut full = vec!["subtitleify"];
        full.extend_from_slice(argv);
        Cli::try_parse_from(full)
    }

    const VIDEO_URL: &str = "https://www.youtube.com/watch?v=abc";
    const PLAYLIST_URL: &str = "https://www.youtube.com/playlist?list=PL123";

    // ── tool management ──

    // ── `languages` ──

    fn languages_args(extra: &[&str]) -> Result<LanguagesArgs, clap::Error> {
        let mut argv = vec!["languages", "--url", PLAYLIST_URL];
        argv.extend_from_slice(extra);
        match parse(&argv)?.command {
            Commands::Languages(args) => Ok(args),
            _ => panic!("expected the `languages` command"),
        }
    }

    #[test]
    fn languages_checks_every_video_by_default() {
        assert!(!languages_args(&[]).unwrap().first_video);
    }

    #[test]
    fn first_video_restricts_the_check_to_one_video() {
        assert!(languages_args(&["--first-video"]).unwrap().first_video);
    }

    // ── `download` ──

    fn download_args(extra: &[&str]) -> Result<DownloadArgs, clap::Error> {
        let mut argv = vec!["download"];
        argv.extend_from_slice(extra);
        match parse(&argv)?.command {
            Commands::Download(args) => Ok(args),
            _ => panic!("expected the `download` command"),
        }
    }

    #[test]
    fn download_with_all_required_flags_parses() {
        let args =
            download_args(&["--url", VIDEO_URL, "--lang", "en,ar", "-b", "firefox"]).unwrap();

        assert_eq!(args.url, VIDEO_URL);
        assert_eq!(args.lang, ["en", "ar"]);
        assert_eq!(args.browser, Some(BrowserArg::Firefox));
        assert_eq!(args.languages().unwrap(), ["en", "ar"]);
    }

    #[test]
    fn download_reports_every_missing_required_flag() {
        let error = download_args(&[]).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);

        let message = error.to_string();
        for flag in ["--url", "--lang"] {
            assert!(message.contains(flag), "{flag} missing from: {message}");
        }
    }

    // ── `merge` ──

    #[test]
    fn merge_single_needs_at_least_one_subtitle() {
        assert!(parse(&["merge", "single", "--video", "a.mp4"]).is_err());
    }

    #[test]
    fn merge_folder_needs_both_folders() {
        assert!(parse(&["merge", "folder", "--videos-dir", "v"]).is_err());
        assert!(parse(&["merge", "folder", "--videos-dir", "v", "--subs-dir", "s"]).is_ok());
    }
}
