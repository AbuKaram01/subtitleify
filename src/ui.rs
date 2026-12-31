// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Everything subtitleify prints that is not data: the banner, status lines,
//! spinners and summaries. Purely presentational — nothing here reads input
//! or makes a decision.
//!
//! Every line is indented two spaces and starts with a coloured marker:
//! `✓` success, `!` warning, `✗` failure, `▶` a heading. Successes go to
//! stdout; warnings and failures go to stderr.

use console::style;
use indicatif::{ProgressBar, ProgressStyle};
use std::fmt::Display;
use std::time::Duration;

use crate::error::Error;

/// Width of the horizontal rules.
const RULE_WIDTH: usize = 44;

/// Frames of the spinner animation.
const SPINNER_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// How often the spinner advances a frame.
const SPINNER_TICK: Duration = Duration::from_millis(80);

// ── status lines ──────────────────────────────────────────────────────────────

/// `  ✓  message` on stdout.
pub fn success(message: impl Display) {
    println!("  {}  {message}", style("✓").green().bold());
}

/// `  !  message` on stderr.
pub fn warning(message: impl Display) {
    eprintln!("  {}  {message}", style("!").yellow().bold());
}

/// `  ✗  message` on stderr.
pub fn failure(message: impl Display) {
    eprintln!("  {}  {message}", style("✗").red().bold());
}

/// The final line of a failed run: the error, set apart by blank lines.
pub fn print_error(error: &Error) {
    eprintln!();
    failure(error);
    eprintln!();
}

/// `  ▶  title` — a dim marker and a bold title.
pub fn heading(title: impl Display) {
    println!("  {}  {}", style("▶").dim(), style(title).bold());
}

/// Like [`heading`], with a dim note after the title.
pub fn heading_with_note(title: impl Display, note: impl Display) {
    println!(
        "  {}  {}  {}",
        style("▶").dim(),
        style(title).bold(),
        style(note).dim()
    );
}

/// A dim horizontal rule.
pub fn rule() {
    println!("  {}", style("─".repeat(RULE_WIDTH)).dim());
}

/// An empty line.
pub fn blank() {
    println!();
}

// ── banner & summary ──────────────────────────────────────────────────────────

/// Prints the `subtitleify` banner shown once at startup, before any
/// subcommand runs.
pub fn print_banner() {
    blank();
    println!(
        "  {}  {}",
        style("▶").red().bold(),
        style("subtitleify").white().bold()
    );
    println!("  {}", style("YouTube subtitle downloader & cleaner").dim());
    rule();
    blank();
}

/// The closing "N/N files saved" block shared by every download and merge run.
pub fn print_summary(saved: usize, total: usize) {
    rule();
    let files = format!("file{}", plural_suffix(total));
    if saved == total {
        success(format!(
            "All {} {files} saved.",
            style(total).green().bold()
        ));
    } else {
        println!(
            "  {}  {}/{total} {files} saved.",
            style("▶").yellow().bold(),
            style(saved).green().bold()
        );
    }
    blank();
}

/// `""` for exactly one, `"s"` otherwise — for "1 file" / "2 files".
pub fn plural_suffix(count: usize) -> &'static str {
    if count == 1 {
        ""
    } else {
        "s"
    }
}

// ── progress ──────────────────────────────────────────────────────────────────

/// A spinner styled like the rest of the output, already ticking. Callers
/// `finish_and_clear()` it when the work it stands for is done.
///
/// In `--verbose` mode the subprocess is about to print its own raw output,
/// and a redrawing spinner on the same terminal line would tear it apart. So
/// no spinner is drawn: `message` is printed as a plain line and a hidden
/// no-op bar is returned, which lets every call site keep using
/// `set_message` and `finish_and_clear` unconditionally.
pub fn make_spinner(message: impl Into<String>, verbose: bool) -> ProgressBar {
    let message = message.into();
    if verbose {
        println!("  {}", style(&message).dim());
        return ProgressBar::hidden();
    }

    let spinner = ProgressBar::new_spinner();
    spinner.set_style(
        ProgressStyle::with_template("  {spinner:.cyan.bold}  {msg}")
            .expect("valid spinner template")
            .tick_strings(SPINNER_FRAMES),
    );
    spinner.set_message(message);
    spinner.enable_steady_tick(SPINNER_TICK);
    spinner
}
