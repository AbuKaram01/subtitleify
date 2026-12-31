// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Reading titles, YouTube IDs and language codes out of file names, and
//! comparing titles loosely.

use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

/// Language code used when a subtitle file's name does not reveal one
/// ("undetermined" in ISO 639).
const UNKNOWN_LANGUAGE: &str = "und";

/// What a video file name tells us.
#[derive(Debug, PartialEq, Eq)]
pub struct VideoName {
    /// The title, without the `[id]` part.
    pub title: String,
    /// The YouTube video ID, if the name contains one.
    pub id: Option<String>,
}

/// What a subtitle file name tells us.
#[derive(Debug, PartialEq, Eq)]
pub struct SubtitleName {
    pub title: String,
    pub language: String,
}

/// Matches a YouTube video ID in brackets, like `[dQw4w9WgXcQ]`.
fn id_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"\[([A-Za-z0-9_-]{8,12})\]").expect("valid regex"))
}

/// Matches `<title> - <language>.<extension>`.
fn subtitle_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| {
        Regex::new(r"^(.+) - ([a-zA-Z]{2,3}(?:-[a-zA-Z0-9]+)?)\.[A-Za-z]+$").expect("valid regex")
    })
}

/// Strips special characters and collapses whitespace for fuzzy matching.
pub fn normalize_title(title: &str) -> String {
    title
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The YouTube video ID in brackets within `text`, if any.
pub fn extract_id(text: &str) -> Option<String> {
    id_pattern().captures(text).map(|caps| caps[1].to_string())
}

/// Splits a video file name into its clean title and optional YouTube ID.
///
/// `"My Video [abc123XYZ].webm"` → title `"My Video"`, id `"abc123XYZ"`.
pub fn parse_video_name(file_name: &str) -> VideoName {
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(file_name);

    VideoName {
        title: id_pattern().replace(stem, "").trim().to_string(),
        id: extract_id(stem),
    }
}

/// Splits a subtitle file name into its base title and language code.
///
/// `"My Video - ar.srt"` → title `"My Video"`, language `"ar"`. Also handles:
/// The language variants YouTube itself produces and subtitleify downloads
/// as-is are understood — `ar-orig` (original-language marker),
/// `zh-Hans`/`zh-Hant` (script) and `es-419` (numeric region) — not just
/// two-letter regions like `en-US`.
///
/// A name that does not follow the pattern gets the language `"und"`.
pub fn parse_sub_name(file_name: &str) -> SubtitleName {
    if let Some(caps) = subtitle_pattern().captures(file_name) {
        return SubtitleName {
            title: caps[1].to_string(),
            language: caps[2].to_string(),
        };
    }

    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(file_name);
    SubtitleName {
        title: stem.to_string(),
        language: UNKNOWN_LANGUAGE.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(title: &str, language: &str) -> SubtitleName {
        SubtitleName {
            title: title.to_string(),
            language: language.to_string(),
        }
    }

    #[test]
    fn titles_are_compared_without_punctuation_or_case() {
        assert_eq!(
            normalize_title("  Hello,   WORLD! (2024) "),
            "hello world 2024"
        );
        assert_eq!(normalize_title("Café: Crème"), "café crème");
        assert_eq!(normalize_title("???"), "");
    }

    #[test]
    fn a_video_name_yields_its_title_and_id() {
        assert_eq!(
            parse_video_name("My Video [abc123XYZ_-].webm"),
            VideoName {
                title: "My Video".to_string(),
                id: Some("abc123XYZ_-".to_string())
            }
        );
        assert_eq!(
            parse_video_name("Plain title.mp4"),
            VideoName {
                title: "Plain title".to_string(),
                id: None
            }
        );
    }

    #[test]
    fn brackets_that_are_not_ids_stay_in_the_title() {
        let name = parse_video_name("Live [HD].mkv");
        assert_eq!(name.title, "Live [HD]");
        assert_eq!(name.id, None);
    }

    #[test]
    fn sub_names_handle_youtube_variant_codes() {
        for (file, language) in [
            ("My Video - ar.srt", "ar"),
            ("My Video - ar-orig.srt", "ar-orig"),
            ("My Video - en-orig.vtt", "en-orig"),
            ("My Video - zh-Hans.srt", "zh-Hans"),
            ("My Video - zh-Hant.srt", "zh-Hant"),
            ("My Video - es-419.srt", "es-419"),
            ("My Video - pt-PT.srt", "pt-PT"),
        ] {
            assert_eq!(parse_sub_name(file), sub("My Video", language), "{file}");
        }
    }
}
