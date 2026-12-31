// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Line wrapping for subtitle text.

use std::ops::Range;

/// Wraps `text` into balanced lines of at most `max_chars` characters,
/// breaking only between words. Text that already fits is returned on one
/// line. The fewest lines that fit are used, and the words are spread so the
/// lines come out about the same width (no short orphan on the last line).
/// A single word longer than `max_chars` is never split. Characters are
/// counted, not bytes, so Arabic and other non-ASCII text wraps correctly.
pub fn wrap_text(text: &str, max_chars: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return String::new();
    }

    let lengths: Vec<usize> = words.iter().map(|word| word.chars().count()).collect();
    let total_width = lengths.iter().sum::<usize>() + words.len() - 1;
    if total_width <= max_chars {
        return words.join(" ");
    }

    let line_count = fewest_lines(&lengths, max_chars);
    match balanced_lines(&lengths, line_count, max_chars) {
        Some(lines) => lines
            .into_iter()
            .map(|range| words[range].join(" "))
            .collect::<Vec<_>>()
            .join("\n"),
        // Only reachable when no split respects the limit at all.
        None => words.join(" "),
    }
}

/// How many lines [`wrap_text`] needs for `text` at `max_chars` per line: 0 for
/// no words at all, and at least 1 otherwise (a single word longer than
/// `max_chars` still takes one line of its own).
pub fn line_count(text: &str, max_chars: usize) -> usize {
    let lengths: Vec<usize> = text
        .split_whitespace()
        .map(|word| word.chars().count())
        .collect();
    if lengths.is_empty() {
        0
    } else {
        fewest_lines(&lengths, max_chars)
    }
}

/// The fewest lines that can hold words of the given `lengths` (greedy fill).
fn fewest_lines(lengths: &[usize], max_chars: usize) -> usize {
    let mut lines = 1;
    let mut current = lengths[0];
    for &length in &lengths[1..] {
        if current + 1 + length <= max_chars {
            current += 1 + length;
        } else {
            lines += 1;
            current = length;
        }
    }
    lines
}

/// Splits the words into exactly `lines` consecutive ranges, minimising how
/// far each line's width strays from the ideal (average) width. A range may
/// exceed `max_chars` only when it is a single, unbreakable word. `None` if
/// the words cannot be split into that many lines.
fn balanced_lines(lengths: &[usize], lines: usize, max_chars: usize) -> Option<Vec<Range<usize>>> {
    let n = lengths.len();
    let mut prefix = vec![0usize; n + 1];
    for (k, &length) in lengths.iter().enumerate() {
        prefix[k + 1] = prefix[k] + length;
    }
    // Width of words `i..j` joined with single spaces.
    let width = |i: usize, j: usize| prefix[j] - prefix[i] + (j - i - 1);
    let ideal = width(0, n) as f64 / lines as f64;

    // best[l][j]: lowest cost of laying out the first `j` words on `l` lines;
    // cut[l][j]: where the last of those lines starts.
    let mut best = vec![vec![f64::INFINITY; n + 1]; lines + 1];
    let mut cut = vec![vec![0usize; n + 1]; lines + 1];
    best[0][0] = 0.0;
    for l in 1..=lines {
        for j in l..=n {
            for i in (l - 1)..j {
                if best[l - 1][i].is_infinite() {
                    continue;
                }
                let line_width = width(i, j);
                if line_width > max_chars && j - i > 1 {
                    continue;
                }
                let deviation = line_width as f64 - ideal;
                let cost = best[l - 1][i] + deviation * deviation;
                if cost < best[l][j] {
                    best[l][j] = cost;
                    cut[l][j] = i;
                }
            }
        }
    }
    if best[lines][n].is_infinite() {
        return None;
    }

    let mut ranges = Vec::with_capacity(lines);
    let mut end = n;
    for l in (1..=lines).rev() {
        let start = cut[l][end];
        ranges.push(start..end);
        end = start;
    }
    ranges.reverse();
    Some(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_count_matches_what_wrap_text_produces() {
        for text in [
            "",
            "short",
            "exactly forty-two characters in this line!",
            "a text that is certainly longer than a single line of forty-two characters",
            "word ".repeat(60).trim(),
        ] {
            let produced = wrap_text(text, 42).lines().count();
            assert_eq!(line_count(text, 42), produced, "{text:?}");
        }
    }

    #[test]
    fn a_word_longer_than_the_limit_still_takes_one_line() {
        assert_eq!(
            line_count(
                "https://example.com/a/very/long/address/that/cannot/break",
                20
            ),
            1
        );
    }

    #[test]
    fn wrap_text_leaves_short_text_alone() {
        assert_eq!(wrap_text("short text", 42), "short text");
        let exactly_42 = "a".repeat(20) + " " + &"b".repeat(21);
        assert_eq!(exactly_42.chars().count(), 42);
        assert_eq!(wrap_text(&exactly_42, 42), exactly_42);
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
}
