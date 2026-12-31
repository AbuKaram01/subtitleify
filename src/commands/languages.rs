// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! `subtitleify languages`: which auto-generated caption languages a video offers.

use console::style;
use std::process::ExitCode;

use super::{fetch_playlist, require, start_session, validated_url};
use crate::cli::LanguagesArgs;
use crate::core::language::display_name;
use crate::core::tools::Tool;
use crate::core::youtube::{is_playlist_url, AutoLanguages, Playlist, YtDlp};
use crate::error::Result;
use crate::ui;

/// Shows every auto-generated caption language available for `--url`,
/// without downloading anything — meant for finding out what to pass to
/// `download --lang`.
///
/// A playlist URL (or a video URL that also carries a `list=` parameter) is
/// never probed as-is: yt-dlp's `-j` on a playlist prints one JSON object per
/// video, and a single video is all this command can read. By default every
/// video of the playlist is checked and only the languages common to all of
/// them are reported (see [`list_common_languages`]); `--first-video` checks
/// just the first video, which is much quicker for a long playlist.
pub fn run(args: &LanguagesArgs, verbose: bool) -> Result<ExitCode> {
    require(Tool::YtDlp)?;
    require(Tool::Deno)?;
    let url = validated_url(&args.url)?;
    let yt = start_session(args.browser, verbose)?;

    if !is_playlist_url(url) {
        list_languages_of_video(&yt, url, verbose)?;
    } else if args.first_video {
        list_languages_of_first_video(&yt, url, verbose)?;
    } else {
        list_common_languages(&yt, url, verbose)?;
    }
    Ok(ExitCode::SUCCESS)
}

/// The languages of one video.
fn list_languages_of_video(yt: &YtDlp, url: &str, verbose: bool) -> Result<()> {
    ui::blank();
    let languages = fetch_languages(yt, url, verbose)?;

    print_language_group(languages.codes(), "none available", None);
    ui::blank();
    Ok(())
}

/// `--first-video`: the languages of the playlist's first video only.
fn list_languages_of_first_video(yt: &YtDlp, url: &str, verbose: bool) -> Result<()> {
    ui::blank();
    let playlist = fetch_playlist(yt, url, verbose)?;
    let total = playlist.videos.len();

    ui::heading_with_note(&playlist.title, format!("({total} videos)"));
    println!(
        "  {}",
        style(format!("(based on first of {total} videos)")).dim()
    );

    list_languages_of_video(yt, &playlist.videos[0].url, verbose)
}

/// The default for a playlist: checks every video (one `yt-dlp -j` call
/// each, covering both subtitle types at once) and reports, per type, only
/// the languages common to every video.
///
/// A video whose languages could not be read (private, deleted, a transient
/// failure, …) is left out of the intersection entirely rather than counted
/// as having none, so one broken video does not silently empty the whole
/// result. How many were left out is shown with the result.
fn list_common_languages(yt: &YtDlp, url: &str, verbose: bool) -> Result<()> {
    ui::blank();
    let playlist = fetch_playlist(yt, url, verbose)?;
    let total = playlist.videos.len();
    ui::heading_with_note(&playlist.title, format!("({total} videos)"));
    ui::blank();

    let (common, checked) = intersect_across_videos(yt, &playlist, verbose);

    let scope = (checked > 0).then(|| scope_note(checked, total));
    let empty_reason = if checked == 0 {
        "no videos were reachable"
    } else {
        "none common to every video checked"
    };
    let common = common.unwrap_or_default();

    print_language_group(common.codes(), empty_reason, scope.as_deref());
    ui::blank();
    Ok(())
}

/// The languages every reachable video of `playlist` offers, and how many
/// videos that covers. `None` when no video could be read.
fn intersect_across_videos(
    yt: &YtDlp,
    playlist: &Playlist,
    verbose: bool,
) -> (Option<AutoLanguages>, usize) {
    let total = playlist.videos.len();
    let mut common: Option<AutoLanguages> = None;
    let mut checked = 0;

    for (position, video) in playlist.videos.iter().enumerate() {
        let spinner = ui::make_spinner(
            format!(
                "[{}/{total}]  Checking  {}",
                position + 1,
                style(&video.title).dim()
            ),
            verbose,
        );
        let languages = yt.auto_languages(&video.url);
        spinner.finish_and_clear();

        match languages {
            Ok(languages) => {
                checked += 1;
                common = Some(match common {
                    Some(so_far) => so_far.intersection(&languages),
                    None => languages,
                });
            }
            Err(error) => ui::warning(format!("skipped {} — {error}", style(&video.title).dim())),
        }
    }
    (common, checked)
}

/// "common to all 12 videos", or how many were reachable if some were not.
fn scope_note(checked: usize, total: usize) -> String {
    if checked == total {
        format!("common to all {total} videos")
    } else {
        format!(
            "common to {checked}/{total} — {} unreachable",
            total - checked
        )
    }
}

fn fetch_languages(yt: &YtDlp, url: &str, verbose: bool) -> Result<AutoLanguages> {
    let spinner = ui::make_spinner("Fetching available languages…", verbose);
    let languages = yt.auto_languages(url);
    spinner.finish_and_clear();
    languages
}

/// Prints the auto-generated languages as one `code  Display Name` line per
/// language, or `empty_reason` if there are none. `scope` (dim, in
/// parentheses) qualifies what the list covers.
fn print_language_group(languages: &[String], empty_reason: &str, scope: Option<&str>) {
    const LABEL: &str = "Auto-generated";

    ui::blank();
    if languages.is_empty() {
        println!(
            "  {}  {LABEL}  {}",
            style("✗").red().bold(),
            style(empty_reason).dim()
        );
        return;
    }

    let count = languages.len();
    let scope = scope.map_or_else(String::new, |scope| {
        format!("  {}", style(format!("({scope})")).dim())
    });
    println!(
        "  {}  {LABEL}  {} language{}{scope}",
        style("✓").green().bold(),
        style(count).cyan().bold(),
        ui::plural_suffix(count)
    );
    ui::blank();

    // Pad the *plain* code first, then style it: padding a string that already
    // holds ANSI colour codes would count the invisible bytes towards the width.
    let code_width = languages.iter().map(String::len).max().unwrap_or(0);
    for language in languages {
        print_language_line(language, code_width);
    }
}

/// One `code  Display Name` line, or just the bare code when the name is not
/// known (avoids a pointless "code   code" repeat).
fn print_language_line(code: &str, code_width: usize) {
    let name = display_name(code);
    if name == code {
        println!("     {}", style(code).cyan());
    } else {
        println!(
            "     {}  {}",
            style(format!("{code:<code_width$}")).cyan(),
            style(name).dim()
        );
    }
}
