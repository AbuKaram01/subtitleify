// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Turns a downloaded json3 caption file into clean, deduplicated
//! [`SubCue`]s — the core of what makes subtitleify's output different from
//! YouTube's raw, word-by-word-repeating captions (see the README's
//! "Before / After" section).

use encoding_rs::{UTF_16BE, UTF_16LE, WINDOWS_1252};
use regex::Regex;
use serde_json::Value;
use std::fs;

use super::types::{Event, SubCue};

// ── tuning constants ──────────────────────────────────────────────────────────

/// Longest subtitle line, in characters — the common 42-column convention.
const MAX_LINE_CHARS: usize = 42;
/// A growing-caption buffer is flushed into a cue at this many words…
const MAX_WORDS: usize = 15;
/// …or once it spans this long (ms)…
const MAX_DUR: i64 = 6_000;
/// …and no cue is ever displayed longer than this (ms).
const MAX_CUE_DUR: i64 = 8_000;
/// A cue is shown for at least this long (ms) when there is room for it.
const MIN_DISPLAY_MS: i64 = 1_000;
/// Gap (ms) kept between a cue's end and the next cue's start.
const CUE_GAP_MS: i64 = 10;
/// Cues starting closer together than this (ms) are merged into one.
const MIN_CUE_SPACING_MS: i64 = 100;
/// Display time (ms) assumed when json3 gives no usable duration.
const FALLBACK_DUR_MS: i64 = 1_500;

// ── decoding ──────────────────────────────────────────────────────────────────

/// Decodes raw file bytes to a `String`, trying UTF-8 first (after
/// stripping a BOM if present), then UTF-16LE/BE by BOM, and finally
/// falling back to Windows-1252 — json3 files aren't guaranteed to be
/// UTF-8, so this covers what `yt-dlp` is known to produce.
pub fn try_decode(bytes: &[u8]) -> String {
    let stripped = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(stripped) {
        return s.to_string();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (decoded, _, had_errors) = UTF_16LE.decode(&bytes[2..]);
        if !had_errors {
            return decoded.into_owned();
        }
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (decoded, _, had_errors) = UTF_16BE.decode(&bytes[2..]);
        if !had_errors {
            return decoded.into_owned();
        }
    }
    let (decoded, _, _) = WINDOWS_1252.decode(bytes);
    decoded.into_owned()
}

// ── json3 parsing ─────────────────────────────────────────────────────────────

/// Parses raw json3 bytes into [`Event`]s. Each event's text is the
/// concatenation of its non-empty segments, and the event starts at its
/// first word (the event's `tStartMs` plus that segment's `tOffsetMs`).
/// Events without any text (window definitions, newline-only events) are
/// skipped. Returns an empty list (with a warning on stderr) if the bytes
/// aren't valid json3.
pub fn parse_json3(bytes: &[u8]) -> Vec<Event> {
    let content = try_decode(bytes);
    let json: Value = match serde_json::from_str(&content) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("  [warn] json3 parse error: {e}");
            return Vec::new();
        }
    };

    let events = match json.get("events").and_then(|v| v.as_array()) {
        Some(e) => e,
        None => return Vec::new(),
    };

    let mut out: Vec<Event> = Vec::new();

    for event in events {
        let t_start = event.get("tStartMs").and_then(|v| v.as_i64()).unwrap_or(0);

        let duration_ms = event.get("dDurationMs").and_then(|v| v.as_i64());

        let segs = match event.get("segs").and_then(|v| v.as_array()) {
            Some(s) => s,
            None => continue,
        };

        let mut event_words: Vec<(String, i64)> = Vec::new();

        for seg in segs {
            let text = match seg.get("utf8").and_then(|v| v.as_str()) {
                Some(t) => t.to_string(),
                None => continue,
            };
            if text.trim().is_empty() {
                continue;
            }

            let offset = seg.get("tOffsetMs").and_then(|v| v.as_i64()).unwrap_or(0);

            let tokens: Vec<&str> = text.split_whitespace().collect();
            let n = tokens.len() as i64;
            for (j, token) in tokens.iter().enumerate() {
                let spread = if n > 1 { (j as i64 * 300) / n } else { 0 };
                event_words.push((token.to_string(), t_start + offset + spread));
            }
        }

        if event_words.is_empty() {
            continue;
        }

        let text = event_words
            .iter()
            .map(|(t, _)| t.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let start_ms = event_words[0].1;
        let end_ms = duration_ms.map(|d| t_start + d);

        out.push(Event {
            start_ms,
            end_ms,
            text,
        });
    }

    out
}

// ── cleaning ──────────────────────────────────────────────────────────────────

/// Strips HTML tags from a single word/token and trims it. Returns `None`
/// if nothing is left afterward, so callers can filter empty tokens out
/// with `filter_map` in one step.
fn clean_word(word: &str) -> Option<String> {
    use std::sync::OnceLock;
    static RE_HTML: OnceLock<Regex> = OnceLock::new();

    let re_html = RE_HTML.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());

    let t = re_html.replace_all(word, "");
    let t = t.trim().to_string();

    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

/// Returns true if `word` ends with sentence-terminating punctuation
/// (including Arabic `؟`). [`group_into_cues`] treats this as a good place
/// to end a cue even before hitting the word/duration limits.
fn ends_sentence(word: &str) -> bool {
    let last = word.trim_end().chars().last().unwrap_or(' ');
    matches!(last, '.' | '؟' | '!' | '…' | '?')
}

/// Wraps `text` into balanced lines of at most `max_chars` characters,
/// breaking only between words. Text that already fits is returned on one
/// line. The fewest lines that fit are used, and the words are spread so the
/// lines come out about the same width (no short orphan on the last line).
/// A single word longer than `max_chars` is never split. Characters are
/// counted, not bytes, so Arabic and other non-ASCII text wraps correctly.
fn wrap_text(text: &str, max_chars: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return String::new();
    }
    let lens: Vec<usize> = words.iter().map(|w| w.chars().count()).collect();
    let total: usize = lens.iter().sum::<usize>() + words.len() - 1;
    if total <= max_chars {
        return words.join(" ");
    }

    // Fewest lines that can hold the text (greedy fill).
    let mut lines = 1usize;
    let mut cur = lens[0];
    for &l in &lens[1..] {
        if cur + 1 + l <= max_chars {
            cur += 1 + l;
        } else {
            lines += 1;
            cur = l;
        }
    }

    // Spread the words over exactly that many lines, minimising how far each
    // line's width strays from the ideal (average) width.
    let n = words.len();
    let mut prefix = vec![0usize; n + 1];
    for (k, &l) in lens.iter().enumerate() {
        prefix[k + 1] = prefix[k] + l;
    }
    let width = |i: usize, j: usize| prefix[j] - prefix[i] + (j - i - 1);
    let ideal = total as f64 / lines as f64;

    let mut best = vec![vec![f64::INFINITY; n + 1]; lines + 1];
    let mut cut = vec![vec![0usize; n + 1]; lines + 1];
    best[0][0] = 0.0;
    for l in 1..=lines {
        for j in l..=n {
            for i in (l - 1)..j {
                if best[l - 1][i].is_infinite() {
                    continue;
                }
                let w = width(i, j);
                if w > max_chars && j - i > 1 {
                    continue;
                }
                let d = w as f64 - ideal;
                let cost = best[l - 1][i] + d * d;
                if cost < best[l][j] {
                    best[l][j] = cost;
                    cut[l][j] = i;
                }
            }
        }
    }
    if best[lines][n].is_infinite() {
        return words.join(" ");
    }

    let mut parts: Vec<String> = Vec::with_capacity(lines);
    let mut j = n;
    for l in (1..=lines).rev() {
        let i = cut[l][j];
        parts.push(words[i..j].join(" "));
        j = i;
    }
    parts.reverse();
    parts.join("\n")
}

// ── cue grouping ──────────────────────────────────────────────────────────────

/// Flushes the growing-caption word buffer into a cue that ends just before
/// `next_start_ms` (and never lasts longer than [`MAX_CUE_DUR`]). A no-op
/// when the buffer is empty.
fn flush_buffer(
    buf_words: &mut Vec<String>,
    buf_start: i64,
    next_start_ms: i64,
    cues: &mut Vec<SubCue>,
) {
    if buf_words.is_empty() {
        return;
    }
    let end_ms = next_start_ms
        .saturating_sub(CUE_GAP_MS)
        .min(buf_start + MAX_CUE_DUR);
    cues.push(SubCue {
        index: 0,
        start_ms: buf_start,
        end_ms,
        text: buf_words.join(" "),
    });
    buf_words.clear();
}

/// Final tidy-up of the cue list, so whatever the input looked like the
/// output is always valid and comfortable to read or edit:
/// - cues are in start order;
/// - cues starting less than [`MIN_CUE_SPACING_MS`] apart (two lines shown
///   at the same moment, or a long caption split inside one event) are
///   merged into one;
/// - no cue overlaps the next one: each ends [`CUE_GAP_MS`] before it;
/// - every cue's text is wrapped to [`MAX_LINE_CHARS`] per line.
fn normalize_cues(mut cues: Vec<SubCue>) -> Vec<SubCue> {
    cues.sort_by_key(|c| c.start_ms);

    let mut merged: Vec<SubCue> = Vec::with_capacity(cues.len());
    for cue in cues {
        if let Some(prev) = merged.last_mut() {
            if cue.start_ms - prev.start_ms < MIN_CUE_SPACING_MS {
                prev.text.push(' ');
                prev.text.push_str(&cue.text);
                prev.end_ms = prev.end_ms.max(cue.end_ms);
                continue;
            }
        }
        merged.push(cue);
    }

    for i in 0..merged.len() {
        let limit = merged.get(i + 1).map(|n| n.start_ms - CUE_GAP_MS);
        let cue = &mut merged[i];
        if let Some(limit) = limit {
            cue.end_ms = cue.end_ms.min(limit);
        }
        if cue.end_ms <= cue.start_ms {
            cue.end_ms = cue.start_ms + 1;
        }
        cue.text = wrap_text(&cue.text, MAX_LINE_CHARS);
    }
    merged
}

/// Turns raw [`Event`]s into deduplicated, sentence-aware [`SubCue`]s.
///
/// YouTube's captions come in two shapes, handled differently here:
/// - **Trusted-duration events** (`event.end_ms` is `Some`) are already a
///   complete, final line — emitted as their own cue. The cue lasts as long
///   as the event says (at least [`MIN_DISPLAY_MS`], at most
///   [`MAX_CUE_DUR`]) but never runs into the next event, so silent gaps in
///   hand-made captions are respected.
/// - **Growing-caption events** (`event.end_ms` is `None`) add words one at
///   a time. Words are buffered instead of re-emitted, and the buffer is
///   only flushed into a cue once it hits a sentence boundary
///   ([`ends_sentence`]) or a size/duration limit.
///
/// The result always goes through [`normalize_cues`], and `index` is
/// assigned at the very end once the final cue count is known.
pub fn group_into_cues(mut events: Vec<Event>) -> Vec<SubCue> {
    // json3 lists events in time order; sorting (stable) makes sure a
    // stray out-of-order event can't produce a cue that ends before it starts.
    events.sort_by_key(|e| e.start_ms);

    let mut cues: Vec<SubCue> = Vec::new();

    let mut buf_words: Vec<String> = Vec::new();
    let mut buf_start: i64 = 0;
    let mut buf_last_ms: i64 = 0;

    for (i, event) in events.iter().enumerate() {
        if let Some(trusted_end) = event.end_ms {
            // Trusted-duration event: flush whatever growing-caption buffer
            // was pending, then emit this event as its own complete cue.
            flush_buffer(&mut buf_words, buf_start, event.start_ms, &mut cues);

            let clean_tokens: Vec<String> = event
                .text
                .split_whitespace()
                .filter_map(clean_word)
                .collect();
            if clean_tokens.is_empty() {
                continue;
            }

            let trusted_end = if trusted_end > event.start_ms {
                trusted_end
            } else {
                event.start_ms + FALLBACK_DUR_MS
            };
            let next_limit = events
                .get(i + 1)
                .map(|e| e.start_ms.saturating_sub(CUE_GAP_MS))
                .unwrap_or(i64::MAX);
            let end_ms = trusted_end
                .max(event.start_ms + MIN_DISPLAY_MS)
                .min(next_limit)
                .min(event.start_ms + MAX_CUE_DUR);

            cues.push(SubCue {
                index: 0,
                start_ms: event.start_ms,
                end_ms,
                text: clean_tokens.join(" "),
            });
            continue;
        }

        for token in event.text.split_whitespace() {
            // Growing-caption event: buffer words one at a time, and only
            // flush once a sentence ends or a size/duration limit is hit.
            if let Some(clean) = clean_word(token) {
                if buf_words.is_empty() {
                    buf_start = event.start_ms;
                }
                let at_sentence = ends_sentence(&clean);
                buf_words.push(clean);
                buf_last_ms = event.start_ms;

                let dur = event.start_ms - buf_start;
                let at_limit = buf_words.len() >= MAX_WORDS || dur >= MAX_DUR;

                if at_sentence || at_limit {
                    let next_ms = events
                        .get(i + 1)
                        .map(|e| e.start_ms)
                        .unwrap_or(buf_last_ms + FALLBACK_DUR_MS);
                    flush_buffer(&mut buf_words, buf_start, next_ms, &mut cues);
                }
            }
        }
    }

    if !buf_words.is_empty() {
        let end_ms = (buf_last_ms + FALLBACK_DUR_MS).min(buf_start + MAX_CUE_DUR);
        cues.push(SubCue {
            index: 0,
            start_ms: buf_start,
            end_ms,
            text: buf_words.join(" "),
        });
    }

    let mut cues = normalize_cues(cues);
    for (i, cue) in cues.iter_mut().enumerate() {
        cue.index = i + 1;
    }
    cues
}

// ── public entry point ────────────────────────────────────────────────────────

/// Reads a downloaded json3 file from disk and turns it into clean
/// [`SubCue`]s in one call — the function [`crate::cli::commands::download`]
/// actually uses. Errors if the file can't be read or contains no events.
pub fn process_json3(input_path: &str) -> Result<Vec<SubCue>, Box<dyn std::error::Error>> {
    let bytes = fs::read(input_path)?;
    let events = parse_json3(&bytes);
    if events.is_empty() {
        return Err("No events found in json3 file.".into());
    }
    Ok(group_into_cues(events))
}

// ── tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    const MANUAL_EN: &[u8] = include_bytes!("../../tests/fixtures/manual_en.json3");
    const AUTO_OVERLAP_EN: &[u8] = include_bytes!("../../tests/fixtures/auto_overlap_en.json3");
    const GROWING_EN: &[u8] = include_bytes!("../../tests/fixtures/growing_en.json3");
    const MANUAL_AR: &[u8] = include_bytes!("../../tests/fixtures/manual_ar.json3");

    fn ev(start_ms: i64, end_ms: Option<i64>, text: &str) -> Event {
        Event {
            start_ms,
            end_ms,
            text: text.to_string(),
        }
    }

    /// Properties every output must have, whatever the input looked like.
    fn assert_valid(cues: &[SubCue]) {
        for (k, cue) in cues.iter().enumerate() {
            assert_eq!(cue.index, k + 1, "indexes must be 1..n in order");
            assert!(
                cue.end_ms > cue.start_ms,
                "cue {} must end after it starts: {cue:?}",
                cue.index
            );
            assert!(!cue.text.trim().is_empty(), "cue {} is empty", cue.index);
            for line in cue.text.lines() {
                assert!(
                    line.chars().count() <= MAX_LINE_CHARS || !line.contains(' '),
                    "line too long in cue {}: {line:?}",
                    cue.index
                );
            }
            if let Some(next) = cues.get(k + 1) {
                assert!(
                    cue.end_ms <= next.start_ms - CUE_GAP_MS,
                    "cue {} overlaps cue {}",
                    cue.index,
                    next.index
                );
            }
        }
    }

    fn cues_from(bytes: &[u8]) -> Vec<SubCue> {
        group_into_cues(parse_json3(bytes))
    }

    // ── try_decode ──

    #[test]
    fn try_decode_strips_a_utf8_bom() {
        assert_eq!(try_decode(b"\xef\xbb\xbfhello"), "hello");
    }

    #[test]
    fn try_decode_reads_utf16_with_a_bom() {
        let mut le = vec![0xFF, 0xFE];
        le.extend("héllo".encode_utf16().flat_map(|u| u.to_le_bytes()));
        assert_eq!(try_decode(&le), "héllo");

        let mut be = vec![0xFE, 0xFF];
        be.extend("héllo".encode_utf16().flat_map(|u| u.to_be_bytes()));
        assert_eq!(try_decode(&be), "héllo");
    }

    #[test]
    fn try_decode_falls_back_to_windows_1252() {
        assert_eq!(try_decode(b"caf\xe9"), "café");
    }

    // ── parse_json3 ──

    #[test]
    fn parse_json3_reads_hand_made_captions() {
        let events = parse_json3(MANUAL_EN);
        assert_eq!(
            events.len(),
            3,
            "window definition and newline-only events are skipped"
        );
        assert_eq!((events[0].start_ms, events[0].end_ms), (1000, Some(3000)));
        assert_eq!(events[0].text, "Welcome to the show.");
        assert_eq!((events[1].start_ms, events[1].end_ms), (9000, Some(11500)));
        assert_eq!(
            events[1].text, "Today we talk about processors, and how they work.",
            "a line break inside a segment becomes a plain space"
        );
        assert_eq!(events[2].text, "[Applause]");
    }

    #[test]
    fn parse_json3_joins_words_of_an_auto_caption_event() {
        let events = parse_json3(AUTO_OVERLAP_EN);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].text, "what is a cpu");
        assert_eq!(events[0].start_ms, 160);
        assert_eq!(events[1].text, "the central processing unit");
        assert_eq!(events[2].text, "or cpu is the brain of the computer");
    }

    #[test]
    fn parse_json3_starts_an_event_at_its_first_word() {
        let json = br#"{"events":[{"tStartMs":1000,"dDurationMs":2000,"segs":[
            {"utf8":" ","tOffsetMs":0},{"utf8":"late","tOffsetMs":450},{"utf8":" word","tOffsetMs":900}]}]}"#;
        let events = parse_json3(json);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].start_ms, 1450);
        assert_eq!(events[0].end_ms, Some(3000));
        assert_eq!(events[0].text, "late word");
    }

    #[test]
    fn parse_json3_marks_events_without_duration_as_growing() {
        let events = parse_json3(GROWING_EN);
        assert_eq!(events.len(), 7);
        assert!(events.iter().all(|e| e.end_ms.is_none()));
    }

    #[test]
    fn parse_json3_survives_a_bom_and_utf16() {
        let mut with_bom = b"\xef\xbb\xbf".to_vec();
        with_bom.extend_from_slice(MANUAL_EN);
        assert_eq!(parse_json3(&with_bom).len(), 3);

        let text = std::str::from_utf8(MANUAL_EN).unwrap();
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend(text.encode_utf16().flat_map(|u| u.to_le_bytes()));
        assert_eq!(parse_json3(&utf16).len(), 3);
    }

    #[test]
    fn parse_json3_returns_nothing_for_bad_input() {
        assert!(parse_json3(b"not json at all").is_empty());
        assert!(parse_json3(br#"{"wireMagic":"pb3"}"#).is_empty());
        assert!(parse_json3(br#"{"events":[]}"#).is_empty());
        assert!(parse_json3(br#"{"events":[{"tStartMs":1,"dDurationMs":2}]}"#).is_empty());
        assert!(
            parse_json3(br#"{"events":[{"tStartMs":1,"segs":[{"utf8":"  \n "}]}]}"#).is_empty()
        );
    }

    // ── clean_word / ends_sentence ──

    #[test]
    fn clean_word_strips_markup_and_keeps_text() {
        assert_eq!(clean_word("<c>hello</c>").as_deref(), Some("hello"));
        assert_eq!(clean_word("<00:00:01.000>word").as_deref(), Some("word"));
        assert_eq!(clean_word("[Music]").as_deref(), Some("[Music]"));
        assert_eq!(clean_word("<i></i>"), None);
        assert_eq!(clean_word("   "), None);
    }

    #[test]
    fn ends_sentence_recognises_terminal_punctuation() {
        for w in [
            "end.",
            "really?",
            "wow!",
            "and so on…",
            "ما هو المعالج؟",
            "done.  ",
        ] {
            assert!(ends_sentence(w), "{w:?} should end a sentence");
        }
        for w in ["comma,", "word", "(aside)", ""] {
            assert!(!ends_sentence(w), "{w:?} should not end a sentence");
        }
    }

    // ── wrap_text ──

    #[test]
    fn wrap_text_leaves_short_text_alone() {
        assert_eq!(wrap_text("short text", 42), "short text");
        let exactly_42 = "a".repeat(20) + " " + &"b".repeat(21);
        assert_eq!(exactly_42.chars().count(), 42);
        assert_eq!(wrap_text(&exactly_42, 42), exactly_42);
    }

    #[test]
    fn wrap_text_collapses_whitespace() {
        assert_eq!(wrap_text("  one \n two\t three  ", 42), "one two three");
        assert_eq!(wrap_text("   \n ", 42), "");
    }

    #[test]
    fn wrap_text_balances_two_lines() {
        let text = "Today we talk about processors, and how they work.";
        let wrapped = wrap_text(text, 42);
        let lines: Vec<&str> = wrapped.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines.join(" "), text, "no word may be lost or changed");
        for line in &lines {
            assert!(line.chars().count() <= 42);
            assert!(line.chars().count() >= 15, "no orphan line: {line:?}");
        }
    }

    #[test]
    fn wrap_text_uses_as_many_lines_as_needed() {
        let text = "the quick brown fox jumps over the lazy dog ".repeat(3);
        let wrapped = wrap_text(&text, 42);
        assert!(wrapped.lines().count() >= 4);
        assert!(wrapped.lines().all(|l| l.chars().count() <= 42));
        assert_eq!(wrapped.split_whitespace().count(), 27);
    }

    #[test]
    fn wrap_text_never_splits_a_long_word() {
        let long = "x".repeat(50);
        assert_eq!(wrap_text(&long, 42), long);
        let wrapped = wrap_text(&format!("short {long} tail"), 42);
        assert!(wrapped.lines().any(|l| l == long));
        assert_eq!(wrapped.split_whitespace().count(), 3);
    }

    #[test]
    fn wrap_text_counts_characters_not_bytes() {
        let arabic = "المعالج هو عقل الحاسوب ".repeat(3);
        let arabic = arabic.trim();
        assert!(
            arabic.len() > 42 * 2,
            "bytes exceed two lines but chars do not"
        );
        let wrapped = wrap_text(arabic, 42);
        assert_eq!(wrapped.lines().count(), 2);
        assert!(wrapped.lines().all(|l| l.chars().count() <= 42));
    }

    // ── group_into_cues ──

    #[test]
    fn hand_made_captions_keep_their_exact_durations() {
        let cues = cues_from(MANUAL_EN);
        assert_valid(&cues);
        assert_eq!(cues.len(), 3);
        // The first caption lasts 2 s, then 6 s of silence: it must not be
        // stretched to fill the gap.
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (1000, 3000));
        assert_eq!((cues[1].start_ms, cues[1].end_ms), (9000, 11500));
        assert_eq!((cues[2].start_ms, cues[2].end_ms), (12000, 13500));
        assert_eq!(
            cues[1].text.lines().count(),
            2,
            "50 characters wrap to two lines"
        );
        assert_eq!(cues[2].text, "[Applause]");
    }

    #[test]
    fn overlapping_auto_captions_never_overlap_in_the_output() {
        let cues = cues_from(AUTO_OVERLAP_EN);
        assert_valid(&cues);
        let got: Vec<(i64, i64, &str)> = cues
            .iter()
            .map(|c| (c.start_ms, c.end_ms, c.text.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (160, 2670, "what is a cpu"),
                (2680, 5280, "the central processing unit"),
                (5290, 11290, "or cpu is the brain of the computer"),
            ]
        );
    }

    #[test]
    fn growing_captions_become_sentences_without_repeated_words() {
        let cues = cues_from(GROWING_EN);
        assert_valid(&cues);
        let got: Vec<(i64, i64, &str)> = cues
            .iter()
            .map(|c| (c.start_ms, c.end_ms, c.text.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (1000, 2990, "hello everyone welcome."),
                (3000, 5700, "today we will learn"),
            ]
        );
    }

    #[test]
    fn growing_captions_are_cut_at_the_word_limit() {
        let events: Vec<Event> = (0..20)
            .map(|i| ev(i * 100, None, &format!("w{}", i + 1)))
            .collect();
        let cues = group_into_cues(events);
        assert_valid(&cues);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text.split_whitespace().count(), MAX_WORDS);
        assert_eq!(cues[1].text.split_whitespace().count(), 20 - MAX_WORDS);
        assert_eq!((cues[1].start_ms, cues[1].end_ms), (1500, 3400));
    }

    #[test]
    fn growing_captions_are_cut_at_the_duration_limit() {
        let events: Vec<Event> = (0..8)
            .map(|i| ev(i * 1000, None, &format!("w{}", i + 1)))
            .collect();
        let cues = group_into_cues(events);
        assert_valid(&cues);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text.split_whitespace().count(), 7);
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (0, 6990));
        assert_eq!(cues[1].text, "w8");
    }

    #[test]
    fn trusted_and_growing_events_can_be_mixed() {
        let cues = group_into_cues(vec![
            ev(0, None, "hello"),
            ev(500, None, "there"),
            ev(4000, Some(6000), "A complete line"),
        ]);
        assert_valid(&cues);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "hello there");
        assert_eq!(
            cues[0].end_ms, 3990,
            "the pending buffer ends before the next line"
        );
        assert_eq!(cues[1].text, "A complete line");
    }

    #[test]
    fn simultaneous_lines_are_merged_into_one_cue() {
        let cues = group_into_cues(vec![
            ev(1000, Some(3000), "- Hello there"),
            ev(1000, Some(3000), "- Hi"),
        ]);
        assert_valid(&cues);
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "- Hello there - Hi");
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (1000, 3000));
    }

    #[test]
    fn out_of_order_events_are_sorted_first() {
        let cues = group_into_cues(vec![
            ev(5000, Some(7000), "second"),
            ev(1000, Some(3000), "first"),
        ]);
        assert_valid(&cues);
        assert_eq!(cues[0].text, "first");
        assert_eq!(cues[1].text, "second");
        assert_eq!(cues[1].end_ms, 7000);
    }

    #[test]
    fn missing_or_tiny_durations_still_show_for_a_readable_time() {
        let zero = group_into_cues(vec![ev(1000, Some(1000), "no duration")]);
        assert_eq!((zero[0].start_ms, zero[0].end_ms), (1000, 2500));
        let tiny = group_into_cues(vec![ev(1000, Some(1030), "flash")]);
        assert_eq!((tiny[0].start_ms, tiny[0].end_ms), (1000, 2000));
        let long = group_into_cues(vec![ev(0, Some(60_000), "very long")]);
        assert_eq!(long[0].end_ms, MAX_CUE_DUR);
        assert_valid(&zero);
        assert_valid(&tiny);
        assert_valid(&long);
    }

    #[test]
    fn markup_is_stripped_from_trusted_events() {
        let cues = group_into_cues(vec![ev(0, Some(2000), "<i>hello</i> <c>world</c>")]);
        assert_eq!(cues[0].text, "hello world");
    }

    #[test]
    fn arabic_captions_survive_untouched() {
        let cues = cues_from(MANUAL_AR);
        assert_valid(&cues);
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].text, "ما هو المعالج؟");
        assert_eq!(cues[1].text, "المعالج هو عقل الحاسوب");
    }

    #[test]
    fn empty_input_gives_no_cues() {
        assert!(group_into_cues(Vec::new()).is_empty());
        assert!(group_into_cues(vec![ev(0, Some(1000), "<c></c>")]).is_empty());
    }

    // ── process_json3 ──

    #[test]
    fn process_json3_reads_a_file_and_reports_problems() {
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/manual_en.json3"
        );
        let cues = process_json3(fixture).expect("fixture should parse");
        assert_eq!(cues.len(), 3);

        assert!(process_json3("/definitely/not/here.json3").is_err());

        let empty = std::env::temp_dir().join("subtitleify_empty_events_test.json3");
        std::fs::write(&empty, br#"{"events":[]}"#).unwrap();
        let err = process_json3(empty.to_str().unwrap()).unwrap_err();
        assert!(err.to_string().contains("No events"));
        let _ = std::fs::remove_file(empty);
    }
}
