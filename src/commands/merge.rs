// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! `subtitleify merge`: embed subtitle files into videos with ffmpeg, either
//! a whole folder at once (`folder`) or one file (`single`).

use console::{style, StyledObject};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use super::{exit_code, require};
use crate::cli::{FolderMergeArgs, MergeCommand, SingleMergeArgs};
use crate::core::files::file_name_lossy;
use crate::core::merge::{match_videos_to_subs, merge_job, merge_single, MatchStage};
use crate::core::tools::Tool;
use crate::error::{Context, Error, Result};
use crate::ui;

/// Runs the command. The exit code is a failure when any merge failed.
pub fn run(mode: MergeCommand, verbose: bool) -> Result<ExitCode> {
    require(Tool::Ffmpeg)?;

    match mode {
        MergeCommand::Folder(args) => merge_folder(&args, verbose),
        MergeCommand::Single(args) => merge_single_file(&args, verbose),
    }
}

// ── folder mode ───────────────────────────────────────────────────────────────

fn merge_folder(args: &FolderMergeArgs, verbose: bool) -> Result<ExitCode> {
    if !args.videos_dir.is_dir() {
        return Err(Error::new("Videos folder not found."));
    }
    if !args.subs_dir.is_dir() {
        return Err(Error::new("Subtitles folder not found."));
    }

    ui::blank();
    let spinner = ui::make_spinner("Matching videos with subtitles…", verbose);
    let matches = match_videos_to_subs(&args.videos_dir, &args.subs_dir);
    spinner.finish_and_clear();
    let matches = matches?;

    if matches.jobs.is_empty() {
        return Err(Error::new("No matches found."));
    }

    let job_count = matches.jobs.len();
    ui::success(format!(
        "{} video{} matched",
        style(job_count).cyan().bold(),
        ui::plural_suffix(job_count)
    ));
    for video in &matches.unmatched {
        ui::warning(format!(
            "no subtitles for: {}",
            style(file_name_lossy(video)).dim()
        ));
    }
    let by_position = matches
        .jobs
        .iter()
        .filter(|job| job.stage == MatchStage::Position)
        .count();
    if by_position > 0 {
        ui::warning(format!(
            "{by_position} video{} matched by position — verify manually",
            ui::plural_suffix(by_position)
        ));
    }

    let output_dir = args
        .output
        .clone()
        .unwrap_or_else(|| default_output_dir(&args.videos_dir));
    fs::create_dir_all(&output_dir)
        .with_context(|| format!("Could not create the folder {}", output_dir.display()))?;

    ui::blank();
    ui::heading(output_dir.display());
    ui::blank();
    ui::rule();
    ui::blank();

    let mut saved = 0;
    for (position, job) in matches.jobs.iter().enumerate() {
        let stage = stage_label(job.stage);
        let spinner = ui::make_spinner(
            format!(
                "[{}/{job_count}]  {stage}  {}",
                position + 1,
                style(&job.output_name).dim()
            ),
            verbose,
        );
        let result = merge_job(job, &output_dir, verbose);
        spinner.finish_and_clear();

        match result {
            Ok(path) => {
                saved += 1;
                ui::success(format!(
                    "[{stage}]  {}",
                    style(file_name_lossy(&path)).dim()
                ));
            }
            Err(error) => ui::failure(format!(
                "{}  {}",
                style(&job.output_name).dim(),
                style(error).red()
            )),
        }
    }

    ui::blank();
    ui::print_summary(saved, job_count);
    Ok(exit_code(saved, job_count))
}

/// Where merged files go by default: a `<videos folder> merged` folder next
/// to the videos folder.
fn default_output_dir(videos_dir: &Path) -> PathBuf {
    let parent = videos_dir.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!("{} merged", file_name_lossy(videos_dir)))
}

/// The match stage, padded and coloured: green for the reliable ID match,
/// yellow for the position guess that deserves a second look.
fn stage_label(stage: MatchStage) -> StyledObject<String> {
    let label = format!("{:<5}", stage.label());
    match stage {
        MatchStage::Id => style(label).green(),
        MatchStage::Title => style(label).cyan(),
        MatchStage::Position => style(label).yellow(),
    }
}

// ── single mode ───────────────────────────────────────────────────────────────

fn merge_single_file(args: &SingleMergeArgs, verbose: bool) -> Result<ExitCode> {
    if !args.video.is_file() {
        return Err(Error::new(format!(
            "Video file not found: {}",
            args.video.display()
        )));
    }
    if let Some(missing) = args.sub.iter().find(|sub| !sub.is_file()) {
        return Err(Error::new(format!(
            "Subtitle file not found: {}",
            missing.display()
        )));
    }
    if let Some(dir) = &args.output {
        fs::create_dir_all(dir)
            .with_context(|| format!("Could not create the folder {}", dir.display()))?;
    }

    ui::blank();
    ui::heading(file_name_lossy(&args.video));
    ui::rule();
    ui::blank();

    let spinner = ui::make_spinner("Merging…", verbose);
    let result = merge_single(&args.video, &args.sub, args.output.as_deref(), verbose);
    spinner.finish_and_clear();

    let output = result?;
    ui::success(style(output.display()).dim());
    ui::blank();
    ui::print_summary(1, 1);
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merged_files_default_to_a_sibling_of_the_videos_folder() {
        assert_eq!(
            default_output_dir(Path::new("/media/lectures")),
            PathBuf::from("/media/lectures merged")
        );
        assert_eq!(
            default_output_dir(Path::new("lectures")),
            PathBuf::from("lectures merged")
        );
    }
}
