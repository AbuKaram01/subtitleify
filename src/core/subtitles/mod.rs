// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Subtitle data: reading YouTube's auto-generated captions (json3),
//! rebuilding them into clean cues of whole sentences and writing those out
//! as SRT.

mod json3;
mod sentences;
mod types;
mod wrap;
mod writer;

use std::fs;
use std::path::Path;

pub use types::SubCue;
pub use writer::{render, FILE_EXTENSION};

use crate::error::{Context, Error, Result};

/// Reads a downloaded json3 file and turns it into clean [`SubCue`]s in one
/// call. Fails if the file can't be read, isn't json3, or has no captions.
///
/// YouTube shows auto-generated captions a couple of words at a time, with
/// every line repeated as the next one scrolls in. The cues built here have
/// none of that: each is a sentence (or as much of one as fits on two lines)
/// that appears once — see [`sentences`].
pub fn load_cues(path: &Path) -> Result<Vec<SubCue>> {
    let bytes = fs::read(path).with_context(|| format!("Could not read {}", path.display()))?;

    let cues = sentences::build_cues(json3::parse_words(&bytes)?);
    if cues.is_empty() {
        return Err(Error::new("No captions found in the downloaded file."));
    }
    Ok(cues)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::files::TempDir;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name)
    }

    fn texts(cues: &[SubCue]) -> Vec<String> {
        cues.iter().map(|cue| cue.text.replace('\n', " ")).collect()
    }

    #[test]
    fn a_real_rolling_caption_file_becomes_whole_sentences() {
        let cues = load_cues(&fixture("auto_rolling_en.json3")).expect("fixture should parse");

        assert_eq!(
            texts(&cues),
            [
                "Inside every desktop computer, smartphone, gaming [music] console,",
                "laptop, or practically any other device you use on a daily basis",
                "is a CPU or central [music] processing unit.",
                "And in this video, we're going to see how they work.",
                "A typical processor for a powerful laptop like this one is built from",
                "billions of nanoscopic transistors [music] connected together using",
                "dozens of layers of wires and is essentially the brain of the device.",
                "But before we explore the microprocessor",
            ]
        );
        assert_eq!(cues[0].start_ms, 160, "starts with its first word");
    }

    #[test]
    fn each_speaker_gets_a_cue_of_their_own_in_a_real_file() {
        // Real captions where YouTube writes `>>` twice per change of speaker:
        // once for a sound tag and once for the words that follow it.
        let cues = load_cues(&fixture("speaker_changes_en.json3")).unwrap();

        assert_eq!(
            texts(&cues),
            [
                "diagram.",
                ">> [snorts]",
                ">> In this diagram, you can see the instruction decoder, ALU,",
                "the program counter, current [music] instruction",
                ">> [music]",
                ">> The difference is that GPUs typically use 32-bit ALU",
                "calculators and perform single instruction multiple thread or",
            ]
        );
        for text in texts(&cues) {
            assert!(text.matches(">>").count() <= 1, "{text}");
        }
        for pair in cues.windows(2) {
            assert!(pair[0].end_ms < pair[1].start_ms, "{pair:?}");
        }
        // The tag is on screen long enough to be read before the words follow.
        assert!(cues[1].end_ms - cues[1].start_ms >= 800, "{:?}", cues[1]);
    }

    #[test]
    fn arabic_speech_without_punctuation_is_cut_at_the_pauses() {
        // Modelled on a live stream's auto-generated Arabic captions: no
        // punctuation at all, a pause between the thoughts and, after a long
        // silence, a word that belongs to what follows it.
        let cues = load_cues(&fixture("arabic_live_ar.json3")).unwrap();

        let got = texts(&cues);
        // The greeting's last word is followed by a silence of almost two
        // seconds: it stands alone instead of opening the next sentence.
        assert_eq!(got[0], "وبركاته");
        assert_eq!(got[1], "اهلا وسهلا بيكم في بث جديد");
        assert_eq!(
            &got[got.len() - 3..],
            [
                "اه اتفضل اسال",
                "يا فندم م مساء الخير",
                "عندي سؤال عن البطاريه ولا عن الشاشه كمان",
            ]
        );
        for pair in cues.windows(2) {
            assert!(pair[0].end_ms < pair[1].start_ms, "{pair:?}");
        }
    }

    #[test]
    fn captions_that_overlap_on_screen_do_not_overlap_in_the_output() {
        let cues = load_cues(&fixture("auto_overlap_en.json3")).unwrap();
        for pair in cues.windows(2) {
            assert!(pair[0].end_ms < pair[1].start_ms, "{pair:?}");
        }
        assert_eq!(
            texts(&cues).join(" "),
            "what is a cpu the central processing unit or cpu is the brain of the computer"
        );
    }

    #[test]
    fn words_that_arrive_one_event_at_a_time_are_joined() {
        let cues = load_cues(&fixture("growing_en.json3")).unwrap();
        assert_eq!(
            texts(&cues).join(" "),
            "hello everyone welcome. today we will learn"
        );
        assert_eq!(cues[0].start_ms, 1_000);
    }

    #[test]
    fn whole_lines_without_word_times_keep_the_duration_of_their_line() {
        let cues = load_cues(&fixture("whole_lines_en.json3")).unwrap();

        let got: Vec<(i64, i64, String)> = cues
            .iter()
            .map(|cue| (cue.start_ms, cue.end_ms, cue.text.replace('\n', " ")))
            .collect();
        assert_eq!(
            got,
            [
                (1_000, 3_000, "Welcome to the show.".to_string()),
                (
                    9_000,
                    11_500,
                    "Today we talk about processors, and how they work.".to_string()
                ),
                (12_000, 13_000, "[Applause]".to_string()),
            ]
        );
    }

    #[test]
    fn arabic_lines_are_kept_intact() {
        let cues = load_cues(&fixture("whole_lines_ar.json3")).unwrap();

        let got: Vec<(i64, i64, String)> = cues
            .iter()
            .map(|cue| (cue.start_ms, cue.end_ms, cue.text.clone()))
            .collect();
        assert_eq!(
            got,
            [
                (500, 2_500, "ما هو المعالج؟".to_string()),
                (3_000, 5_500, "المعالج هو عقل الحاسوب".to_string()),
            ]
        );
    }

    #[test]
    fn unreadable_empty_and_non_json_files_are_reported() {
        assert!(load_cues(Path::new("/definitely/not/here.json3")).is_err());

        let dir = TempDir::create("subtitleify-load-test").unwrap();
        let empty = dir.path().join("empty.json3");
        std::fs::write(&empty, br#"{"events":[]}"#).unwrap();
        let error = load_cues(&empty).unwrap_err();
        assert!(error.to_string().contains("No captions"), "{error}");

        let garbage = dir.path().join("garbage.json3");
        std::fs::write(&garbage, b"<html>").unwrap();
        assert!(load_cues(&garbage).is_err());
    }
}
