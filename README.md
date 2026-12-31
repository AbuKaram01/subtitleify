# subtitleify

**A CLI tool for downloading YouTube's auto-generated subtitles as clean SRT files — whole sentences, no repeated lines, no formatting noise.**

**100% local • No tracking • No ads • No cloud • Script-friendly**

## Why subtitleify Exists

Raw auto-generated subtitles pulled straight from YouTube are rarely usable as-is. subtitleify was built to fix three specific problems:

- **No repeated lines** — YouTube's auto-generated captions build up each line word by word, re-sending the growing sentence over and over. subtitleify collapses this into a clean, non-repeating subtitle file.
- **Whole sentences, not fragments** — YouTube shows auto-generated captions a few words at a time, so a raw cue rarely holds a complete thought. subtitleify rebuilds them into whole sentences, kept to two lines so they stay comfortable to read on a phone or in a video player (see [How auto-generated captions are grouped](#how-auto-generated-captions-are-grouped)).

The result is a subtitle file that's easy to read, easy to edit by hand, and easy to merge into your video however you like.

---

### How auto-generated captions are grouped

Auto-generated captions arrive as short rolling lines of a few words, and a sentence usually starts and ends in the middle of one. One subtitle per line would leave you with fragments, so subtitleify works on the individual words (YouTube times every one of them) and groups them itself:

1. **Sentences first.** A cue ends where a sentence ends (`.` `?` `!` `…` `؟`). A very short sentence ("Okay.") stays together with the next one.
2. **Then pauses.** Some transcripts have no punctuation at all, Arabic ones often among them. A pause of about a second in the speech is then treated as the end of a thought, and a silence of a second and a half always ends a cue, so a single word before a pause stands alone.
3. **A new speaker always starts a new cue.** YouTube writes `>>` before what a different person says; each such turn is shown on its own, however short, and the previous cue is kept on screen long enough to be read first.
4. **Then the size limit.** A cue never needs more than two lines of 42 characters, and never lasts longer than seven seconds. A longer sentence is split into the fewest pieces that fit, as even as possible, preferably after a comma or a pause.

Nothing in this grouping depends on the language: it only looks at punctuation (including the marks of Arabic, Indic, East Asian and other scripts), the timing of the words and the length of the text.

The limits are constants at the top of `src/core/subtitles/sentences.rs`.

**The result:**
- No repeated lines or unnecessary transition cues.
- No inline timestamps or formatting tags.
- Clean, properly timed subtitle cues.
- Readable text that's easy to edit, process, or use in other tools.

---

## Installation

Run the setup command to install all required tools:

```bash
subtitleify setup
subtitleify doctor
```

This installs `yt-dlp`, `Deno`, the PO Token provider, and `ffmpeg` into subtitleify's own directory (`~/.local/share/subtitleify` on Linux).

- Use `subtitleify setup --no-ffmpeg` to skip FFmpeg if you only need subtitle downloads (it is only used by `merge`).
- Use `subtitleify update` to update installed tools.
- Use `subtitleify setup --force` to reinstall the latest versions.

All downloaded binaries are verified using published SHA-256 checksums.

## Usage

### Download subtitles

Download the auto-generated subtitles of a video or playlist as SRT files, one per language:

```bash
subtitleify download \
    --url "https://youtube.com/watch?v=..." \
    --lang ar,en \
    --output "./subtitles"
```

Only auto-generated subtitles are supported; captions uploaded by the video's author are not downloaded.

### List available languages

Check which auto-generated subtitle languages are available before downloading:

```bash
subtitleify languages --url "https://youtube.com/watch?v=..."
```

For playlists, use `--first-video` to check only the first video instead of checking every video.

### Merge subtitles into videos

**Single video:**

```bash
subtitleify merge single \
    --video "./video.mkv" \
    --sub "./sub_ar.srt" \
    --sub "./sub_en.srt" \
    --output "./output"
```

**Multiple videos:**

```bash
subtitleify merge folder \
    --videos-dir "./videos" \
    --subs-dir "./subtitles" \
    --output "./output"
```

Both merge modes require FFmpeg and read `.srt` files, which is what `download` produces.

## Additional Options

- `--browser`: Specify a browser for cookie authentication. Automatic detection is enabled by default.
- `--verbose` / `-v`: Show the underlying yt-dlp or FFmpeg output.
- `--help`: Display available commands and options.

For complete command documentation, run:

```bash
subtitleify --help
subtitleify <command> --help
```

## License

MIT — see [LICENSE](LICENSE).
