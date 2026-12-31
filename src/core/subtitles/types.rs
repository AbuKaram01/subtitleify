// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The data shapes shared by the json3 reader, the cue builder and the writer.
//! No logic beyond trivial accessors lives here.

/// One spoken word of a transcript with the time it starts at: the unit the
/// cues are rebuilt from (see [`super::sentences`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedWord {
    pub start_ms: i64,
    pub text: String,
    /// When the caption line this word came from ends, if json3 gave the
    /// line a duration but no timing for its individual words. Without
    /// per-word times there is nothing better to base the end of a cue on.
    pub end_hint_ms: Option<i64>,
}

/// A cleaned, timed subtitle cue ready to be written out.
#[derive(Debug, Clone)]
pub struct SubCue {
    /// 1-based display order, assigned after all cues are built.
    pub index: usize,
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}
