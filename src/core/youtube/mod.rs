// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Everything that talks to YouTube through `yt-dlp`: recognising URLs,
//! picking the browser whose cookies authenticate the requests, asking which
//! auto-generated caption languages exist, and downloading them.

mod browser;
mod languages;
pub mod po_token;
mod url;
mod ytdlp;

pub use browser::Browser;
pub use languages::AutoLanguages;
pub use url::{is_playlist_url, is_valid_youtube_url};
pub use ytdlp::{Playlist, RetryNotice, YtDlp};
