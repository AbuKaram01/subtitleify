// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Pairing video files with subtitle files and embedding the subtitles into
//! the videos with `ffmpeg`.

mod ffmpeg;
mod matcher;
mod naming;

use std::path::PathBuf;

pub use ffmpeg::{merge_job, merge_single};
pub use matcher::match_videos_to_subs;

/// How a video was paired with its subtitles, from most to least reliable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchStage {
    /// The YouTube video ID in the file name matched.
    Id,
    /// The title matched, ignoring punctuation and case.
    Title,
    /// Neither did; videos and subtitles were paired by alphabetical position.
    Position,
}

impl MatchStage {
    /// Short label for progress output.
    pub fn label(self) -> &'static str {
        match self {
            MatchStage::Id => "id",
            MatchStage::Title => "title",
            MatchStage::Position => "pos",
        }
    }
}

/// A single subtitle file paired with its language code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubEntry {
    pub path: PathBuf,
    /// Language code as parsed from the file name (`"ar"`, `"zh-Hans"`), not
    /// yet converted to an ISO code.
    pub lang: String,
}

/// A video file matched with its subtitles, ready to be merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeJob {
    pub video_path: PathBuf,
    pub subs: Vec<SubEntry>,
    /// Cleaned file name (no extension) the merged output is saved as.
    pub output_name: String,
    pub stage: MatchStage,
}

/// The outcome of pairing a folder of videos with a folder of subtitles.
#[derive(Debug, Default)]
pub struct Matches {
    pub jobs: Vec<MergeJob>,
    /// Videos no subtitles could be found for.
    pub unmatched: Vec<PathBuf>,
}
