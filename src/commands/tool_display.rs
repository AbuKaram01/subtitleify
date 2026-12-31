// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! How `setup`, `update` and `doctor` show a tool: its name column, a short
//! version and the advice for tools that cannot be downloaded.

use console::style;
use indicatif::{ProgressBar, ProgressStyle};

use crate::core::tools::Tool;

/// Width of the tool-name column.
pub(super) const NAME_WIDTH: usize = 18;

/// `label` in bold, padded to [`NAME_WIDTH`]. Padding goes through the styled
/// value's `Display`, which pads the visible characters only.
pub(super) fn name_col(label: &str) -> String {
    format!("{:<NAME_WIDTH$}", style(label).bold())
}

/// A download progress bar that shows `label` and the bytes received.
pub(super) fn download_bar(label: &str) -> ProgressBar {
    let bar = ProgressBar::new(0);
    bar.set_style(
        ProgressStyle::with_template(&format!(
            "  {{msg:<{NAME_WIDTH}}} {{bar:28.cyan/blue}}  {{bytes}}/{{total_bytes}}  {{bytes_per_sec}}"
        ))
        .expect("valid progress template")
        .progress_chars("━╸─"),
    );
    bar.set_message(label.to_string());
    bar
}

/// The command that installs ffmpeg on this operating system.
pub(super) fn ffmpeg_install_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "brew install ffmpeg"
    } else if cfg!(windows) {
        "winget install ffmpeg"
    } else {
        "sudo apt install ffmpeg   (or your distribution's package manager)"
    }
}

/// What to do about a tool that has no download for this system.
pub(super) fn manual_hint(tool: Tool) -> String {
    match tool {
        Tool::Ffmpeg | Tool::Ffprobe => format!("install it yourself: {}", ffmpeg_install_hint()),
        Tool::PotProvider | Tool::PotPlugin => {
            "see the README (PO Token) to set a provider up by hand".to_string()
        }
        Tool::YtDlp | Tool::Deno => {
            "install it yourself and make sure it is on PATH (see the README)".to_string()
        }
    }
}

/// A short version for display: `deno 2.9.9 (stable, …)` → `2.9.9`,
/// `ffmpeg version 6.1.1-3ubuntu5 Copyright …` → `6.1.1-3ubuntu5`,
/// `bgutil-pot 0.8.1` → `0.8.1`.
pub(super) fn short_version(tool: Tool, line: &str) -> String {
    match tool {
        Tool::Deno => line
            .strip_prefix("deno ")
            .and_then(|rest| rest.split_whitespace().next())
            .unwrap_or(line)
            .to_string(),
        Tool::Ffmpeg | Tool::Ffprobe => line.split_whitespace().nth(2).unwrap_or(line).to_string(),
        Tool::PotProvider => line
            .strip_prefix("bgutil-pot ")
            .map_or(line, str::trim)
            .to_string(),
        Tool::YtDlp | Tool::PotPlugin => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_shortened_for_display() {
        assert_eq!(
            short_version(
                Tool::Deno,
                "deno 2.9.9 (stable, release, x86_64-unknown-linux-gnu)"
            ),
            "2.9.9"
        );
        assert_eq!(
            short_version(
                Tool::Ffmpeg,
                "ffmpeg version 6.1.1-3ubuntu5 Copyright (c) 2000-2023"
            ),
            "6.1.1-3ubuntu5"
        );
        assert_eq!(
            short_version(Tool::PotProvider, "bgutil-pot 0.8.1"),
            "0.8.1"
        );
        assert_eq!(short_version(Tool::YtDlp, "2026.12.12"), "2026.12.12");
    }

    #[test]
    fn unexpected_version_lines_are_shown_unchanged() {
        assert_eq!(
            short_version(Tool::Deno, "something else"),
            "something else"
        );
        assert_eq!(short_version(Tool::Ffprobe, "odd"), "odd");
        assert_eq!(short_version(Tool::PotProvider, "odd"), "odd");
    }
}
