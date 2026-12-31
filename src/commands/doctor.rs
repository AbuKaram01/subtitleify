// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! `subtitleify doctor`: reports what is installed, where it comes from and
//! whether it runs.

use console::style;
use std::process::ExitCode;

use super::tool_display::{ffmpeg_install_hint, name_col, short_version};
use crate::core::tools::{self, managed_root, version_of, Platform, Source, Tool};
use crate::core::youtube::{po_token, Browser};
use crate::error::{Error, Result};
use crate::ui;

/// Checks everything subtitleify needs and prints a report. Fails if
/// `yt-dlp` or `deno` is missing or does not run; the other tools only
/// produce warnings, because they matter for optional features.
pub fn run() -> Result<ExitCode> {
    print_system_info();

    ui::blank();
    // Needed by `download` and `languages`.
    let mut all_ok = true;
    for tool in [Tool::YtDlp, Tool::Deno] {
        all_ok &= check_tool(tool, true, None);
    }

    ui::blank();
    check_po_token();

    // Only `merge` needs these.
    ui::blank();
    for tool in [Tool::Ffmpeg, Tool::Ffprobe] {
        check_tool(tool, false, Some(ffmpeg_install_hint()));
    }

    ui::blank();
    check_browser();

    ui::blank();
    ui::rule();
    if all_ok {
        ui::success("Everything subtitleify needs is in place.");
        Ok(ExitCode::SUCCESS)
    } else {
        Err(Error::new("Something is missing — see above."))
    }
}

fn print_system_info() {
    let system = Platform::current().map_or_else(
        || format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        Platform::label,
    );
    println!("  system   {}", style(system).dim());

    match managed_root() {
        Some(dir) => println!("  folder   {}", style(dir.display()).dim()),
        None => println!("  folder   {}", style("(no home folder)").dim()),
    }
}

/// Prints the status line for one tool. A `required` tool that is missing
/// fails the check; any other produces only a warning that points to `setup`
/// (plus `extra_hint`, e.g. the system package command). Returns `false`
/// only when a *required* tool is missing or does not run.
fn check_tool(tool: Tool, required: bool, extra_hint: Option<&str>) -> bool {
    let name = name_col(tool.name());
    let Some(found) = tools::locate(tool) else {
        return report_missing(&name, required, extra_hint);
    };

    let source = match found.source {
        Source::Managed => "managed",
        Source::System => "system",
    };
    match version_of(tool, &found.path) {
        Some(line) => {
            ui::success(format!(
                "{name} {}  {}",
                style(short_version(tool, &line)).cyan(),
                style(format!("{source} · {}", found.path.display())).dim()
            ));
            true
        }
        None => {
            ui::failure(format!(
                "{name} found at {} but it does not run",
                found.path.display()
            ));
            !required
        }
    }
}

/// Reports a tool that was not found. Returns `false` for a required one.
fn report_missing(name: &str, required: bool, extra_hint: Option<&str>) -> bool {
    let run_setup = style("subtitleify setup").cyan();
    if required {
        ui::failure(format!("{name} not found — run {run_setup}"));
        return false;
    }

    let extra = extra_hint
        .map(|hint| format!("  (or: {hint})"))
        .unwrap_or_default();
    ui::warning(format!(
        "{name} not found — run {run_setup}{}",
        style(extra).dim()
    ));
    true
}

/// The PO Token setup: the provider, the plugin that talks to it, and a
/// verdict on whether yt-dlp will be able to get tokens.
fn check_po_token() {
    check_tool(Tool::PotProvider, false, None);

    let plugin_name = name_col(Tool::PotPlugin.name());
    match tools::locate(Tool::PotPlugin) {
        Some(found) => ui::success(format!(
            "{plugin_name} {}  {}",
            style("installed").cyan(),
            style(format!("managed · {}", found.path.display())).dim()
        )),
        None => ui::warning(format!(
            "{plugin_name} not found — run {}",
            style("subtitleify setup").cyan()
        )),
    }

    let verdict_name = name_col("PO Token");
    if po_token::managed_provider_installed() {
        ui::success(format!(
            "{verdict_name} ready — yt-dlp runs the provider when a video needs a token"
        ));
    } else if po_token::server_reachable() {
        ui::success(format!(
            "{verdict_name} a provider server answers on {}",
            po_token::server_address()
        ));
    } else {
        ui::warning(format!(
            "{verdict_name} no provider — some videos need one (see README Troubleshooting)"
        ));
    }
}

fn check_browser() {
    let name = name_col("browser");
    match Browser::detect() {
        Some(browser) => ui::success(format!(
            "{name} {} (cookies can be read from it)",
            style(browser).cyan()
        )),
        None => ui::warning(format!(
            "{name} no supported browser found — age-restricted videos may fail"
        )),
    }
}
