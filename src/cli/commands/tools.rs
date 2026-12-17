// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! `subtitleify setup`, `subtitleify update` and `subtitleify doctor`.

use console::style;
use indicatif::{ProgressBar, ProgressStyle};

use crate::cli::commands::fail;
use crate::cli::SetupArgs;
use crate::core::{
    downloader::{detect_browser, po_token_server_reachable},
    net::HttpFetch,
    tools::{
        self, install, installed_info, managed_dirs, managed_root, pot_installed,
        run_version_check, supported, version_of, Dirs, Mode, Outcome, Platform, Source, Tool,
    },
};

/// Width of the tool-name column.
const NAME_WIDTH: usize = 18;

// ── shared helpers ────────────────────────────────────────────────────────────

fn ok(msg: impl std::fmt::Display) {
    println!("  {}  {}", style("✓").green().bold(), msg);
}

fn warn(msg: impl std::fmt::Display) {
    println!("  {}  {}", style("!").yellow().bold(), msg);
}

fn bad(msg: impl std::fmt::Display) {
    println!("  {}  {}", style("✗").red().bold(), msg);
}

fn rule() {
    println!("  {}", style("─".repeat(44)).dim());
}

fn name_col(label: &str) -> String {
    format!("{:<NAME_WIDTH$}", style(label).bold())
}

/// A download progress bar that shows `label` and the bytes received.
fn download_bar(label: &str) -> ProgressBar {
    let pb = ProgressBar::new(0);
    pb.set_style(
        ProgressStyle::with_template(&format!(
            "  {{msg:<{NAME_WIDTH}}} {{bar:28.cyan/blue}}  {{bytes}}/{{total_bytes}}  {{bytes_per_sec}}"
        ))
        .unwrap()
        .progress_chars("━╸─"),
    );
    pb.set_message(label.to_string());
    pb
}

/// The platform and managed folders every install needs, or a clear failure.
fn install_target() -> (Platform, Dirs) {
    let platform = Platform::current().unwrap_or_else(|| {
        fail(format!(
            "No downloads are published for this system ({} {}). Install the tools yourself \
             and make sure they are on PATH — see the README.",
            std::env::consts::OS,
            std::env::consts::ARCH
        ))
    });
    let dirs = managed_dirs()
        .unwrap_or_else(|| fail("Could not work out where to install the tools (no home folder)."));
    (platform, dirs)
}

/// The command that installs ffmpeg on this operating system.
fn ffmpeg_install_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "brew install ffmpeg"
    } else if cfg!(windows) {
        "winget install ffmpeg"
    } else {
        "sudo apt install ffmpeg   (or your distribution's package manager)"
    }
}

/// What to do about a tool that has no download for this system.
fn manual_hint(tool: Tool) -> String {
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
fn short_version(tool: Tool, line: &str) -> String {
    match tool {
        Tool::Deno => line
            .strip_prefix("deno ")
            .and_then(|r| r.split_whitespace().next())
            .unwrap_or(line)
            .to_string(),
        Tool::Ffmpeg | Tool::Ffprobe => line.split_whitespace().nth(2).unwrap_or(line).to_string(),
        Tool::PotProvider => line
            .strip_prefix("bgutil-pot ")
            .map(str::trim)
            .unwrap_or(line)
            .to_string(),
        Tool::YtDlp | Tool::PotPlugin => line.to_string(),
    }
}

// ── setup / update ────────────────────────────────────────────────────────────

/// `subtitleify setup`: installs yt-dlp, Deno, the PO Token provider and
/// ffmpeg into subtitleify's own folder. Tools that are already installed are
/// left alone unless `--force`.
pub fn run_setup(args: SetupArgs) {
    let (platform, dirs) = install_target();
    let root = managed_root().unwrap_or_else(|| dirs.bin.clone());
    println!(
        "  Installing into {}  {}",
        style(root.display()).cyan(),
        style(format!("({})", platform.label())).dim()
    );
    if args.no_ffmpeg {
        println!(
            "  {}",
            style("yt-dlp, Deno and the PO Token provider (~200 MB). ffmpeg is skipped.").dim()
        );
    } else {
        println!(
            "  {}",
            style("About 550 MB on disk — ffmpeg is most of it (--no-ffmpeg skips it).").dim()
        );
    }
    println!();

    let skip: &[Tool] = if args.no_ffmpeg { &[Tool::Ffmpeg] } else { &[] };
    let failed = run_for_each_tool(platform, &dirs, Mode::Setup { force: args.force }, skip);

    rule();
    if failed == 0 {
        ok("Ready. Run `subtitleify doctor` to check everything.");
    } else {
        fail(format!(
            "{failed} tool{} could not be installed.",
            if failed == 1 { "" } else { "s" }
        ));
    }
}

/// `subtitleify update`: brings the tools installed by `setup` up to their
/// latest versions.
pub fn run_update() {
    let (platform, dirs) = install_target();
    let root = managed_root().unwrap_or_else(|| dirs.bin.clone());
    println!("  Updating {}", style(root.display()).cyan());
    println!();

    let failed = run_for_each_tool(platform, &dirs, Mode::Update, &[]);

    rule();
    if failed == 0 {
        ok("Done.");
    } else {
        fail(format!(
            "{failed} tool{} could not be updated.",
            if failed == 1 { "" } else { "s" }
        ));
    }
}

/// Installs or updates every managed tool (except those in `skip`), printing
/// one line (or progress bar) per tool. Returns how many *failed* — a tool
/// that only matters for an optional feature and has no download for this
/// system is a warning, not a failure.
fn run_for_each_tool(platform: Platform, dirs: &Dirs, mode: Mode, skip: &[Tool]) -> usize {
    let fetch = HttpFetch::new();
    let mut failed = 0;

    for tool in Tool::MANAGED {
        if skip.contains(&tool) {
            continue;
        }
        let label = tool.label();

        if !supported(tool, platform) {
            let line = format!(
                "{} no download for {} — {}",
                name_col(label),
                platform.label(),
                manual_hint(tool)
            );
            if tool.is_required() {
                failed += 1;
                bad(line);
            } else {
                warn(line);
            }
            continue;
        }

        let before = installed_info(&dirs.bin, tool).map(|i| i.tag);
        let bar = download_bar(label);
        let verify = run_version_check(tool);
        let result = install(
            &fetch,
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

        match result {
            Ok(Outcome::Installed { tag, version }) => {
                // ffmpeg's tag is just "latest"; its own version is the useful one.
                let shown = match tool {
                    Tool::Ffmpeg => short_version(tool, &version),
                    _ => tag,
                };
                let was = match (&before, mode) {
                    (Some(old), Mode::Update) => format!("  (was {old})"),
                    _ => String::new(),
                };
                ok(format!(
                    "{} {}  {}{}",
                    name_col(label),
                    style(shown).cyan(),
                    style("installed, SHA-256 verified").dim(),
                    style(was).dim()
                ));
            }
            Ok(Outcome::AlreadyInstalled { tag }) => ok(format!(
                "{} {}  {}",
                name_col(label),
                style(tag.unwrap_or_else(|| "installed".to_string())).cyan(),
                style("already installed (use --force to reinstall)").dim()
            )),
            Ok(Outcome::UpToDate { tag }) => ok(format!(
                "{} {}  {}",
                name_col(label),
                style(tag).cyan(),
                style("is up to date").dim()
            )),
            Ok(Outcome::NotInstalled) => warn(format!(
                "{} {}",
                name_col(label),
                style("not installed by subtitleify — run `subtitleify setup`").dim()
            )),
            Err(e) => {
                failed += 1;
                bad(format!("{} {}", name_col(label), e));
            }
        }
    }
    failed
}

// ── doctor ────────────────────────────────────────────────────────────────────

/// Prints the status line for one tool. `required` tools make `doctor` fail
/// when missing; the others only produce a warning that points to `setup`
/// (plus `extra_hint`, e.g. the system package command). Returns `false`
/// only when a *required* tool is missing or does not run.
fn check_tool(tool: Tool, required: bool, extra_hint: Option<&str>) -> bool {
    let name = name_col(tool.name());
    match tools::locate(tool) {
        Some(found) => {
            let source = match found.source {
                Source::Managed => "managed",
                Source::System => "system",
            };
            match version_of(tool, &found.path) {
                Some(line) => {
                    ok(format!(
                        "{} {}  {}",
                        name,
                        style(short_version(tool, &line)).cyan(),
                        style(format!("{source} · {}", found.path.display())).dim()
                    ));
                    true
                }
                None => {
                    bad(format!(
                        "{} found at {} but it does not run",
                        name,
                        found.path.display()
                    ));
                    !required
                }
            }
        }
        None if required => {
            bad(format!(
                "{} not found — run {}",
                name,
                style("subtitleify setup").cyan()
            ));
            false
        }
        None => {
            let extra = extra_hint
                .map(|h| format!("  (or: {h})"))
                .unwrap_or_default();
            warn(format!(
                "{} not found — run {}{}",
                name,
                style("subtitleify setup").cyan(),
                style(extra).dim()
            ));
            true
        }
    }
}

/// `subtitleify doctor`: reports what is installed, where it comes from and
/// whether it runs. Exits with status 1 if `yt-dlp` or `deno` is missing.
pub fn run_doctor() {
    println!(
        "  system   {}",
        style(
            Platform::current()
                .map(|p| p.label())
                .unwrap_or_else(|| format!("{} {}", std::env::consts::OS, std::env::consts::ARCH))
        )
        .dim()
    );
    match managed_root() {
        Some(dir) => println!("  folder   {}", style(dir.display()).dim()),
        None => println!("  folder   {}", style("(no home folder)").dim()),
    }
    println!();

    // Needed by `download` and `languages`.
    let mut all_ok = true;
    for tool in [Tool::YtDlp, Tool::Deno] {
        all_ok &= check_tool(tool, true, None);
    }

    // PO Token: the provider, the plugin that talks to it, and the verdict.
    println!();
    check_tool(Tool::PotProvider, false, None);
    match tools::locate(Tool::PotPlugin) {
        Some(found) => ok(format!(
            "{} {}  {}",
            name_col(Tool::PotPlugin.name()),
            style("installed").cyan(),
            style(format!("managed · {}", found.path.display())).dim()
        )),
        None => warn(format!(
            "{} not found — run {}",
            name_col(Tool::PotPlugin.name()),
            style("subtitleify setup").cyan()
        )),
    }
    if managed_dirs().is_some_and(|d| pot_installed(&d)) {
        ok(format!(
            "{} ready — yt-dlp runs the provider when a video needs a token",
            name_col("PO Token")
        ));
    } else if po_token_server_reachable() {
        ok(format!(
            "{} a provider server answers on 127.0.0.1:4416",
            name_col("PO Token")
        ));
    } else {
        warn(format!(
            "{} no provider — some videos need one (see README Troubleshooting)",
            name_col("PO Token")
        ));
    }

    // Only `merge` needs these.
    println!();
    for tool in [Tool::Ffmpeg, Tool::Ffprobe] {
        check_tool(tool, false, Some(ffmpeg_install_hint()));
    }

    println!();
    match detect_browser() {
        Some(browser) => ok(format!(
            "{} {} (cookies can be read from it)",
            name_col("browser"),
            style(browser).cyan()
        )),
        None => warn(format!(
            "{} no supported browser found — age-restricted videos may fail",
            name_col("browser")
        )),
    }

    println!();
    rule();
    if all_ok {
        ok("Everything subtitleify needs is in place.");
    } else {
        fail("Something is missing — see above.");
    }
}

// ── tests ─────────────────────────────────────────────────────────────────────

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
        assert_eq!(
            short_version(Tool::Deno, "something else"),
            "something else"
        );
        assert_eq!(short_version(Tool::Ffprobe, "odd"), "odd");
        assert_eq!(short_version(Tool::PotProvider, "odd"), "odd");
    }

    #[test]
    fn there_is_a_manual_hint_for_every_tool() {
        for tool in [
            Tool::YtDlp,
            Tool::Deno,
            Tool::PotProvider,
            Tool::PotPlugin,
            Tool::Ffmpeg,
            Tool::Ffprobe,
        ] {
            assert!(!manual_hint(tool).is_empty());
        }
        assert!(manual_hint(Tool::Ffmpeg).contains("ffmpeg"));
        assert!(ffmpeg_install_hint().contains("ffmpeg"));
    }
}
