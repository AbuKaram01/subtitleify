# Test fixtures

These json3 files mimic the structure of the auto-generated captions YouTube
serves (`events` -> `segs` -> `utf8`, with `tStartMs`, `dDurationMs` and
`tOffsetMs`). Most of them are **hand-made**, so they only prove that the
reader and the cue builder behave as designed on that shape;
`auto_rolling_en.json3` and `speaker_changes_en.json3` are real captures of a
public video, and `arabic_live_ar.json3` keeps the timing and structure of a
real capture with its words replaced by a generic text.

| File | Shape |
|---|---|
| `auto_rolling_en.json3` | A real capture: the first 31 seconds of a video's auto-generated English captions — one event per rolling screen line of 5-9 words, every word timed with `tOffsetMs`, `[music]` tags inside sentences, punctuation present |
| `arabic_live_ar.json3` | Modelled on a live stream's auto-generated Arabic captions (generic words) — no punctuation at all, per-word times, a long silence in the middle of the excerpt |
| `speaker_changes_en.json3` | A real capture of two changes of speaker: YouTube writes `>>` twice (an event for a sound tag such as `[snorts]`, then the event with the words), and the tag's event overlaps the next one |
| `auto_overlap_en.json3` | Events overlap in time, words carry `tOffsetMs`, `aAppend` newline events in between, a window-definition event, no punctuation |
| `growing_en.json3` | Events without `dDurationMs` that each add one new word |
| `whole_lines_en.json3` | One event per whole line of text, with a duration but no per-word times, a line break inside a segment, silent gaps and a single-word `[Applause]` event |
| `whole_lines_ar.json3` | The same shape in Arabic (right-to-left, `؟` as sentence end) |

When you capture real files with
`yt-dlp --skip-download --write-auto-subs --sub-format json3 --sub-langs <lang> <url>`,
add them here together with the expected cues.
