// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Renders [`SubCue`]s as SRT text.

use std::fmt::Write;

use super::types::SubCue;

/// The extension of the files subtitleify writes, without the dot.
pub const FILE_EXTENSION: &str = "srt";

const MS_PER_SECOND: i64 = 1_000;
const MS_PER_MINUTE: i64 = 60 * MS_PER_SECOND;
const MS_PER_HOUR: i64 = 60 * MS_PER_MINUTE;

/// Renders `cues` as a complete SRT document: each cue is its number, its
/// time range and its text, followed by a blank line.
pub fn render(cues: &[SubCue]) -> String {
    let mut out = String::new();
    for cue in cues {
        // Writing to a `String` cannot fail.
        let _ = write!(
            out,
            "{}\n{} --> {}\n{}\n\n",
            cue.index,
            timestamp(cue.start_ms),
            timestamp(cue.end_ms),
            cue.text
        );
    }
    out
}

/// `HH:MM:SS,mmm`, as SRT writes it.
fn timestamp(ms: i64) -> String {
    let hours = ms / MS_PER_HOUR;
    let minutes = (ms % MS_PER_HOUR) / MS_PER_MINUTE;
    let seconds = (ms % MS_PER_MINUTE) / MS_PER_SECOND;
    let millis = ms % MS_PER_SECOND;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(index: usize, start_ms: i64, end_ms: i64, text: &str) -> SubCue {
        SubCue {
            index,
            start_ms,
            end_ms,
            text: text.to_string(),
        }
    }

    #[test]
    fn timestamps_use_a_comma_and_are_zero_padded() {
        assert_eq!(timestamp(0), "00:00:00,000");
        assert_eq!(timestamp(59_999), "00:00:59,999");
        assert_eq!(timestamp(3_661_005), "01:01:01,005");
    }

    #[test]
    fn srt_has_no_header_and_numbers_every_cue() {
        let out = render(&[
            cue(1, 1_000, 2_500, "Hello"),
            cue(2, 3_000, 4_000, "Two\nlines"),
        ]);
        assert_eq!(
            out,
            "1\n00:00:01,000 --> 00:00:02,500\nHello\n\n2\n00:00:03,000 --> 00:00:04,000\nTwo\nlines\n\n"
        );
    }
}
