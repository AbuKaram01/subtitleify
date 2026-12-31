// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Embedding subtitle files into a video with `ffmpeg`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use super::naming::{parse_sub_name, parse_video_name};
use super::{MergeJob, SubEntry};
use crate::core::files::{clean_filename, file_name_lossy, unique_path};
use crate::core::language::{display_name, iso_code};
use crate::core::tools::{self, Tool};
use crate::error::{Context, Error, Result};

/// Embeds all subtitle tracks of `job` into a new MKV in `output_dir`.
/// Returns the path written, which differs from the natural name when a file
/// with that name already exists.
pub fn merge_job(job: &MergeJob, output_dir: &Path, verbose: bool) -> Result<PathBuf> {
    let output = unique_path(&output_dir.join(format!("{}.mkv", job.output_name)));
    embed_subtitles(&job.video_path, &job.subs, &output, verbose)?;
    Ok(output)
}

/// Embeds one or more subtitle files into a single video.
///
/// The merged file goes to `output_dir`, or next to the source video when
/// that is `None`. Returns the path written, which differs from the natural
/// name when it would overwrite the source file (the input is already an MKV)
/// or an existing output.
pub fn merge_single(
    video_path: &Path,
    sub_paths: &[PathBuf],
    output_dir: Option<&Path>,
    verbose: bool,
) -> Result<PathBuf> {
    let video_name = file_name_lossy(video_path);
    let output_name = clean_filename(&parse_video_name(&video_name).title);
    let output_dir = output_dir
        .or_else(|| video_path.parent())
        .unwrap_or_else(|| Path::new("."));

    let mut output = output_dir.join(format!("{output_name}.mkv"));
    if output == video_path {
        // ffmpeg must never read and write the same file.
        output = output_dir.join(format!("{output_name}_merged.mkv"));
    }
    let output = unique_path(&output);

    let subs: Vec<SubEntry> = sub_paths
        .iter()
        .map(|path| SubEntry {
            path: path.clone(),
            lang: parse_sub_name(&file_name_lossy(path)).language,
        })
        .collect();

    embed_subtitles(video_path, &subs, &output, verbose)?;
    Ok(output)
}

/// Runs ffmpeg to copy `video` and add `subs` as subtitle tracks, writing
/// `output`. In `verbose` mode ffmpeg's own output is shown, which helps when
/// a merge fails for a reason our message does not capture.
fn embed_subtitles(video: &Path, subs: &[SubEntry], output: &Path, verbose: bool) -> Result<()> {
    let arguments = ffmpeg_arguments(video, subs, count_subtitle_streams(video), output);

    let mut command = tools::command(Tool::Ffmpeg);
    command.args(arguments);
    if !verbose {
        command.stdout(Stdio::null()).stderr(Stdio::null());
    }

    let status = command.status().context("Could not run ffmpeg")?;
    if status.success() {
        Ok(())
    } else {
        Err(Error::new(format!(
            "ffmpeg failed for: {}",
            file_name_lossy(video)
        )))
    }
}

/// The ffmpeg arguments that copy every stream of `video`, add each of
/// `subs` as an SRT track tagged with its language, and write `output`.
///
/// Track metadata is indexed after the `existing_subtitle_streams` the video
/// already has, so those tracks keep their own metadata.
fn ffmpeg_arguments(
    video: &Path,
    subs: &[SubEntry],
    existing_subtitle_streams: usize,
    output: &Path,
) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = vec!["-y".into(), "-i".into(), video.into()];

    for sub in subs {
        arguments.extend(["-i".into(), sub.path.clone().into()]);
    }

    // Input 0 is the video; the subtitle inputs follow.
    arguments.extend(["-map".into(), "0".into()]);
    for input in 1..=subs.len() {
        arguments.extend(["-map".into(), input.to_string().into()]);
    }

    arguments.extend(["-c", "copy", "-c:s", "srt"].map(OsString::from));

    for (position, sub) in subs.iter().enumerate() {
        let track = existing_subtitle_streams + position;
        for metadata in [
            format!("language={}", iso_code(&sub.lang)),
            format!("title={}", display_name(&sub.lang)),
        ] {
            arguments.extend([format!("-metadata:s:s:{track}").into(), metadata.into()]);
        }
    }

    arguments.push(output.into());
    arguments
}

/// The number of subtitle streams already in `video`, or 0 if ffprobe is
/// unavailable or fails.
fn count_subtitle_streams(video: &Path) -> usize {
    let output = tools::command(Tool::Ffprobe)
        .args([
            "-v",
            "quiet",
            "-select_streams",
            "s",
            "-show_entries",
            "stream=index",
            "-of",
            "csv=p=0",
        ])
        .arg(video)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();

    output.map_or(0, |output| {
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .count()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, lang: &str) -> SubEntry {
        SubEntry {
            path: PathBuf::from(path),
            lang: lang.to_string(),
        }
    }

    fn strings(arguments: Vec<OsString>) -> Vec<String> {
        arguments
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn every_subtitle_becomes_an_input_a_map_and_tagged_metadata() {
        let arguments = ffmpeg_arguments(
            Path::new("in.mp4"),
            &[
                entry("a - ar.srt", "ar"),
                entry("a - en-orig.srt", "en-orig"),
            ],
            0,
            Path::new("out.mkv"),
        );

        assert_eq!(
            strings(arguments),
            [
                "-y",
                "-i",
                "in.mp4",
                "-i",
                "a - ar.srt",
                "-i",
                "a - en-orig.srt",
                "-map",
                "0",
                "-map",
                "1",
                "-map",
                "2",
                "-c",
                "copy",
                "-c:s",
                "srt",
                "-metadata:s:s:0",
                "language=ara",
                "-metadata:s:s:0",
                "title=Arabic",
                "-metadata:s:s:1",
                "language=eng",
                "-metadata:s:s:1",
                "title=English",
                "out.mkv",
            ]
        );
    }

    #[test]
    fn existing_subtitle_tracks_keep_their_metadata() {
        let arguments = strings(ffmpeg_arguments(
            Path::new("in.mkv"),
            &[entry("s.srt", "fr")],
            2,
            Path::new("out.mkv"),
        ));

        assert!(arguments.contains(&"-metadata:s:s:2".to_string()));
        assert!(!arguments.contains(&"-metadata:s:s:0".to_string()));
    }
}
