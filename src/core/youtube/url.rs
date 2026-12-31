// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Recognising the YouTube URLs subtitleify accepts.

/// Whether `url` looks like a YouTube video or playlist URL.
pub fn is_valid_youtube_url(url: &str) -> bool {
    let lower = url.to_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && (lower.contains("youtube.com") || lower.contains("youtu.be"))
}

/// Whether `url` should be treated as a playlist rather than a single video:
/// it has a `list=` query parameter (also on a video URL that is part of a
/// playlist) or a `/playlist` path.
pub fn is_playlist_url(url: &str) -> bool {
    url.contains("list=") || url.contains("/playlist")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn youtube_urls_are_accepted() {
        for url in [
            "https://www.youtube.com/watch?v=abc",
            "http://youtube.com/watch?v=abc",
            "https://youtu.be/abc",
            "HTTPS://WWW.YOUTUBE.COM/watch?v=abc",
        ] {
            assert!(is_valid_youtube_url(url), "{url}");
        }
    }

    #[test]
    fn other_urls_are_rejected() {
        for url in [
            "",
            "youtube.com/watch?v=abc",
            "ftp://youtube.com/x",
            "https://example.com/watch?v=abc",
            "not a url",
        ] {
            assert!(!is_valid_youtube_url(url), "{url}");
        }
    }

    #[test]
    fn playlists_are_told_apart_from_single_videos() {
        assert!(is_playlist_url("https://www.youtube.com/playlist?list=PL1"));
        assert!(is_playlist_url(
            "https://www.youtube.com/watch?v=abc&list=PL1"
        ));
        assert!(!is_playlist_url("https://www.youtube.com/watch?v=abc"));
        assert!(!is_playlist_url("https://youtu.be/abc"));
    }
}
