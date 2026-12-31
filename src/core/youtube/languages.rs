// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The auto-generated caption languages a video offers.

use serde_json::Value;

/// The only caption format subtitleify can read.
const PARSEABLE_FORMAT: &str = "json3";

/// The languages a video has auto-generated captions in, sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoLanguages(Vec<String>);

impl AutoLanguages {
    /// Reads the languages out of yt-dlp's `-j` output for one video. Only
    /// languages that offer a `json3` track are listed.
    pub fn from_video_info(info: &Value) -> Self {
        let Some(by_language) = info.get("automatic_captions").and_then(Value::as_object) else {
            return Self::default();
        };

        let mut languages: Vec<String> = by_language
            .iter()
            .filter(|(_, formats)| offers_json3(formats))
            .map(|(language, _)| language.clone())
            .collect();
        languages.sort();
        Self(languages)
    }

    /// The language codes, sorted.
    pub fn codes(&self) -> &[String] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Splits `requested` into the languages this video offers and those it
    /// does not, each in the original order.
    pub fn partition(&self, requested: &[String]) -> (Vec<String>, Vec<String>) {
        requested
            .iter()
            .cloned()
            .partition(|language| self.0.contains(language))
    }

    /// Only the languages present in both `self` and `other`.
    pub fn intersection(&self, other: &AutoLanguages) -> AutoLanguages {
        Self(
            self.0
                .iter()
                .filter(|language| other.0.contains(language))
                .cloned()
                .collect(),
        )
    }
}

fn offers_json3(formats: &Value) -> bool {
    formats.as_array().is_some_and(|formats| {
        formats
            .iter()
            .any(|format| format.get("ext").and_then(Value::as_str) == Some(PARSEABLE_FORMAT))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn langs(codes: &[&str]) -> AutoLanguages {
        AutoLanguages(codes.iter().map(|code| code.to_string()).collect())
    }

    fn strings(codes: &[&str]) -> Vec<String> {
        codes.iter().map(|code| code.to_string()).collect()
    }

    #[test]
    fn only_json3_tracks_are_listed_and_codes_come_out_sorted() {
        let info = json!({
            "automatic_captions": {
                "fr": [{"ext": "vtt"}, {"ext": "json3"}],
                "en": [{"ext": "srv1"}, {"ext": "json3"}],
                "de": [{"ext": "vtt"}],
                "ar": [{"ext": "json3"}],
            },
        });
        assert_eq!(
            AutoLanguages::from_video_info(&info),
            langs(&["ar", "en", "fr"])
        );
    }

    #[test]
    fn manual_subtitles_are_not_listed() {
        let info = json!({
            "subtitles": {"ar": [{"ext": "json3"}]},
            "automatic_captions": {"en": [{"ext": "json3"}]},
        });
        assert_eq!(AutoLanguages::from_video_info(&info).codes(), ["en"]);
    }

    #[test]
    fn missing_or_malformed_fields_mean_no_languages() {
        for info in [
            json!({}),
            json!({"automatic_captions": null}),
            json!({"automatic_captions": []}),
            json!({"automatic_captions": {"en": "json3"}}),
        ] {
            assert!(AutoLanguages::from_video_info(&info).is_empty(), "{info}");
        }
    }

    #[test]
    fn requests_are_split_by_what_is_offered() {
        let offered = langs(&["ar", "en", "fr"]);

        let (available, missing) = offered.partition(&strings(&["en", "de", "ar"]));

        assert_eq!(available, ["en", "ar"]);
        assert_eq!(missing, ["de"]);
    }

    #[test]
    fn the_intersection_keeps_only_shared_languages() {
        let first = langs(&["ar", "en", "fr"]);
        let second = langs(&["en", "fr", "de"]);

        assert_eq!(first.intersection(&second), langs(&["en", "fr"]));
        assert!(first.intersection(&langs(&[])).is_empty());
    }
}
