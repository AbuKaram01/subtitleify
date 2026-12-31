// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! The external programs subtitleify depends on.

/// An external program (or a file a program needs) subtitleify uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    YtDlp,
    Deno,
    /// `bgutil-pot`: creates PO Tokens, run by the plugin on demand.
    PotProvider,
    /// The yt-dlp plugin (a `.zip`) that talks to the provider.
    PotPlugin,
    Ffmpeg,
    /// Installed together with [`Tool::Ffmpeg`] (same archive).
    Ffprobe,
}

impl Tool {
    /// The tools `setup` and `update` manage.
    pub const MANAGED: [Tool; 5] = [
        Tool::YtDlp,
        Tool::Deno,
        Tool::PotProvider,
        Tool::PotPlugin,
        Tool::Ffmpeg,
    ];

    /// Short name (also the key in the install record).
    pub fn name(self) -> &'static str {
        match self {
            Tool::YtDlp => "yt-dlp",
            Tool::Deno => "deno",
            Tool::PotProvider => "bgutil-pot",
            Tool::PotPlugin => "pot-plugin",
            Tool::Ffmpeg => "ffmpeg",
            Tool::Ffprobe => "ffprobe",
        }
    }

    /// Name for messages.
    pub fn label(self) -> &'static str {
        match self {
            Tool::YtDlp => "yt-dlp",
            Tool::Deno => "Deno",
            Tool::PotProvider => "PO Token provider",
            Tool::PotPlugin => "PO Token plugin",
            Tool::Ffmpeg => "ffmpeg + ffprobe",
            Tool::Ffprobe => "ffprobe",
        }
    }

    /// File name on disk (`.exe` on Windows for programs).
    pub fn file_name(self) -> String {
        match self {
            Tool::PotPlugin => "bgutil-ytdlp-pot-provider-rs.zip".to_string(),
            _ if cfg!(windows) => format!("{}.exe", self.name()),
            _ => self.name().to_string(),
        }
    }

    /// Whether `download` and `languages` cannot work without it.
    pub fn is_required(self) -> bool {
        matches!(self, Tool::YtDlp | Tool::Deno)
    }

    /// The flag that makes the program print its version and exit.
    pub(super) fn version_arg(self) -> &'static str {
        match self {
            Tool::Ffmpeg | Tool::Ffprobe => "-version",
            Tool::YtDlp | Tool::Deno | Tool::PotProvider | Tool::PotPlugin => "--version",
        }
    }
}
