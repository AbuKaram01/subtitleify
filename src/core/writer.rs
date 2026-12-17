// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Renders [`SubCue`]s to WebVTT or SRT text.

use super::types::SubCue;

// ── timestamp helpers ─────────────────────────────────────────────────────────

/// Formats milliseconds as a WebVTT timestamp: `HH:MM:SS.mmm`.
fn ms_to_vtt_timestamp(ms: i64) -> String {
    let h = ms / 3_600_000;
    let m = (ms % 3_600_000) / 60_000;
    let s = (ms % 60_000) / 1_000;
    let millis = ms % 1_000;
    format!("{h:02}:{m:02}:{s:02}.{millis:03}")
}

/// Formats milliseconds as an SRT timestamp: `HH:MM:SS,mmm`. Same as
/// [`ms_to_vtt_timestamp`] but with a comma before the milliseconds, per
/// each format's convention.
fn ms_to_srt_timestamp(ms: i64) -> String {
    let h = ms / 3_600_000;
    let m = (ms % 3_600_000) / 60_000;
    let s = (ms % 60_000) / 1_000;
    let millis = ms % 1_000;
    format!("{h:02}:{m:02}:{s:02},{millis:03}")
}

// ── RTL detection ─────────────────────────────────────────────────────────────

/// Returns true for language codes ([`write_vtt`] uses this to add RTL
/// styling) that read right-to-left: Arabic, Hebrew, Persian, Urdu.
/// Matches on the base code only, so region/script variants like
/// `"ar-orig"` or `"fa-IR"` are still detected correctly.
pub fn is_rtl_lang(lang: &str) -> bool {
    let l = lang.to_lowercase();
    l.starts_with("ar") || l.starts_with("he") || l.starts_with("fa") || l.starts_with("ur")
}

// ── writers ───────────────────────────────────────────────────────────────────

/// Renders `cues` as a complete WebVTT document. Adds an RTL `::cue` style
/// block automatically when `lang` is right-to-left (see [`is_rtl_lang`]),
/// so Arabic/Hebrew/Persian/Urdu subtitles display correctly without the
/// player needing to guess the text direction.
pub fn write_vtt(cues: &[SubCue], lang: &str) -> String {
    let mut out = String::from("WEBVTT\n");
    if is_rtl_lang(lang) {
        out.push_str("\nSTYLE\n::cue {\n  direction: rtl;\n  unicode-bidi: embed;\n}\n");
    }
    out.push('\n');
    for cue in cues {
        out.push_str(&cue.index.to_string());
        out.push('\n');
        out.push_str(&ms_to_vtt_timestamp(cue.start_ms));
        out.push_str(" --> ");
        out.push_str(&ms_to_vtt_timestamp(cue.end_ms));
        out.push('\n');
        out.push_str(&cue.text);
        out.push_str("\n\n");
    }
    out
}

/// Renders `cues` as a complete SRT document.
pub fn write_srt(cues: &[SubCue]) -> String {
    let mut out = String::new();
    for cue in cues {
        out.push_str(&cue.index.to_string());
        out.push('\n');
        out.push_str(&ms_to_srt_timestamp(cue.start_ms));
        out.push_str(" --> ");
        out.push_str(&ms_to_srt_timestamp(cue.end_ms));
        out.push('\n');
        out.push_str(&cue.text);
        out.push_str("\n\n");
    }
    out
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::parser::{group_into_cues, parse_json3};

    fn cue(index: usize, start_ms: i64, end_ms: i64, text: &str) -> SubCue {
        SubCue {
            index,
            start_ms,
            end_ms,
            text: text.to_string(),
        }
    }

    #[test]
    fn timestamps_use_the_right_separator_and_padding() {
        assert_eq!(ms_to_vtt_timestamp(0), "00:00:00.000");
        assert_eq!(ms_to_vtt_timestamp(59_999), "00:00:59.999");
        assert_eq!(ms_to_vtt_timestamp(3_661_005), "01:01:01.005");
        assert_eq!(ms_to_srt_timestamp(0), "00:00:00,000");
        assert_eq!(ms_to_srt_timestamp(3_661_005), "01:01:01,005");
    }

    #[test]
    fn rtl_languages_are_detected_by_base_code() {
        for lang in ["ar", "ar-orig", "AR", "he", "fa-IR", "ur"] {
            assert!(is_rtl_lang(lang), "{lang} is right-to-left");
        }
        for lang in ["en", "fr", "zh-Hans", "es-419", "ja"] {
            assert!(!is_rtl_lang(lang), "{lang} is left-to-right");
        }
    }

    #[test]
    fn vtt_has_a_header_and_numbered_cues() {
        let out = write_vtt(
            &[
                cue(1, 1_000, 2_500, "Hello"),
                cue(2, 3_000, 4_000, "Two\nlines"),
            ],
            "en",
        );
        assert_eq!(
            out,
            "WEBVTT\n\n1\n00:00:01.000 --> 00:00:02.500\nHello\n\n2\n00:00:03.000 --> 00:00:04.000\nTwo\nlines\n\n"
        );
    }

    #[test]
    fn vtt_adds_rtl_styling_only_for_rtl_languages() {
        let cues = [cue(1, 0, 1_000, "x")];
        assert!(write_vtt(&cues, "ar").contains("STYLE\n::cue {\n  direction: rtl;"));
        assert!(!write_vtt(&cues, "en").contains("STYLE"));
    }

    #[test]
    fn srt_has_no_header_and_uses_commas() {
        let out = write_srt(&[cue(1, 1_000, 2_500, "Hello"), cue(2, 3_000, 4_000, "Bye")]);
        assert_eq!(
            out,
            "1\n00:00:01,000 --> 00:00:02,500\nHello\n\n2\n00:00:03,000 --> 00:00:04,000\nBye\n\n"
        );
        assert_eq!(write_srt(&[]), "");
    }

    // ── whole pipeline: raw json3 -> cues -> file text ──

    #[test]
    fn auto_caption_json3_becomes_clean_srt() {
        let json = include_bytes!("../../tests/fixtures/auto_overlap_en.json3");
        let srt = write_srt(&group_into_cues(parse_json3(json)));
        assert_eq!(
            srt,
            "1\n00:00:00,160 --> 00:00:02,670\nwhat is a cpu\n\n\
             2\n00:00:02,680 --> 00:00:05,280\nthe central processing unit\n\n\
             3\n00:00:05,290 --> 00:00:11,290\nor cpu is the brain of the computer\n\n"
        );
    }

    #[test]
    fn arabic_json3_becomes_rtl_vtt() {
        let json = include_bytes!("../../tests/fixtures/manual_ar.json3");
        let vtt = write_vtt(&group_into_cues(parse_json3(json)), "ar");
        assert_eq!(
            vtt,
            "WEBVTT\n\nSTYLE\n::cue {\n  direction: rtl;\n  unicode-bidi: embed;\n}\n\n\
             1\n00:00:00.500 --> 00:00:02.500\nما هو المعالج؟\n\n\
             2\n00:00:03.000 --> 00:00:05.500\nالمعالج هو عقل الحاسوب\n\n"
        );
    }
}
