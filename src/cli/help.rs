// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 AbuKaram01

//! Grouped command list for the top-level `--help`.
//!
//! clap prints subcommands as one flat list. subtitleify has two kinds of
//! commands — the ones that look after its tools and the ones that do the
//! actual work — so the list is rendered here instead, with a blank line
//! between the groups, and spliced into clap's help template.

use clap::Command;

/// The subcommands in the order `--help` lists them. Each inner slice is one
/// visual group; groups are separated by a blank line.
const COMMAND_GROUPS: &[&[&str]] = &[
    // Looking after the tools subtitleify depends on.
    &["setup", "doctor", "update"],
    // The actual work.
    &["languages", "download", "merge"],
    // clap's built-in `help` subcommand.
    &["help"],
];

/// Returns `command` with a help template that lists its subcommands in
/// [`COMMAND_GROUPS`] order, one blank line between groups.
pub fn with_grouped_commands(mut command: Command) -> Command {
    // Building the command adds clap's implicit `help` subcommand, which has
    // to be part of the list as well.
    command.build();

    let commands = render_commands(&command);
    // `{options}` renders the argument list only, without its heading.
    let options_heading = heading("Options", &command);
    let template = format!(
        "{{before-help}}{{about-with-newline}}\n\
         {{usage-heading}} {{usage}}\n\n\
         {commands}\n\n\
         {options_heading}\n\
         {{options}}{{after-help}}"
    );
    command.help_template(template)
}

/// `title:` in the heading style of `command`'s help.
fn heading(title: &str, command: &Command) -> String {
    let header = command.get_styles().get_header();
    format!("{header}{title}:{header:#}")
}

/// Renders the `Commands:` section: the visible subcommands of `command`,
/// grouped as in [`COMMAND_GROUPS`]. A subcommand missing from every group
/// is still listed (in a group of its own, last) rather than silently hidden.
fn render_commands(command: &Command) -> String {
    let visible: Vec<&Command> = command
        .get_subcommands()
        .filter(|sub| !sub.is_hide_set())
        .collect();
    let name_width = visible
        .iter()
        .map(|sub| sub.get_name().len())
        .max()
        .unwrap_or(0);

    let mut groups: Vec<Vec<&Command>> = COMMAND_GROUPS
        .iter()
        .map(|names| {
            names
                .iter()
                .filter_map(|name| visible.iter().copied().find(|sub| sub.get_name() == *name))
                .collect()
        })
        .collect();
    let ungrouped: Vec<&Command> = visible
        .iter()
        .copied()
        .filter(|sub| !is_grouped(sub.get_name()))
        .collect();
    groups.push(ungrouped);

    let literal = command.get_styles().get_literal();

    let body = groups
        .iter()
        .filter(|group| !group.is_empty())
        .map(|group| {
            group
                .iter()
                .map(|sub| {
                    let name = sub.get_name();
                    let padding = " ".repeat(name_width - name.len());
                    let about = sub.get_about().map(ToString::to_string).unwrap_or_default();
                    format!("  {literal}{name}{literal:#}{padding}  {about}")
                })
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n");

    format!("{}\n{body}", heading("Commands", command))
}

fn is_grouped(name: &str) -> bool {
    COMMAND_GROUPS.iter().any(|group| group.contains(&name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Cli;
    use clap::CommandFactory;

    #[test]
    fn every_subcommand_belongs_to_a_group() {
        let mut command = Cli::command();
        command.build();
        for sub in command.get_subcommands().filter(|sub| !sub.is_hide_set()) {
            assert!(
                is_grouped(sub.get_name()),
                "`{}` is missing from COMMAND_GROUPS",
                sub.get_name()
            );
        }
    }

    #[test]
    fn every_grouped_name_is_a_real_subcommand() {
        let mut command = Cli::command();
        command.build();
        for name in COMMAND_GROUPS.iter().flat_map(|group| group.iter()) {
            assert!(
                command.find_subcommand(name).is_some(),
                "`{name}` is listed in COMMAND_GROUPS but does not exist"
            );
        }
    }
}
