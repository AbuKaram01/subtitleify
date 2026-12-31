// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Pairing every video in a folder with its subtitle files.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::naming::{extract_id, normalize_title, parse_sub_name, parse_video_name, VideoName};
use super::{MatchStage, Matches, MergeJob, SubEntry};
use crate::core::files::clean_filename;
use crate::error::{Context, Result};

const VIDEO_EXTENSIONS: &[&str] = &["mp4", "webm", "mkv", "avi", "mov"];
const SUBTITLE_EXTENSIONS: &[&str] = &["srt"];

/// All the subtitle files that belong to one video (one per language).
struct SubtitleGroup {
    entries: Vec<SubEntry>,
    normalized_title: String,
    embedded_id: Option<String>,
}

/// Matches every video file in `videos_dir` with its subtitle(s) in
/// `subs_dir`.
///
/// Matching runs in three stages, most reliable first:
/// 1. the YouTube ID in the file name ([`MatchStage::Id`]);
/// 2. the normalized title ([`MatchStage::Title`]);
/// 3. alphabetical position among whatever is left ([`MatchStage::Position`]).
pub fn match_videos_to_subs(videos_dir: &Path, subs_dir: &Path) -> Result<Matches> {
    let videos = list_files(videos_dir, VIDEO_EXTENSIONS)?;
    let subtitle_files = list_files(subs_dir, SUBTITLE_EXTENSIONS)?;

    let groups = group_subtitles(&subtitle_files);
    let index = GroupIndex::new(&groups);

    let mut jobs = Vec::new();
    let mut used_groups = HashSet::new();
    let mut unresolved = Vec::new();

    for video_path in videos {
        let Some(file_name) = video_path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let name = parse_video_name(file_name);
        let output_name = clean_filename(&name.title);

        match index.find(&name) {
            Some((group, stage)) => {
                used_groups.insert(group);
                jobs.push(job(video_path, &groups[group], output_name, stage));
            }
            None => unresolved.push((video_path, output_name)),
        }
    }

    let (positional, unmatched) = match_by_position(unresolved, &groups, &used_groups);
    jobs.extend(positional);
    jobs.sort_by(|a, b| a.video_path.cmp(&b.video_path));

    Ok(Matches { jobs, unmatched })
}

fn job(
    video_path: PathBuf,
    group: &SubtitleGroup,
    output_name: String,
    stage: MatchStage,
) -> MergeJob {
    MergeJob {
        video_path,
        subs: group.entries.clone(),
        output_name,
        stage,
    }
}

/// Lists the files directly inside `dir` whose extension (case-insensitively)
/// is one of `extensions`, sorted for a deterministic order.
fn list_files(dir: &Path, extensions: &[&str]) -> Result<Vec<PathBuf>> {
    let entries =
        fs::read_dir(dir).with_context(|| format!("Cannot read the folder {}", dir.display()))?;

    let mut files: Vec<PathBuf> = entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file() && has_extension(path, extensions))
        .collect();
    files.sort();
    Ok(files)
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extensions.contains(&extension.to_lowercase().as_str()))
}

/// Groups subtitle files that share a base title (one video, many
/// languages). The groups come back sorted by title, which keeps the
/// positional fallback stable.
fn group_subtitles(subtitle_files: &[PathBuf]) -> Vec<SubtitleGroup> {
    let mut by_title: HashMap<String, SubtitleGroup> = HashMap::new();

    for path in subtitle_files {
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let name = parse_sub_name(file_name);
        let normalized_title = normalize_title(&name.title);

        by_title
            .entry(normalized_title.clone())
            .or_insert_with(|| SubtitleGroup {
                entries: Vec::new(),
                normalized_title,
                embedded_id: extract_id(&name.title),
            })
            .entries
            .push(SubEntry {
                path: path.clone(),
                lang: name.language,
            });
    }

    let mut groups: Vec<SubtitleGroup> = by_title.into_values().collect();
    groups.sort_by(|a, b| a.normalized_title.cmp(&b.normalized_title));
    groups
}

/// Lookup tables from a video's ID or title to its subtitle group.
struct GroupIndex<'a> {
    by_id: HashMap<&'a str, usize>,
    by_title: HashMap<&'a str, usize>,
}

impl<'a> GroupIndex<'a> {
    fn new(groups: &'a [SubtitleGroup]) -> Self {
        let by_id = groups
            .iter()
            .enumerate()
            .filter_map(|(i, group)| group.embedded_id.as_deref().map(|id| (id, i)))
            .collect();
        let by_title = groups
            .iter()
            .enumerate()
            .map(|(i, group)| (group.normalized_title.as_str(), i))
            .collect();
        Self { by_id, by_title }
    }

    /// The group for `video` and the stage that found it: by ID first, then
    /// by title.
    fn find(&self, video: &VideoName) -> Option<(usize, MatchStage)> {
        if let Some(&group) = video.id.as_deref().and_then(|id| self.by_id.get(id)) {
            return Some((group, MatchStage::Id));
        }
        self.by_title
            .get(normalize_title(&video.title).as_str())
            .map(|&group| (group, MatchStage::Title))
    }
}

/// Last resort: pairs the videos nothing else matched with the groups nothing
/// else used, in order. Videos left over once the groups run out are
/// returned as unmatched.
fn match_by_position(
    unresolved: Vec<(PathBuf, String)>,
    groups: &[SubtitleGroup],
    used_groups: &HashSet<usize>,
) -> (Vec<MergeJob>, Vec<PathBuf>) {
    let mut free_groups = (0..groups.len()).filter(|i| !used_groups.contains(i));

    let mut jobs = Vec::new();
    let mut unmatched = Vec::new();
    for (video_path, output_name) in unresolved {
        match free_groups.next() {
            Some(group) => jobs.push(job(
                video_path,
                &groups[group],
                output_name,
                MatchStage::Position,
            )),
            None => unmatched.push(video_path),
        }
    }
    (jobs, unmatched)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::files::TempDir;

    struct Folders {
        _root: TempDir,
        videos: PathBuf,
        subs: PathBuf,
    }

    fn folders(videos: &[&str], subs: &[&str]) -> Folders {
        let root = TempDir::create("subtitleify-matcher-test").unwrap();
        let videos_dir = root.path().join("videos");
        let subs_dir = root.path().join("subs");
        fs::create_dir_all(&videos_dir).unwrap();
        fs::create_dir_all(&subs_dir).unwrap();
        for name in videos {
            fs::write(videos_dir.join(name), b"video").unwrap();
        }
        for name in subs {
            fs::write(subs_dir.join(name), b"1\n").unwrap();
        }
        Folders {
            videos: videos_dir,
            subs: subs_dir,
            _root: root,
        }
    }

    fn file_names(paths: &[PathBuf]) -> Vec<String> {
        paths
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_youtube_id_wins_even_when_the_titles_differ() {
        let f = folders(
            &["Renamed [abc123XYZ_-].mp4"],
            &["Original [abc123XYZ_-] - en.srt"],
        );

        let matches = match_videos_to_subs(&f.videos, &f.subs).unwrap();

        assert_eq!(matches.jobs.len(), 1);
        assert_eq!(matches.jobs[0].stage, MatchStage::Id);
        assert_eq!(matches.jobs[0].output_name, "Renamed");
        assert!(matches.unmatched.is_empty());
    }

    #[test]
    fn titles_match_ignoring_punctuation_and_case() {
        let f = folders(
            &["Hello, World!.mp4"],
            &["hello world - ar.srt", "hello world - en.srt"],
        );

        let matches = match_videos_to_subs(&f.videos, &f.subs).unwrap();

        assert_eq!(matches.jobs.len(), 1);
        assert_eq!(matches.jobs[0].stage, MatchStage::Title);
        let langs: Vec<&str> = matches.jobs[0]
            .subs
            .iter()
            .map(|s| s.lang.as_str())
            .collect();
        assert_eq!(langs, ["ar", "en"]);
    }

    #[test]
    fn leftovers_are_paired_by_alphabetical_position() {
        let f = folders(
            &["b video.mp4", "a video.mp4", "c video.mp4"],
            &["first - en.srt", "second - en.srt"],
        );

        let matches = match_videos_to_subs(&f.videos, &f.subs).unwrap();

        assert!(matches.jobs.iter().all(|j| j.stage == MatchStage::Position));
        assert_eq!(file_names(&matches.unmatched), ["c video.mp4"]);
        assert_eq!(
            file_names(
                &matches
                    .jobs
                    .iter()
                    .map(|j| j.video_path.clone())
                    .collect::<Vec<_>>()
            ),
            ["a video.mp4", "b video.mp4"]
        );
        assert_eq!(
            file_names(&[matches.jobs[0].subs[0].path.clone()]),
            ["first - en.srt"]
        );
    }

    #[test]
    fn other_files_and_extension_case_are_handled() {
        let f = folders(&["Clip.MP4", "notes.txt"], &["Clip - en.SRT", "readme.md"]);

        let matches = match_videos_to_subs(&f.videos, &f.subs).unwrap();

        assert_eq!(matches.jobs.len(), 1);
        assert_eq!(matches.jobs[0].stage, MatchStage::Title);
    }
}
