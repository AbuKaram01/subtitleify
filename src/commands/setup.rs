// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! `subtitleify setup` and `subtitleify update`: install the tools
//! subtitleify depends on into its own folder, or bring them up to date.

use console::style;
use std::fmt::Display;
use std::process::ExitCode;

use super::tool_display::{download_bar, manual_hint, name_col, short_version};
use crate::cli::SetupArgs;
use crate::core::net::HttpFetch;
use crate::core::tools::{
    install, installed_info, managed_dirs, managed_root, run_version_check, supported, Dirs, Mode,
    Outcome, Platform, Tool,
};
use crate::error::{Error, Result};
use crate::ui;

/// Installs yt-dlp, Deno, the PO Token provider and ffmpeg into
/// subtitleify's own folder. Tools that are already installed are left alone
/// unless `--force`.
pub fn run_setup(args: &SetupArgs) -> Result<ExitCode> {
    let (platform, dirs) = install_target()?;
    println!(
        "  Installing into {}  {}",
        style(root_of(&dirs).display()).cyan(),
        style(format!("({})", platform.label())).dim()
    );
    let size_note = if args.no_ffmpeg {
        "yt-dlp, Deno and the PO Token provider (~200 MB). ffmpeg is skipped."
    } else {
        "About 550 MB on disk — ffmpeg is most of it (--no-ffmpeg skips it)."
    };
    println!("  {}", style(size_note).dim());
    ui::blank();

    let skipped: &[Tool] = if args.no_ffmpeg { &[Tool::Ffmpeg] } else { &[] };
    let failed = install_all(platform, &dirs, Mode::Setup { force: args.force }, skipped);

    ui::rule();
    finish(
        failed,
        "installed",
        "Ready. Run `subtitleify doctor` to check everything.",
    )
}

/// Brings the tools installed by `setup` up to their latest versions.
pub fn run_update() -> Result<ExitCode> {
    let (platform, dirs) = install_target()?;
    println!("  Updating {}", style(root_of(&dirs).display()).cyan());
    ui::blank();

    let failed = install_all(platform, &dirs, Mode::Update, &[]);

    ui::rule();
    finish(failed, "updated", "Done.")
}

/// Reports how the run ended: `success_message`, or an error naming how many
/// tools could not be `done_verb`-ed.
fn finish(failed: usize, done_verb: &str, success_message: &str) -> Result<ExitCode> {
    if failed == 0 {
        ui::success(success_message);
        Ok(ExitCode::SUCCESS)
    } else {
        Err(Error::new(format!(
            "{failed} tool{} could not be {done_verb}.",
            ui::plural_suffix(failed)
        )))
    }
}

/// The platform and managed folders every install needs, or a clear failure.
fn install_target() -> Result<(Platform, Dirs)> {
    let platform = Platform::current().ok_or_else(|| {
        Error::new(format!(
            "No downloads are published for this system ({} {}). Install the tools yourself \
             and make sure they are on PATH — see the README.",
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    })?;
    let dirs = managed_dirs().ok_or_else(|| {
        Error::new("Could not work out where to install the tools (no home folder).")
    })?;
    Ok((platform, dirs))
}

/// The folder shown to the user as "where the tools live".
fn root_of(dirs: &Dirs) -> std::path::PathBuf {
    managed_root().unwrap_or_else(|| dirs.bin.clone())
}

// ── installing every tool ─────────────────────────────────────────────────────

/// One line of the install report.
#[derive(Debug, PartialEq, Eq)]
enum Line {
    Ok(String),
    Warn(String),
    Bad(String),
}

impl Line {
    fn print(&self) {
        match self {
            Line::Ok(text) => ui::success(text),
            Line::Warn(text) => ui::warning(text),
            Line::Bad(text) => ui::failure(text),
        }
    }

    fn is_failure(&self) -> bool {
        matches!(self, Line::Bad(_))
    }
}

/// Installs or updates every managed tool (except those in `skipped`),
/// printing one line (or progress bar) per tool. Returns how many *failed* —
/// a tool that only matters for an optional feature and has no download for
/// this system is a warning, not a failure.
fn install_all(platform: Platform, dirs: &Dirs, mode: Mode, skipped: &[Tool]) -> usize {
    let fetch = HttpFetch::new();

    let mut failed = 0;
    for tool in Tool::MANAGED
        .into_iter()
        .filter(|tool| !skipped.contains(tool))
    {
        let line = if supported(tool, platform) {
            install_one(&fetch, tool, platform, dirs, mode)
        } else {
            unsupported_line(tool, platform)
        };
        line.print();
        failed += usize::from(line.is_failure());
    }
    failed
}

fn install_one(fetch: &HttpFetch, tool: Tool, platform: Platform, dirs: &Dirs, mode: Mode) -> Line {
    let previous_tag = installed_info(&dirs.bin, tool).map(|info| info.tag);

    let bar = download_bar(tool.label());
    let verify = run_version_check(tool);
    let result = install(
        fetch,
        tool,
        platform,
        dirs,
        mode,
        &verify,
        &mut |done, total| {
            if let Some(total) = total {
                bar.set_length(total);
            }
            bar.set_position(done);
        },
    );
    bar.finish_and_clear();

    outcome_line(tool, mode, previous_tag.as_deref(), result)
}

/// The report line for a tool that has no download for this system. Required
/// tools make the run fail; optional ones only get a warning.
fn unsupported_line(tool: Tool, platform: Platform) -> Line {
    let text = format!(
        "{} no download for {} — {}",
        name_col(tool.label()),
        platform.label(),
        manual_hint(tool)
    );
    if tool.is_required() {
        Line::Bad(text)
    } else {
        Line::Warn(text)
    }
}

/// The report line for the result of installing `tool`. `previous_tag` is
/// what was installed before, to show what an update replaced.
fn outcome_line(
    tool: Tool,
    mode: Mode,
    previous_tag: Option<&str>,
    result: std::result::Result<Outcome, impl Display>,
) -> Line {
    let name = name_col(tool.label());

    match result {
        Ok(Outcome::Installed { tag, version }) => {
            // ffmpeg's tag is just "latest"; its own version is the useful one.
            let shown = match tool {
                Tool::Ffmpeg => short_version(tool, &version),
                _ => tag,
            };
            let was = match (previous_tag, mode) {
                (Some(old), Mode::Update) => format!("  (was {old})"),
                _ => String::new(),
            };
            Line::Ok(format!(
                "{name} {}  {}{}",
                style(shown).cyan(),
                style("installed, SHA-256 verified").dim(),
                style(was).dim()
            ))
        }
        Ok(Outcome::AlreadyInstalled { tag }) => Line::Ok(format!(
            "{name} {}  {}",
            style(tag.unwrap_or_else(|| "installed".to_string())).cyan(),
            style("already installed (use --force to reinstall)").dim()
        )),
        Ok(Outcome::UpToDate { tag }) => Line::Ok(format!(
            "{name} {}  {}",
            style(tag).cyan(),
            style("is up to date").dim()
        )),
        Ok(Outcome::NotInstalled) => Line::Warn(format!(
            "{name} {}",
            style("not installed by subtitleify — run `subtitleify setup`").dim()
        )),
        Err(error) => Line::Bad(format!("{name} {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(line: &Line) -> &str {
        match line {
            Line::Ok(text) | Line::Warn(text) | Line::Bad(text) => text,
        }
    }

    #[test]
    fn a_failed_install_is_a_failure_line_with_the_reason() {
        let line = outcome_line(
            Tool::YtDlp,
            Mode::Update,
            None,
            Err::<Outcome, _>("HTTP 503 for https://example.test".to_string()),
        );
        assert!(line.is_failure());
        assert!(text(&line).contains("HTTP 503"));
    }

    #[test]
    fn only_required_tools_fail_the_run_when_unsupported() {
        let platform = Platform::current().expect("tests run on a supported platform");
        assert!(unsupported_line(Tool::YtDlp, platform).is_failure());
        assert!(!unsupported_line(Tool::Ffmpeg, platform).is_failure());
    }

    #[test]
    fn the_result_names_how_many_tools_failed() {
        assert!(finish(0, "installed", "ok").is_ok());
        let error = finish(1, "installed", "ok").unwrap_err();
        assert_eq!(error.to_string(), "1 tool could not be installed.");
        let error = finish(2, "updated", "ok").unwrap_err();
        assert_eq!(error.to_string(), "2 tools could not be updated.");
    }
}
