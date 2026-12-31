// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Reading YouTube's json3 caption files.
//!
//! A json3 file is a list of `events`, each a caption line made of `segs`
//! (segments of text). Auto-generated captions time every word of a line
//! (`tOffsetMs`), which is what [`parse_words`] hands on.

use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_1252};
use serde_json::Value;

use super::types::TimedWord;
use crate::error::{Context, Result};

/// Words of one json3 segment arrive together; they are spread over this
/// span (ms) so each keeps its own, ordered start time.
const WORD_SPREAD_MS: i64 = 300;

// ── decoding ──────────────────────────────────────────────────────────────────

/// Decodes raw file bytes to a `String`, trying UTF-8 first (after
/// stripping a BOM if present), then UTF-16LE/BE by BOM, and finally
/// falling back to Windows-1252 — json3 files aren't guaranteed to be
/// UTF-8, so this covers what `yt-dlp` is known to produce.
fn decode_text(bytes: &[u8]) -> String {
    let without_bom = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(without_bom) {
        return text.to_string();
    }

    for (bom, encoding) in [(&[0xFF, 0xFE], UTF_16LE), (&[0xFE, 0xFF], UTF_16BE)] {
        if let Some(payload) = bytes.strip_prefix(bom) {
            let (decoded, _, had_errors) = encoding.decode(payload);
            if !had_errors {
                return decoded.into_owned();
            }
        }
    }

    let (decoded, _, _) = WINDOWS_1252.decode(bytes);
    decoded.into_owned()
}

// ── parsing ───────────────────────────────────────────────────────────────────

/// Parses raw json3 bytes into the individual words of the transcript, each
/// with the time it starts at, in the order they appear in the file. Events
/// without text (window definitions, line breaks) contribute nothing, so valid
/// json3 without captions yields an empty list. Fails only when the bytes are
/// not JSON at all.
pub fn parse_words(bytes: &[u8]) -> Result<Vec<TimedWord>> {
    let json: Value =
        serde_json::from_str(&decode_text(bytes)).context("The file is not valid json3")?;

    let events = json
        .get("events")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    Ok(events.iter().flat_map(event_timed_words).collect())
}

/// The words of an event as [`TimedWord`]s.
///
/// Auto-generated captions time every word of a line (`tOffsetMs`), and
/// those times are used as they are. A line that has a duration but no
/// per-word times — each event holding a whole line of plain text — has its
/// words spread evenly over that duration instead, and remembers when the
/// line ends.
fn event_timed_words(event: &Value) -> Vec<TimedWord> {
    let event_start_ms = event.get("tStartMs").and_then(Value::as_i64).unwrap_or(0);
    let duration_ms = event.get("dDurationMs").and_then(Value::as_i64);

    let words = event_words(event, event_start_ms);
    let count = words.len() as i64;

    match duration_ms {
        Some(duration_ms) if count > 1 && !has_word_timing(event) => {
            let end_ms = event_start_ms + duration_ms;
            words
                .into_iter()
                .zip(0..)
                .map(|((text, _), position)| TimedWord {
                    start_ms: event_start_ms + duration_ms * position / count,
                    text,
                    end_hint_ms: Some(end_ms),
                })
                .collect()
        }
        _ => words
            .into_iter()
            .map(|(text, start_ms)| TimedWord {
                start_ms,
                text,
                end_hint_ms: None,
            })
            .collect(),
    }
}

/// Whether any segment of the event says when, within the event, it starts.
fn has_word_timing(event: &Value) -> bool {
    event
        .get("segs")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|segment| {
            segment
                .get("tOffsetMs")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                > 0
        })
}

/// The words of an event, each with the time it starts at.
fn event_words(event: &Value, event_start_ms: i64) -> Vec<(String, i64)> {
    let segments = event
        .get("segs")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();

    let mut words = Vec::new();
    for segment in segments {
        let Some(text) = segment.get("utf8").and_then(Value::as_str) else {
            continue;
        };
        let offset_ms = segment
            .get("tOffsetMs")
            .and_then(Value::as_i64)
            .unwrap_or(0);

        let tokens: Vec<&str> = text.split_whitespace().collect();
        let count = tokens.len() as i64;
        for (position, token) in tokens.iter().enumerate() {
            let spread_ms = if count > 1 {
                position as i64 * WORD_SPREAD_MS / count
            } else {
                0
            };
            words.push((token.to_string(), event_start_ms + offset_ms + spread_ms));
        }
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUTO_OVERLAP_EN: &[u8] = include_bytes!("../../../tests/fixtures/auto_overlap_en.json3");

    // ── decode_text ──

    #[test]
    fn decode_text_strips_a_utf8_bom() {
        assert_eq!(decode_text(b"\xef\xbb\xbfhello"), "hello");
    }

    #[test]
    fn decode_text_reads_utf16_with_a_bom() {
        let mut le = vec![0xFF, 0xFE];
        le.extend("héllo".encode_utf16().flat_map(|u| u.to_le_bytes()));
        assert_eq!(decode_text(&le), "héllo");

        let mut be = vec![0xFE, 0xFF];
        be.extend("héllo".encode_utf16().flat_map(|u| u.to_be_bytes()));
        assert_eq!(decode_text(&be), "héllo");
    }

    #[test]
    fn decode_text_falls_back_to_windows_1252() {
        assert_eq!(decode_text(b"caf\xe9"), "café");
    }

    // ── parse_words ──

    #[test]
    fn every_word_keeps_its_own_time() {
        let words = parse_words(AUTO_OVERLAP_EN).unwrap();

        let first: Vec<(i64, &str)> = words
            .iter()
            .take(4)
            .map(|word| (word.start_ms, word.text.as_str()))
            .collect();
        assert_eq!(
            first,
            [(160, "what"), (400, "is"), (640, "a"), (880, "cpu")]
        );
        assert!(words.iter().all(|word| word.end_hint_ms.is_none()));
    }

    #[test]
    fn newline_and_window_events_contribute_no_words() {
        let words = parse_words(AUTO_OVERLAP_EN).unwrap();
        assert!(words.iter().all(|word| !word.text.contains('\n')));
        assert_eq!(words.len(), 4 + 4 + 8);
    }

    #[test]
    fn a_line_with_one_duration_but_no_word_times_is_spread_over_it() {
        let json = br#"{"events":[
            {"tStartMs":1000,"dDurationMs":4000,"segs":[{"utf8":"Voici une phrase complete."}]}
        ]}"#;

        let words = parse_words(json).unwrap();

        let times: Vec<i64> = words.iter().map(|word| word.start_ms).collect();
        assert_eq!(times, [1_000, 2_000, 3_000, 4_000]);
        assert!(words.iter().all(|word| word.end_hint_ms == Some(5_000)));
    }

    #[test]
    fn words_of_one_segment_are_spread_so_they_keep_their_order() {
        let json = br#"{"events":[{"tStartMs":0,"segs":[{"utf8":"one two three"}]}]}"#;
        let times: Vec<i64> = parse_words(json)
            .unwrap()
            .iter()
            .map(|w| w.start_ms)
            .collect();
        assert_eq!(times, [0, 100, 200]);
    }

    #[test]
    fn text_that_is_not_json_is_rejected() {
        let error = parse_words(b"not json at all").unwrap_err();
        assert!(error.to_string().contains("not valid json3"), "{error}");
    }

    #[test]
    fn json_without_captions_has_no_words() {
        for json in [
            br#"{"wireMagic":"pb3"}"#.as_slice(),
            br#"{"events":[]}"#,
            br#"{"events":[{"tStartMs":1,"dDurationMs":2}]}"#,
            br#"{"events":[{"tStartMs":1,"segs":[{"utf8":"  \n "}]}]}"#,
        ] {
            let words = parse_words(json).unwrap();
            assert!(words.is_empty(), "{}", String::from_utf8_lossy(json));
        }
    }
}
