# Test fixtures

These json3 files are **hand-made** to mimic the structure of the captions
YouTube serves (`events` -> `segs` -> `utf8`, with `tStartMs`, `dDurationMs`
and `tOffsetMs`). They are not captured from real videos, so they only prove
that the parser and the cue-grouping logic behave as designed on that shape.

| File | Shape |
|---|---|
| `manual_en.json3` | Hand-authored captions: exact durations, silent gaps, a line break inside a segment, a window-definition event and a newline-only event |
| `auto_overlap_en.json3` | Auto-generated captions: events overlap in time, words carry `tOffsetMs`, `aAppend` newline events in between |
| `growing_en.json3` | Events without `dDurationMs` that each add new words (the "growing caption" path) |
| `manual_ar.json3` | Arabic captions (right-to-left, `؟` as sentence end) |

When you capture real files with
`yt-dlp --skip-download --write-subs --write-auto-subs --sub-format json3 --sub-langs <lang> <url>`,
add them here together with the expected cues.
