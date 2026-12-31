// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Language codes as YouTube spells them, translated for ffmpeg and for
//! display.
//!
//! YouTube attaches suffixes such as `-orig`, `-Hans` or `-419` that ISO 639
//! itself does not know, so only the base code before the first `-` is looked
//! up. The two-letter ISO 639-1 table is tried first, then the three-letter
//! ISO 639-3 one — some codes YouTube offers (`bho`, `ceb`, `haw`, …) exist
//! only in the latter.

use isolang::Language;

/// The language a YouTube code (`ar`, `ar-orig`, `zh-Hans`, …) stands for.
fn lookup(code: &str) -> Option<Language> {
    let base = base_code(code);
    Language::from_639_1(base).or_else(|| Language::from_639_3(base))
}

/// The part of `code` before any `-` variant suffix.
fn base_code(code: &str) -> &str {
    code.split('-').next().unwrap_or(code)
}

/// The three-letter code for `code`, as ffmpeg's track `language` metadata
/// wants it. Falls back to the base code when it is not recognised.
pub fn iso_code(code: &str) -> String {
    lookup(code).map_or_else(
        || base_code(code).to_string(),
        |language| language.to_639_3().to_string(),
    )
}

/// The English name for `code`, for track titles and the `languages` listing.
/// Falls back to `code` unchanged when it is not recognised.
pub fn display_name(code: &str) -> String {
    lookup(code).map_or_else(
        || code.to_string(),
        |language| language.to_name().to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_code_strips_youtube_variant_suffixes_first() {
        assert_eq!(iso_code("ar-orig"), "ara");
        assert_eq!(iso_code("zh-Hans"), "zho");
    }

    #[test]
    fn iso_code_falls_back_to_the_base_code_when_unknown() {
        assert_eq!(iso_code("xx-orig"), "xx");
    }

    #[test]
    fn codes_that_only_exist_in_iso_639_3_still_resolve() {
        // YouTube's auto-translate offers these; `from_639_1` alone misses them.
        assert_eq!(iso_code("bho"), "bho");
        assert_eq!(display_name("bho"), "Bhojpuri");
        assert_eq!(display_name("ceb"), "Cebuano");
        assert_eq!(display_name("haw"), "Hawaiian");
    }

    #[test]
    fn display_name_falls_back_to_the_full_code_when_unknown() {
        assert_eq!(display_name("xx-orig"), "xx-orig");
        assert_eq!(display_name("totally-unknown"), "totally-unknown");
    }
}
