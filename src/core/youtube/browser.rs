// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The browsers whose cookies yt-dlp can borrow to authenticate.

use std::fmt;

use crate::core::tools;

/// A browser yt-dlp can read cookies from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Browser {
    Firefox,
    Chrome,
    Brave,
    Edge,
    Chromium,
    Opera,
    Vivaldi,
}

impl Browser {
    /// Every supported browser, in the order [`Browser::detect`] prefers them.
    pub const ALL: [Browser; 7] = [
        Browser::Firefox,
        Browser::Chrome,
        Browser::Brave,
        Browser::Edge,
        Browser::Chromium,
        Browser::Opera,
        Browser::Vivaldi,
    ];

    /// The name yt-dlp's `--cookies-from-browser` expects.
    pub fn name(self) -> &'static str {
        match self {
            Browser::Firefox => "firefox",
            Browser::Chrome => "chrome",
            Browser::Brave => "brave",
            Browser::Edge => "edge",
            Browser::Chromium => "chromium",
            Browser::Opera => "opera",
            Browser::Vivaldi => "vivaldi",
        }
    }

    /// The executable names the browser is installed under.
    fn executables(self) -> &'static [&'static str] {
        match self {
            Browser::Firefox => &["firefox"],
            Browser::Chrome => &["google-chrome", "google-chrome-stable", "chrome"],
            Browser::Brave => &["brave-browser", "brave"],
            Browser::Edge => &["microsoft-edge", "msedge"],
            Browser::Chromium => &["chromium-browser", "chromium"],
            Browser::Opera => &["opera"],
            Browser::Vivaldi => &["vivaldi"],
        }
    }

    /// The first installed browser, in [`Browser::ALL`] order.
    pub fn detect() -> Option<Browser> {
        Browser::ALL.into_iter().find(|browser| {
            browser
                .executables()
                .iter()
                .any(|executable| tools::is_on_path(executable))
        })
    }
}

impl fmt::Display for Browser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_what_yt_dlp_expects() {
        let names: Vec<&str> = Browser::ALL.iter().map(|b| b.name()).collect();
        assert_eq!(
            names,
            ["firefox", "chrome", "brave", "edge", "chromium", "opera", "vivaldi"]
        );
    }
}
