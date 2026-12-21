//! Port of `odoo/cli/help.py` (unit: cli-base).

// Nothing of the prelude is used by this command; the glob import is the
// file header convention of the port.
#[allow(unused_imports)]
use odoo::prelude::*;

use crate::cli_command::{COMMANDS, prog_name};

/// The `Help.template` (a `textwrap.dedent`ed string, with the same
/// placeholders).
const TEMPLATE: &str = "\
usage: {prog_name} [--addons-path=PATH,...] <command> [...]

Odoo {version}
Available commands:

{command_list}

Use '{prog_name} server --help' for regular server options.
Use '{prog_name} <command> --help' for other individual commands options.
";

/// The rendered help: the command list of the Python `Help.run`, the commands
/// sorted by name with a padded name column.
pub fn render_help(prog_name: &str) -> String {
    // Python reloads the internal commands and the addon commands here
    // (load_internal_commands(), load_addons_commands()); the COMMANDS table
    // is already complete in the Rust port.
    let mut names: Vec<&'static str> = COMMANDS.iter().map(|command| command.name).collect();
    // for cmd_name, cmd in sorted(commands.items())
    names.sort_unstable();

    let padding = names.iter().map(|name| name.chars().count()).max().unwrap_or(0) + 2;
    let command_list = names
        .iter()
        .map(|name| {
            let command = COMMANDS.iter().find(|c| c.name == *name).unwrap();
            // (cmd.__doc__ or "").strip()
            format!("    {name:<padding$}{}", command.description, padding = padding)
        })
        .collect::<Vec<_>>()
        .join("\n");

    TEMPLATE
        .replace("{prog_name}", prog_name)
        .replace("{version}", odoo::release::VERSION)
        .replace("{command_list}", &command_list)
}

/// `Help.run(args)`: display the list of available commands.
pub async fn run(args: Vec<String>) -> i32 {
    let _ = args;
    // print(Help.template.format(...)) — println adds the newline of print().
    println!("{}", render_help(&prog_name()));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_lists_the_commands_sorted() {
        let help = render_help("odoo-bin");
        // The template lines. (render_help() returns the template, which ends
        // with one newline; run()'s println adds the newline of Python's
        // print() on top of it.)
        assert!(help.starts_with("usage: odoo-bin [--addons-path=PATH,...] <command> [...]\n\n"), "{help}");
        assert!(help.contains("\nOdoo 20.0+e-20261219\nAvailable commands:\n\n"), "{help}");
        assert!(
            help.ends_with(
                "Use 'odoo-bin server --help' for regular server options.\n\
                 Use 'odoo-bin <command> --help' for other individual commands options.\n"
            ),
            "{help}"
        );

        // The commands, sorted by name, each with its description.
        let expected = [
            ("cloc", "Count lines of code per modules"),
            ("db", "Create, drop, dump, load databases"),
            ("deploy", "Deploy a module on an Odoo instance"),
            ("duplicate", "Populate database via duplication of existing data for testing/demo purposes"),
            ("help", "Display the list of available commands"),
            ("i18n", "Import, export, setup languages and internationalization files"),
            ("module", "Manage modules, install demo data"),
            ("neutralize", "Neutralize a production database for testing: no emails sent, etc."),
            ("obfuscate", "Obfuscate data in a given odoo database"),
            ("scaffold", "Generates an Odoo module skeleton."),
            ("server", "Start the odoo server (default command)"),
            ("shell", "Start odoo in an interactive shell"),
            ("start", "Quickly start the odoo server with default options"),
            ("upgrade_code", "Rewrite the entire source code using the scripts found at /odoo/upgrade_code"),
        ];
        // padding = max(len(name)) + 2, upgrade_code being the longest name.
        let mut command_list = String::new();
        for (name, description) in expected {
            command_list.push_str(&format!("    {name:<14}{description}\n"));
        }
        assert!(help.contains(&command_list), "{help}");
    }

    #[test]
    fn run_prints_and_exits_zero() {
        let code = futures::executor::block_on(run(Vec::new()));
        assert_eq!(code, 0);
    }
}
