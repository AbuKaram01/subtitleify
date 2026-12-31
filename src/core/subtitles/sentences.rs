// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Whole-sentence cues out of YouTube's auto-generated captions.
//!
//! YouTube displays auto-generated captions as short rolling lines of a few
//! words each, and the json3 events are exactly those lines — a sentence
//! typically spans three or four of them and starts or ends in the middle of
//! one. Cutting one cue per event therefore gives cues that are hard to read
//! in context. This module throws the lines away and rebuilds the cues from
//! the individual words, which json3 does time:
//!
//! 1. **Runs.** The words are cut into runs at the ends of sentences
//!    (`. ? ! … ؟`) and at long pauses in the speech. A very short sentence
//!    is kept together with the one after it, and a pause only ends a run
//!    once it has some substance — so "Okay." is not a cue of its own.
//!    Pauses matter because many transcripts, Arabic ones in particular,
//!    carry no punctuation at all, and speakers do pause between sentences.
//!    A silence of a second and a half always ends a run, so a lone word
//!    before a pause is not glued to the sentence that comes after it.
//!    A new speaker — YouTube writes `>>` before what they say — always starts
//!    a run, however short the one before it was, so two people never share a
//!    cue.
//! 2. **Splitting.** A run that does not fit on [`MAX_CUE_LINES`] lines (or
//!    lasts longer than [`MAX_CUE_MS`]) is cut into the fewest pieces that
//!    do, as evenly as possible, preferring to cut after a sentence end, a
//!    comma or a pause.
//! 3. **Timing.** A cue starts with its first word and ends shortly after its
//!    last (json3 gives no word end times), or when its line ends if the
//!    words of that line were not timed individually.
//!
//! Nothing in here knows about a particular language: only the punctuation
//! of the major scripts, the timing of the words and the length of the text
//! are looked at — no word lists, no abbreviations.

use regex::Regex;
use std::ops::Range;
use std::sync::OnceLock;

use super::types::{SubCue, TimedWord};
use super::wrap::{line_count, wrap_text};

// ── limits ────────────────────────────────────────────────────────────────────

/// Longest subtitle line, in characters — the common 42-column convention.
const MAX_LINE_CHARS: usize = 42;
/// A cue never needs more lines than this on screen.
const MAX_CUE_LINES: usize = 2;
/// A cue never spans more than this (ms) from its first word to its last.
const MAX_CUE_MS: i64 = 7_000;

/// A sentence that takes less than this long (ms) to say is kept together
/// with the next one, unless a long pause follows it. Time is used, not
/// length, because how much text fits in a second depends on the script.
const MIN_SENTENCE_MS: i64 = 1_500;
/// A pause this long (ms) between two words is a boundary in the speech.
const LONG_PAUSE_MS: i64 = 1_000;
/// A silence this long (ms) always ends a run, however short the run is:
/// a word followed by that much silence stands alone, and one cue should not
/// stay on screen through the silence, showing words that are not said yet.
const SILENCE_MS: i64 = 1_500;
/// A shorter long pause ends a run only once the run has taken at least this
/// long (ms) to say.
const MIN_PAUSE_RUN_MS: i64 = 2_500;
/// A pause this long (ms) is a mild hint for where to split a long run.
const SHORT_PAUSE_MS: i64 = 600;

// ── how attractive a place to split a long run is ─────────────────────────────
// Expressed in characters: a split point is judged by how far the piece it
// ends is from the ideal length, minus the bonuses and plus the penalties.

const SENTENCE_END_BONUS: i64 = 30;
const CLAUSE_END_BONUS: i64 = 14;
const LONG_PAUSE_BONUS: i64 = 16;
const SHORT_PAUSE_BONUS: i64 = 8;

/// A cue is shown for at least this long (ms) when there is room for it.
const MIN_DISPLAY_MS: i64 = 1_000;
/// Gap (ms) kept between a cue's end and the next cue's start.
const CUE_GAP_MS: i64 = 10;
/// Cues starting closer together than this (ms) are merged into one.
const MIN_CUE_SPACING_MS: i64 = 100;

/// What YouTube writes before the first words of a new speaker.
const SPEAKER_CHANGE: &str = ">>";
/// To give the previous speaker's cue time to be read, the cue of a new
/// speaker may start up to this much later (ms) than they began speaking.
const MAX_TURN_DELAY_MS: i64 = 800;

/// A word is assumed to take at least this long (ms) to say…
const MIN_WORD_MS: i64 = 450;
/// …and this much more for each of its characters.
const WORD_MS_PER_CHAR: i64 = 70;

/// What ends a sentence in the major scripts: the Latin `. ! ?` and the
/// ellipsis, Arabic and Urdu `؟ ۔`, the Devanagari `। ॥`, Armenian `։`,
/// Ethiopic `።`, Myanmar `။`, Khmer `។`, the CJK `。 ！ ？ ．｡` and a few
/// combined marks.
const SENTENCE_ENDS: &[char] = &[
    '.', '!', '?', '…', '‼', '⁇', '⁈', '⁉', '؟', '۔', '।', '॥', '։', '።', '။', '។', '。', '！',
    '？', '．', '｡',
];

/// What ends a clause: commas, semicolons and colons of the same scripts.
const CLAUSE_ENDS: &[char] = &[',', ';', ':', '،', '؛', '、', '，', '；', '：'];

/// Quotes and brackets that may close a sentence after its punctuation.
const CLOSERS: &[char] = &[
    '"', '\'', '”', '’', '»', ')', ']', '}', '」', '』', '）', '】', '》', '〉',
];

// ── building the cues ─────────────────────────────────────────────────────────

/// Rebuilds the transcript `words` into cues of whole sentences (or as much
/// of one as fits on screen).
pub fn build_cues(words: Vec<TimedWord>) -> Vec<SubCue> {
    let words = prepare(words);

    let mut cues = Vec::new();
    for run in find_runs(&words) {
        for piece in split_run(&words, run) {
            cues.push(cue_from(&words[piece]));
        }
    }
    finalize_cues(cues)
}

/// The words without markup or empty tokens, in the order of the file.
///
/// The file lists the lines in the order they are spoken, which is not always
/// the order of the times of their words: a line that has a duration but no
/// word times gets guessed ones (see `event_timed_words`) that can run into
/// the next line. Sorting by those times would shuffle the two lines
/// together, so the order of the file is kept.
///
/// YouTube sometimes repeats the speaker marker (once for a sound tag such as
/// `[music]`, once for the words); only the last of a row of markers is kept.
fn prepare(words: Vec<TimedWord>) -> Vec<TimedWord> {
    let mut cleaned = words
        .into_iter()
        .filter_map(|word| clean_word(&word.text).map(|text| TimedWord { text, ..word }))
        .peekable();

    let mut prepared = Vec::new();
    while let Some(word) = cleaned.next() {
        let marker_followed_by_marker = is_speaker_change(&word.text)
            && cleaned
                .peek()
                .is_some_and(|next| is_speaker_change(&next.text));
        if !marker_followed_by_marker {
            prepared.push(word);
        }
    }
    prepared
}

/// Cuts the transcript into runs: stretches of speech that end at the end of
/// a sentence, at a long pause or before a new speaker. See the module
/// documentation.
fn find_runs(words: &[TimedWord]) -> Vec<Range<usize>> {
    let mut runs = Vec::new();
    let mut start = 0;

    for (index, word) in words.iter().enumerate() {
        let Some(next) = words.get(index + 1) else {
            break;
        };

        let spoken_ms = word.start_ms - words[start].start_ms + speaking_time_ms(&word.text);
        let pause_ms = next.start_ms - word.start_ms;
        let long_pause = pause_ms >= LONG_PAUSE_MS;
        let silence = silence_after_ms(word, next) >= SILENCE_MS;
        let sentence_boundary =
            is_sentence_end(&word.text) && (spoken_ms >= MIN_SENTENCE_MS || long_pause);
        let pause_boundary = long_pause && spoken_ms >= MIN_PAUSE_RUN_MS;

        let new_speaker_next = is_speaker_change(&next.text);

        if sentence_boundary || pause_boundary || silence || new_speaker_next {
            runs.push(start..index + 1);
            start = index + 1;
        }
    }

    if start < words.len() {
        runs.push(start..words.len());
    }
    runs
}

/// Cuts a run into pieces that each fit on screen, as evenly as it can.
fn split_run(words: &[TimedWord], run: Range<usize>) -> Vec<Range<usize>> {
    let mut pieces = Vec::new();
    let mut start = run.start;

    while start < run.end {
        if fits_on_screen(&words[start..run.end]) {
            pieces.push(start..run.end);
            break;
        }
        let cut = best_cut(words, start, run.end);
        pieces.push(start..cut);
        start = cut;
    }
    pieces
}

/// Whether `words` can be shown as one cue.
fn fits_on_screen(words: &[TimedWord]) -> bool {
    let (Some(first), Some(last)) = (words.first(), words.last()) else {
        return true;
    };
    last.start_ms - first.start_ms <= MAX_CUE_MS
        && line_count(&joined(words), MAX_LINE_CHARS) <= MAX_CUE_LINES
}

/// Where the piece that starts at `start` should end (exclusive), given that
/// the rest of the run, up to `end`, is too much for one cue: the most
/// attractive of the places where the piece still fits.
fn best_cut(words: &[TimedWord], start: usize, end: usize) -> usize {
    let remaining_chars = char_count(&words[start..end]);
    let remaining_ms = words[end - 1].start_ms - words[start].start_ms;
    let capacity = MAX_LINE_CHARS * MAX_CUE_LINES;
    let pieces_needed = remaining_chars
        .div_ceil(capacity)
        .max(usize::try_from(remaining_ms / MAX_CUE_MS + 1).unwrap_or(2))
        .max(2);
    let ideal_chars = (remaining_chars / pieces_needed) as i64;

    let mut best: Option<(i64, usize)> = None;
    for cut in (start + 1)..end {
        // The first word is always allowed, however long: a piece needs one.
        if cut > start + 1 && !fits_on_screen(&words[start..cut]) {
            break;
        }
        let score = cut_score(words, start, cut, ideal_chars);
        // On a tie the longer piece wins.
        if best.is_none_or(|(best_score, _)| score <= best_score) {
            best = Some((score, cut));
        }
    }
    best.map_or(start + 1, |(_, cut)| cut)
}

/// How good it is to end a piece at `cut` (exclusive); lower is better.
fn cut_score(words: &[TimedWord], start: usize, cut: usize, ideal_chars: i64) -> i64 {
    let last = &words[cut - 1];
    let next = &words[cut];

    let piece_chars = char_count(&words[start..cut]) as i64;
    let mut score = (piece_chars - ideal_chars).abs();

    if is_sentence_end(&last.text) {
        score -= SENTENCE_END_BONUS;
    } else if ends_clause(&last.text) {
        score -= CLAUSE_END_BONUS;
    }

    let pause = next.start_ms - last.start_ms;
    if pause >= LONG_PAUSE_MS {
        score -= LONG_PAUSE_BONUS;
    } else if pause >= SHORT_PAUSE_MS {
        score -= SHORT_PAUSE_BONUS;
    }

    score
}

/// The cue for `words`: from the first word to shortly after the last.
fn cue_from(words: &[TimedWord]) -> SubCue {
    let first = &words[0];
    let last = &words[words.len() - 1];

    let spoken_end_ms = last
        .end_hint_ms
        .unwrap_or_else(|| last.start_ms + speaking_time_ms(&last.text));

    SubCue {
        index: 0,
        start_ms: first.start_ms,
        end_ms: spoken_end_ms.max(first.start_ms + MIN_DISPLAY_MS),
        text: joined(words),
    }
}

/// A rough guess how long saying `word` takes.
fn speaking_time_ms(word: &str) -> i64 {
    (WORD_MS_PER_CHAR * word.chars().count() as i64).max(MIN_WORD_MS)
}

/// How long (ms) the silence between `word` and `next` is, for the rule that a
/// silence always ends a run.
///
/// The words of a line that json3 gave no word times for only have guessed
/// start times, spread over the line: the gap between two of them is nothing
/// the speaker did, and a slow line of two words would be cut in half. For
/// such a line the silence is what lies between its end and the next word.
fn silence_after_ms(word: &TimedWord, next: &TimedWord) -> i64 {
    match word.end_hint_ms {
        Some(line_end_ms) => next.start_ms - line_end_ms,
        None => next.start_ms - word.start_ms,
    }
}

// ── reading the words ─────────────────────────────────────────────────────────

fn joined(words: &[TimedWord]) -> String {
    words
        .iter()
        .map(|word| word.text.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Characters in `words` when joined with single spaces.
fn char_count(words: &[TimedWord]) -> usize {
    let letters: usize = words.iter().map(|word| word.text.chars().count()).sum();
    letters + words.len().saturating_sub(1)
}

/// `word` without the quotes and brackets that may close a sentence after its
/// punctuation: `end.")` → `end.`
fn without_closers(word: &str) -> &str {
    word.trim_end_matches(CLOSERS)
}

/// Whether `word` marks the start of what a new speaker says.
fn is_speaker_change(word: &str) -> bool {
    word.starts_with(SPEAKER_CHANGE)
}

fn is_sentence_end(word: &str) -> bool {
    without_closers(word).ends_with(SENTENCE_ENDS)
}

/// Whether `word` ends with a comma, semicolon or colon.
fn ends_clause(word: &str) -> bool {
    without_closers(word).ends_with(CLAUSE_ENDS)
}

// ── cleaning up ───────────────────────────────────────────────────────────────

/// Strips HTML tags from a single word and trims it. Returns `None` if
/// nothing is left, so callers can drop empty tokens with `filter_map`.
fn clean_word(word: &str) -> Option<String> {
    static HTML_TAG: OnceLock<Regex> = OnceLock::new();
    let html_tag = HTML_TAG.get_or_init(|| Regex::new(r"<[^>]+>").expect("valid regex"));

    let stripped = html_tag.replace_all(word, "");
    let trimmed = stripped.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Tidies a list of freshly built cues with [`normalize_cues`] and numbers
/// them 1..n — the last step of every way of building cues.
fn finalize_cues(cues: Vec<SubCue>) -> Vec<SubCue> {
    let mut cues = normalize_cues(cues);
    for (position, cue) in cues.iter_mut().enumerate() {
        cue.index = position + 1;
    }
    cues
}

/// Final tidy-up of the cue list, so whatever the input looked like the
/// output is always valid and comfortable to read or edit:
/// - cues are in start order;
/// - cues starting less than [`MIN_CUE_SPACING_MS`] apart (two lines shown
///   at the same moment, or a long caption split inside one event) are
///   merged into one — except that the cue of a new speaker is never merged
///   into the previous speaker's;
/// - a new speaker's cue starts after the previous cue has had time to be
///   read (see [`keep_speaker_turns_apart`]);
/// - no cue overlaps the next one: each ends [`CUE_GAP_MS`] before it;
/// - every cue's text is wrapped to [`MAX_LINE_CHARS`] per line.
fn normalize_cues(mut cues: Vec<SubCue>) -> Vec<SubCue> {
    cues.sort_by_key(|cue| cue.start_ms);

    let mut merged: Vec<SubCue> = Vec::with_capacity(cues.len());
    for cue in cues {
        match merged.last_mut() {
            Some(previous)
                if cue.start_ms - previous.start_ms < MIN_CUE_SPACING_MS
                    && !is_speaker_change(&cue.text) =>
            {
                previous.text.push(' ');
                previous.text.push_str(&cue.text);
                previous.end_ms = previous.end_ms.max(cue.end_ms);
            }
            _ => merged.push(cue),
        }
    }

    keep_speaker_turns_apart(&mut merged);

    let start_times: Vec<i64> = merged.iter().map(|cue| cue.start_ms).collect();
    for (position, cue) in merged.iter_mut().enumerate() {
        if let Some(next_start_ms) = start_times.get(position + 1) {
            cue.end_ms = cue.end_ms.min(next_start_ms - CUE_GAP_MS);
        }
        if cue.end_ms <= cue.start_ms {
            cue.end_ms = cue.start_ms + 1;
        }
        cue.text = wrap_text(&cue.text, MAX_LINE_CHARS);
    }
    merged
}

/// Makes sure the cue of a new speaker does not cut the previous cue short.
///
/// YouTube's lines for two speakers often start almost together (a sound tag
/// and the words that follow it, or a quick "Yes." and its answer), which
/// would leave the first cue on screen for a fraction of a second. The cue of
/// a new speaker therefore starts at least [`MIN_DISPLAY_MS`] after the
/// previous cue started — but no more than [`MAX_TURN_DELAY_MS`] later than it
/// really did, so a run of quick replies cannot drift away from the audio. The
/// cues stay in order, in any case.
fn keep_speaker_turns_apart(cues: &mut [SubCue]) {
    for position in 1..cues.len() {
        let previous_start_ms = cues[position - 1].start_ms;
        let cue = &mut cues[position];

        let mut start_ms = cue.start_ms;
        if is_speaker_change(&cue.text) {
            let earliest_ms = previous_start_ms + MIN_DISPLAY_MS + CUE_GAP_MS;
            if start_ms < earliest_ms {
                start_ms = earliest_ms.min(start_ms + MAX_TURN_DELAY_MS);
            }
        }
        start_ms = start_ms.max(previous_start_ms + MIN_CUE_SPACING_MS);

        if start_ms != cue.start_ms {
            cue.start_ms = start_ms;
            cue.end_ms = cue.end_ms.max(start_ms + MIN_DISPLAY_MS);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::subtitles::wrap::line_count;

    /// `text` as words spoken `step_ms` apart from `start_ms` on.
    fn spoken(text: &str, start_ms: i64, step_ms: i64) -> Vec<TimedWord> {
        text.split_whitespace()
            .zip(0..)
            .map(|(word, position)| TimedWord {
                start_ms: start_ms + position * step_ms,
                text: word.to_string(),
                end_hint_ms: None,
            })
            .collect()
    }

    /// The sentences as one transcript: each starts `pause_ms` after the
    /// previous one's last word (words within a sentence are 300 ms apart).
    fn transcript(sentences: &[&str], pause_ms: i64) -> Vec<TimedWord> {
        let mut words = Vec::new();
        let mut at = 0;
        for sentence in sentences {
            let part = spoken(sentence, at, 300);
            at = part.last().map_or(at, |word| word.start_ms) + pause_ms;
            words.extend(part);
        }
        words
    }

    fn texts(cues: &[SubCue]) -> Vec<String> {
        cues.iter().map(|cue| cue.text.replace('\n', " ")).collect()
    }

    /// Properties every result must have, whatever the input.
    fn assert_valid(cues: &[SubCue]) {
        for (k, cue) in cues.iter().enumerate() {
            assert_eq!(cue.index, k + 1);
            assert!(cue.end_ms > cue.start_ms, "{cue:?}");
            assert!(
                line_count(&cue.text.replace('\n', " "), MAX_LINE_CHARS) <= MAX_CUE_LINES
                    || !cue.text.contains(' '),
                "too many lines: {cue:?}"
            );
            assert!(cue.text.lines().count() <= MAX_CUE_LINES, "{cue:?}");
            if let Some(next) = cues.get(k + 1) {
                assert!(cue.end_ms < next.start_ms, "{cue:?} overlaps {next:?}");
            }
        }
    }

    // ── runs ──

    #[test]
    fn each_sentence_becomes_one_cue() {
        let cues = build_cues(transcript(
            &[
                "Inside every computer is a processor.",
                "It does billions of calculations every second.",
                "Let us see how it works.",
            ],
            400,
        ));

        assert_eq!(
            texts(&cues),
            [
                "Inside every computer is a processor.",
                "It does billions of calculations every second.",
                "Let us see how it works.",
            ]
        );
        assert_valid(&cues);
    }

    #[test]
    fn a_sentence_can_span_what_used_to_be_several_caption_lines() {
        let cues = build_cues(transcript(
            &["So today we are going to talk about how processors actually work."],
            0,
        ));
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text.lines().count(), 2, "wrapped over two lines");
    }

    #[test]
    fn a_very_short_sentence_joins_the_next_one() {
        let cues = build_cues(transcript(&["Okay.", "So now we start the lesson."], 400));
        assert_eq!(texts(&cues), ["Okay. So now we start the lesson."]);
    }

    #[test]
    fn a_very_short_sentence_before_a_long_pause_stays_alone() {
        let cues = build_cues(transcript(&["Okay.", "So now we start the lesson."], 1_500));
        assert_eq!(texts(&cues), ["Okay.", "So now we start the lesson."]);
    }

    #[test]
    fn sentence_ends_are_recognised_in_many_scripts() {
        for word in [
            "end.",
            "end!",
            "end?",
            "wait…",
            "end.\"",
            "(done!)",
            "ماذا؟",
            "ختم۔",
            "समाप्त।",
            "ավարտ։",
            "ተጠናቀቀ።",
            "ပြီးပါပြီ။",
            "จบ។",
            "终于。",
            "什么？",
            "好！",
        ] {
            assert!(is_sentence_end(word), "{word}");
        }
        for word in ["3.5", "word,", "plain", "،"] {
            assert!(!is_sentence_end(word), "{word}");
        }
    }

    #[test]
    fn clause_ends_are_recognised_in_many_scripts() {
        for word in [
            "so,",
            "so;",
            "so:",
            "ثم،",
            "ثم؛",
            "然后、",
            "然后，",
            "然后；",
            "然后：",
        ] {
            assert!(ends_clause(word), "{word}");
        }
        assert!(!ends_clause("so"));
    }

    // ── pauses instead of punctuation ──

    #[test]
    fn without_punctuation_a_long_pause_ends_the_cue() {
        let mut words = spoken("this is the first thing that we want to say", 0, 300);
        words.extend(spoken("and this is another thing that follows", 4_000, 300));

        let cues = build_cues(words);

        assert_eq!(
            texts(&cues),
            [
                "this is the first thing that we want to say",
                "and this is another thing that follows",
            ]
        );
    }

    #[test]
    fn a_pause_does_not_cut_a_run_that_is_still_tiny() {
        let mut words = spoken("well you see", 0, 300);
        words.extend(spoken("it works like this", 1_800, 300));

        assert_eq!(build_cues(words).len(), 1);
    }

    #[test]
    fn a_lone_word_before_a_pause_of_a_second_and_a_half_stands_alone() {
        let mut words = spoken("okay", 0, 300);
        words.extend(spoken("so here is how it works", 2_000, 300));

        let cues = build_cues(words);

        assert_eq!(texts(&cues), ["okay", "so here is how it works"]);
        assert!(cues[1].start_ms >= 2_000);
    }

    #[test]
    fn a_slow_line_without_word_times_is_not_cut_in_the_middle() {
        // Two words on one caption line lasting seven seconds: their guessed
        // times are 3.5 s apart, which is not a silence in the speech.
        let json = br#"{"events":[
            {"tStartMs":1000,"dDurationMs":7000,"segs":[{"utf8":"hello world"}]}
        ]}"#;

        let cues = build_cues(crate::core::subtitles::json3::parse_words(json).unwrap());

        assert_eq!(texts(&cues), ["hello world"]);
    }

    #[test]
    fn the_silence_belongs_between_the_cues_not_inside_the_next_one() {
        // A short address after a long silence stays with what follows it.
        let mut words = spoken("yes please do come in", 0, 300);
        words.extend(spoken("sir", 30_000, 300));
        words.extend(spoken("good evening to you", 31_200, 300));

        let cues = build_cues(words);

        assert_eq!(
            texts(&cues),
            ["yes please do come in", "sir good evening to you"]
        );
        assert!(cues[1].start_ms >= 30_000);
    }

    // ── splitting long runs ──

    #[test]
    fn a_long_sentence_is_split_evenly_at_a_comma() {
        let cues = build_cues(transcript(
            &[
                "Now that we have uncovered the design inside every processor, \
               it is important to note that there are many layers of complexity in between.",
            ],
            0,
        ));

        assert_eq!(cues.len(), 2);
        assert!(
            cues[0].text.replace('\n', " ").ends_with("processor,"),
            "{cues:?}"
        );
        assert_valid(&cues);
    }

    #[test]
    fn long_unpunctuated_speech_is_cut_into_cues_that_fit() {
        let text = "word ".repeat(300);
        let cues = build_cues(spoken(text.trim(), 0, 350));

        assert!(cues.len() > 10);
        assert_valid(&cues);
    }

    #[test]
    fn a_cue_never_lasts_longer_than_the_limit() {
        // Slow speech: 600 ms per word.
        let cues = build_cues(spoken(
            "one two three four five six seven eight nine ten eleven twelve",
            0,
            1_200,
        ));
        for cue in &cues {
            assert!(
                cue.end_ms - cue.start_ms <= MAX_CUE_MS + MIN_WORD_MS + 500,
                "{cue:?}"
            );
        }
        assert!(cues.len() >= 2);
    }

    #[test]
    fn a_word_longer_than_the_line_still_gets_a_cue() {
        let url = "https://example.com/a/very/long/address/that/cannot/be/broken/anywhere";
        let cues = build_cues(spoken(&format!("see {url} now"), 0, 300));
        assert!(!cues.is_empty());
        assert!(texts(&cues).join(" ").contains(url));
    }

    // ── cleaning up ──

    fn cue_at(start_ms: i64, end_ms: i64, text: &str) -> SubCue {
        SubCue {
            index: 0,
            start_ms,
            end_ms,
            text: text.to_string(),
        }
    }

    #[test]
    fn cues_starting_almost_together_become_one() {
        let cues = finalize_cues(vec![
            cue_at(1_000, 3_000, "- Hello there"),
            cue_at(1_050, 3_000, "- Hi"),
        ]);
        assert_eq!(cues.len(), 1);
        assert_eq!(cues[0].text, "- Hello there - Hi");
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (1_000, 3_000));
    }

    #[test]
    fn a_cue_that_runs_into_the_next_is_cut_short_of_it() {
        let cues = finalize_cues(vec![
            cue_at(0, 5_000, "first"),
            cue_at(2_000, 4_000, "second"),
        ]);
        assert_eq!(cues[0].end_ms, 2_000 - CUE_GAP_MS);
    }

    #[test]
    fn a_cue_always_ends_after_it_starts() {
        let cues = finalize_cues(vec![
            cue_at(1_000, 900, "backwards"),
            cue_at(1_005, 2_000, "after"),
        ]);
        assert!(cues.iter().all(|cue| cue.end_ms > cue.start_ms), "{cues:?}");
    }

    #[test]
    fn cues_are_numbered_from_one_in_time_order() {
        let cues = finalize_cues(vec![
            cue_at(5_000, 6_000, "later"),
            cue_at(1_000, 2_000, "earlier"),
        ]);
        let numbered: Vec<(usize, &str)> = cues
            .iter()
            .map(|cue| (cue.index, cue.text.as_str()))
            .collect();
        assert_eq!(numbered, [(1, "earlier"), (2, "later")]);
    }

    // ── speakers ──

    #[test]
    fn a_new_speaker_always_starts_a_new_cue_however_short_the_turns_are() {
        let cues = build_cues(transcript(&[">> Yes.", ">> No.", ">> Maybe so."], 300));

        assert_eq!(texts(&cues), [">> Yes.", ">> No.", ">> Maybe so."]);
        for pair in cues.windows(2) {
            assert!(pair[0].end_ms < pair[1].start_ms, "{pair:?}");
        }
    }

    #[test]
    fn speakers_are_kept_apart_without_any_punctuation() {
        let cues = build_cues(spoken(
            ">> that is what I think >> no it is not >> well we will see",
            0,
            300,
        ));
        assert_eq!(
            texts(&cues),
            [
                ">> that is what I think",
                ">> no it is not",
                ">> well we will see"
            ]
        );
    }

    #[test]
    fn what_comes_before_the_marker_is_not_glued_to_the_next_speaker() {
        let cues = build_cues(spoken("there is a sound >> then he said hello", 0, 300));
        assert_eq!(texts(&cues), ["there is a sound", ">> then he said hello"]);
    }

    #[test]
    fn the_same_speaker_carries_on_in_the_same_cue() {
        let cues = build_cues(transcript(&[">> Yes.", "I think so."], 300));
        assert_eq!(texts(&cues), [">> Yes. I think so."]);
    }

    #[test]
    fn a_marker_that_comes_twice_in_a_row_is_shown_once() {
        let words = spoken(">> >> hello there my friend", 0, 300);
        assert_eq!(texts(&build_cues(words)), [">> hello there my friend"]);
    }

    #[test]
    fn a_quick_reply_does_not_cut_the_previous_cue_to_a_flash() {
        // Two speakers whose lines start 120 ms apart.
        let mut words = spoken(">> mm", 1_000, 300);
        words.extend(spoken(">> I see what you mean", 1_120, 300));

        let cues = build_cues(words);

        assert_eq!(texts(&cues), [">> mm", ">> I see what you mean"]);
        assert!(cues[0].end_ms - cues[0].start_ms >= MIN_DISPLAY_MS - MAX_TURN_DELAY_MS);
        assert!(cues[1].start_ms - 1_120 <= MAX_TURN_DELAY_MS, "{cues:?}");
        assert!(cues[0].end_ms < cues[1].start_ms);
    }

    #[test]
    fn a_run_of_quick_replies_stays_in_order_and_close_to_the_audio() {
        let mut words = Vec::new();
        for (position, reply) in [">> a", ">> b", ">> c", ">> d", ">> e"].iter().enumerate() {
            words.extend(spoken(reply, 10_000 + position as i64 * 250, 100));
        }

        let cues = build_cues(words);

        assert_eq!(texts(&cues), [">> a", ">> b", ">> c", ">> d", ">> e"]);
        for (position, cue) in cues.iter().enumerate() {
            assert!(cue.end_ms > cue.start_ms, "{cue:?}");
            let spoken_at = 10_000 + position as i64 * 250;
            assert!(cue.start_ms - spoken_at <= MAX_TURN_DELAY_MS, "{cue:?}");
        }
        for pair in cues.windows(2) {
            assert!(pair[0].end_ms < pair[1].start_ms, "{pair:?}");
        }
    }

    #[test]
    fn the_cue_of_a_new_speaker_is_never_merged_into_the_previous_one() {
        let cues = finalize_cues(vec![
            cue_at(1_000, 2_500, ">> Hello there"),
            cue_at(1_050, 3_000, ">> Hi"),
        ]);
        assert_eq!(cues.len(), 2);
        assert!(cues[1].start_ms > cues[0].start_ms);
    }

    #[test]
    fn the_order_of_the_file_decides_when_guessed_word_times_run_into_the_next_line() {
        // The first line has a duration but no word times, so its second word
        // is guessed to come after the whole of the next line's first words.
        let json = br#"{"events":[
            {"tStartMs":1000,"dDurationMs":4000,"segs":[{"utf8":">> [snorts]"}]},
            {"tStartMs":1100,"dDurationMs":4000,"segs":[{"utf8":">> In"},{"utf8":" this","tOffsetMs":300},{"utf8":" diagram.","tOffsetMs":600}]}
        ]}"#;

        let cues = build_cues(crate::core::subtitles::json3::parse_words(json).unwrap());

        assert_eq!(texts(&cues), [">> [snorts]", ">> In this diagram."]);
        assert!(cues[0].end_ms < cues[1].start_ms);
    }

    // ── Arabic ──

    // ── timing ──

    #[test]
    fn a_cue_runs_from_its_first_word_to_shortly_after_its_last() {
        let cues = build_cues(transcript(
            &["First sentence goes right here.", "Second one follows."],
            3_000,
        ));

        assert_eq!(cues[0].start_ms, 0);
        let last_word_start = 4 * 300;
        assert!(
            cues[0].end_ms > last_word_start && cues[0].end_ms < last_word_start + 1_500,
            "{cues:?}"
        );
        assert_eq!(cues[1].start_ms, last_word_start + 3_000);
        assert_valid(&cues);
    }

    #[test]
    fn a_line_without_word_timing_ends_when_the_line_does() {
        let words = vec![
            TimedWord {
                start_ms: 1_000,
                text: "A".into(),
                end_hint_ms: Some(4_000),
            },
            TimedWord {
                start_ms: 2_000,
                text: "whole".into(),
                end_hint_ms: Some(4_000),
            },
            TimedWord {
                start_ms: 3_000,
                text: "sentence.".into(),
                end_hint_ms: Some(4_000),
            },
        ];
        let cues = build_cues(words);
        assert_eq!(cues.len(), 1);
        assert_eq!((cues[0].start_ms, cues[0].end_ms), (1_000, 4_000));
    }

    // ── cleaning ──

    #[test]
    fn markup_and_empty_tokens_are_dropped_but_sound_tags_stay() {
        let words = vec![
            TimedWord {
                start_ms: 0,
                text: "<c>hello</c>".into(),
                end_hint_ms: None,
            },
            TimedWord {
                start_ms: 300,
                text: "<c></c>".into(),
                end_hint_ms: None,
            },
            TimedWord {
                start_ms: 600,
                text: "[music]".into(),
                end_hint_ms: None,
            },
            TimedWord {
                start_ms: 900,
                text: "world.".into(),
                end_hint_ms: None,
            },
        ];
        assert_eq!(texts(&build_cues(words)), ["hello [music] world."]);
    }
}
