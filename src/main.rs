// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! subtitleify — a flag-driven CLI for downloading, cleaning and merging
//! YouTube subtitles.
//!
//! The program is layered, each layer knowing only about those below it:
//!
//! | Module     | Responsibility                                                    |
//! |------------|-------------------------------------------------------------------|
//! | `cli`      | what can be typed: the `clap` definitions and the grouped `--help` |
//! | `commands` | one module per subcommand: orchestration and progress output       |
//! | `ui`       | terminal presentation: banner, status lines, spinners              |
//! | `core`     | domain logic: yt-dlp, subtitles, merging, tool installation        |
//! | `error`    | the error type everything returns                                  |
//!
//! `core` never prints and never exits; `commands` decide what a failure
//! means for a run; and only [`main`] turns the outcome into an exit code.

mod cli;
mod commands;
mod core;
mod error;
mod ui;

use std::process::ExitCode;

use cli::Cli;

/// Parses the command line, runs the chosen subcommand and exits with
/// success, or with failure after printing why.
fn main() -> ExitCode {
    // Parsing comes first, so `--help` and usage errors appear without the banner.
    let cli = Cli::parse_args();
    ui::print_banner();

    match commands::run(cli.command, cli.verbose) {
        Ok(exit_code) => exit_code,
        Err(error) => {
            ui::print_error(&error);
            ExitCode::FAILURE
        }
    }
}
