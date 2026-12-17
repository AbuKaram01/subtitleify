# subtitleify

**A fast CLI tool to download, clean, convert, and embed YouTube subtitles.**

Download subtitles directly from YouTube, remove formatting noise and HTML artifacts, export them as **VTT** or **SRT**, and merge them into videos with proper language metadata using **ffmpeg**.

**100% local • No tracking • No ads • No cloud • Script-friendly**

---

## Table of Contents

- [Why subtitleify Exists](#why-subtitleify-exists)
- [Before / After](#before--after)
  - [The easy way: `subtitleify setup`](#the-easy-way-subtitleify-setup)
- [Quick Start](#quick-start)
- [Download Mode](#download-mode)
  - [Single video](#single-video)
  - [Playlist](#playlist)
  - [Checking available languages first](#checking-available-languages-first)
  - [Mixing manual and auto in one command](#mixing-manual-and-auto-in-one-command)
- [Merge Mode](#merge-mode)
  - [Folder mode](#folder-mode)
  - [Single file mode](#single-file-mode)
- [Browser Selection](#browser-selection)
- [Command Line Options](#command-line-options)
  - [subtitleify download](#subtitleify-download)
  - [subtitleify languages](#subtitleify-languages)
  - [subtitleify setup](#subtitleify-setup)
  - [subtitleify update](#subtitleify-update)
  - [subtitleify doctor](#subtitleify-doctor)
  - [subtitleify merge folder](#subtitleify-merge-folder)
  - [subtitleify merge single](#subtitleify-merge-single)
- [License](#license)

---

## Why subtitleify Exists

Raw subtitle files pulled straight from YouTube are rarely usable as-is. subtitleify was built to fix three specific problems:

- **Clean text, no noise** — raw subtitle files often carry HTML tags and other formatting artifacts mixed into the actual text. subtitleify strips all of that out, leaving just the subtitle content itself.
- **No repeated lines** — YouTube's auto-generated captions build up each line word by word, re-sending the growing sentence over and over (see [Before / After](#before--after) below). subtitleify collapses this into a clean, non-repeating subtitle file.
- **Proper RTL support** — subtitles in right-to-left languages (Arabic, Hebrew, etc.) are displayed and handled correctly, instead of coming out visually broken or reordered.

The result is a subtitle file that's easy to read, easy to edit by hand, and easy to merge into your video however you like.

---

## Before / After

YouTube's auto-generated captions build up each line word by word, re-sending the growing sentence over and over until it's replaced by the next one — timestamps and all, right in the raw `.vtt` file:

**Before (raw YouTube captions):**

```vtt
WEBVTT

00:00:00.000 --> 00:00:02.000
Hello everyone and welcome back

00:00:02.000 --> 00:00:04.500
Hello everyone and welcome back
to the channel

00:00:04.500 --> 00:00:07.000
to the channel
how are you doing today
```

**After (`subtitleify download`):**

```vtt
WEBVTT

00:00:00.000 --> 00:00:02.000
Hello everyone and welcome back

00:00:02.000 --> 00:00:04.500
to the channel

00:00:04.500 --> 00:00:07.000
how are you doing today
```

Each cue appears once, in order, with no repeated text — a normal, readable subtitle file instead of a rolling transcript.

---

**You don't have to install any of these by hand:** `subtitleify setup` does it for you.

subtitleify itself doesn't call Deno directly — it's a dependency of `yt-dlp`, which needs a real JS runtime to keep working as YouTube's anti-bot challenges evolve. Because of this, subtitleify only checks for Deno when you run it in **download** mode; merge mode only requires `ffmpeg`.

### The easy way: `subtitleify setup`

```bash
subtitleify setup     # installs everything below, once
subtitleify doctor    # checks that it is all in place
subtitleify update    # later: refresh it all to the latest versions
```

`setup` downloads the official release files from GitHub into subtitleify's own folder (`~/.local/share/subtitleify` on Linux; set `SUBTITLEIFY_HOME` to put it somewhere else):

|Installed|Where it comes from|Size on disk|
|---|---|---|
|**yt-dlp**|[yt-dlp](https://github.com/yt-dlp/yt-dlp) — the standalone build, so no Python or `pipx` is needed|~40 MB|
|**Deno**|[denoland/deno](https://github.com/denoland/deno)|~100 MB|
|**PO Token provider** and its yt-dlp plugin|[bgutil-ytdlp-pot-provider-rs](https://github.com/jim60105/bgutil-ytdlp-pot-provider-rs)|~50 MB|
|**ffmpeg** and **ffprobe**|[BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds) — the newest numbered release branch, static GPL build|~350 MB|

That is about 550 MB, mostly ffmpeg. If you will never use `merge`, run `subtitleify setup --no-ffmpeg` to skip it.

- **Verified downloads.** Every file is checked against the SHA-256 that GitHub publishes with the same release (a checksum list, or the digest shown on the release page) before it is run or put in place. No published checksum means no install, and a failed check leaves whatever you already had untouched.
- **Nothing is downloaded behind your back.** Only `setup` and `update` use the network for tools. ffmpeg is downloaded onto *your* machine from its publisher, not bundled with subtitleify.
- **Installed copies win over `PATH`.** If there is none, subtitleify falls back to what is on your `PATH`, as before.
- **The PO Token provider** runs on demand: yt-dlp starts `bgutil-pot` when a video needs a token, so there is no server to keep running and no Docker.
- Run `subtitleify update` now and then — YouTube changes often and old yt-dlp versions stop working.
- Downloads use your system's certificate store and honour `HTTPS_PROXY`. If GitHub's API is ever needed for a digest, set `GITHUB_TOKEN` to avoid its 60-requests-an-hour limit per address.
- Tested end to end on Linux x86_64 (including a real `merge` with the downloaded ffmpeg). Linux aarch64, macOS and Windows use the same code with the release file names those projects publish, but have not been run there; ffmpeg has no download for macOS (`brew install ffmpeg`). On any other system, install the tools by hand as described below.

# Quick Start

Every command is driven entirely by flags — there is no interactive mode. `subtitleify --help` shows the full command list, and `subtitleify <command> --help` shows a command's flags.

First time? Install the tools subtitleify needs, then check them:

```bash
subtitleify setup
subtitleify doctor
```

---

# Download Mode

### Single video

```bash
subtitleify download \
    --url "https://youtube.com/watch?v=..." \
    --type auto ar,en \
    --format srt \
    --output "/path/to/output"
```

### Playlist

```bash
subtitleify download \
    --url "https://youtube.com/playlist?list=..." \
    --type auto ar,en \
    --format vtt \
    --output "/path/to/output"
```

### Checking available languages first

Not sure what's available before writing a `--type` language list? List every manual and auto-generated language for a video without downloading anything:

```bash
subtitleify languages --url "https://youtube.com/watch?v=..."
```

For playlists, this only reports what the first video has by default, then assumes the rest match. That's a safe bet for auto-generated captions (YouTube generates them the same way playlist-wide), but manual captions are set per video by the channel owner and can vary. To be sure, add `--all-videos` to check every video and list only the languages common to all of them:

```bash
subtitleify languages --url "https://youtube.com/playlist?list=..." --all-videos
```

Videos that can't be reached (private, deleted, or a transient failure) are skipped rather than zeroing out the result, and the output notes it when not every video could be checked, e.g. `(common to 3/4 — 1 unreachable)`. This flag only affects playlist URLs — passed with a single video URL, it's silently ignored.

### Mixing manual and auto in one command

`--type` takes a type (`manual`/`auto`) followed by a comma-separated language list for that type, and can be repeated to mix types in a single command instead of running `download` twice:

```bash
# en as manual; ar and fr as auto — all in one command
subtitleify download \
    --url "https://youtube.com/watch?v=..." \
    --type manual en \
    --type auto ar,fr \
    --format srt
```

The same language can appear under more than one type — each is downloaded and saved as a separate file, named `name (manual).ext` / `name (auto).ext` so they don't collide:

```bash
# ar as both manual and auto
subtitleify download \
    --url "https://youtube.com/watch?v=..." \
    --type manual ar \
    --type auto ar \
    --format srt
```

---

# Merge Mode

### Folder mode

```bash
subtitleify merge folder \
    --videos-dir "/path/to/videos" \
    --subs-dir "/path/to/subtitles" \
    --output "/path/to/output"
```

### Single file mode

```bash
subtitleify merge single \
    --video "/path/to/video.mkv" \
    --sub "/path/to/sub_ar.srt" \
    --sub "/path/to/sub_en.srt" \
    --output "/path/to/output"
```

---

# Browser Selection

By default, `subtitleify download` automatically detects an installed browser (used for cookie authentication) using the following priority:

```
Firefox → Chrome → Brave → Edge → Chromium → Opera → Vivaldi
```

Merge mode doesn't need a browser at all. To override automatic detection for downloads:

```bash
subtitleify download --browser brave --url "..." --type auto ar --format srt
```

---

# Command Line Options

`--verbose` (`-v`) works with every subcommand below — before or after it — and shows yt-dlp's/ffmpeg's own output instead of hiding it:

```bash
subtitleify --verbose download --url "..." --type auto en --format srt
# or, equivalently:
subtitleify download --url "..." --type auto en --format srt --verbose
```

This is the fastest way to see *why* something silently comes back empty — e.g. a missing PO Token, a bot-check challenge, or SABR-only formats — without re-running yt-dlp by hand.

### `subtitleify download`

|Flag|Short|Description|
|---|---|---|
|`--url`||YouTube video or playlist URL|
|`--type`|`-t`|`TYPE LANGS` — `manual` or `auto`, followed by comma-separated language codes for that type. Repeatable to mix types (see [above](#mixing-manual-and-auto-in-one-command))|
|`--format`|`-f`|`vtt` or `srt`|
|`--output`|`-o`|Output folder|
|`--browser`|`-b`|Browser used for cookie authentication|
|`--verbose`|`-v`|Show yt-dlp's own output|

`--url`, `--type`, and `--format` are all required.

### `subtitleify languages`

|Flag|Short|Description|
|---|---|---|
|`--url`||YouTube video or playlist URL|
|`--all-videos`||Playlists only — checks every video and lists just the languages common to all of them, instead of only the first (see [above](#checking-available-languages-first))|
|`--browser`|`-b`|Browser used for cookie authentication|
|`--verbose`|`-v`|Show yt-dlp's own output|

Lists every available manual and auto-generated language for `--url` and exits — no download, no other flags needed.

### `subtitleify merge folder`

|Flag|Short|Description|
|---|---|---|
|`--videos-dir`||Videos folder path|
|`--subs-dir`||Subtitles folder path|
|`--output`|`-o`|Output folder|
|`--verbose`|`-v`|Show ffmpeg's own output|

### `subtitleify merge single`

|Flag|Short|Description|
|---|---|---|
|`--video`||Video file path|
|`--sub`||Subtitle file path (repeatable, at least one required)|
|`--output`|`-o`|Output folder — defaults to alongside the source video|
|`--verbose`|`-v`|Show ffmpeg's own output|

### `subtitleify setup`

Downloads and installs everything subtitleify needs into its own folder — yt-dlp, Deno, the PO Token provider with its plugin, and ffmpeg with ffprobe (see [The easy way](#the-easy-way-subtitleify-setup)). Tools that are already installed are left alone.

|Flag|Description|
|---|---|
|`--force`|Download and install the latest versions again, even if already installed|
|`--no-ffmpeg`|Skip ffmpeg and ffprobe (about 350 MB; only `merge` needs them)|

### `subtitleify update`

Brings the tools installed by `setup` up to their latest versions. A tool that is already the newest is not downloaded again, and one that `setup` never installed is skipped (a copy on your `PATH` is not touched). Takes no flags.

### `subtitleify doctor`

Shows, for yt-dlp, Deno, the PO Token provider and plugin, ffmpeg and ffprobe, which copy is used (installed by `setup`, or found on your `PATH`), its version and where it lives, whether a PO Token provider is ready, and whether a browser was detected for cookies. Exits with status 1 if yt-dlp or Deno is missing or won't run (the rest only matter for some videos, or for `merge`). Takes no flags.

---

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).

---

[⬆ Back to top](#subtitleify)
