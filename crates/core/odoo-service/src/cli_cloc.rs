//! Port of `odoo/cli/cloc.py` (unit: cli-base).

// Nothing of the prelude is used by this command; the glob import is the
// file header convention of the port.
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_tools::cloc::Cloc;

use crate::cli_command::{ArgSpec, format_help, parse_config, parse_known_args, prog_for};

/// The `description` of the Python `Cloc` command (the argparse help).
const DESCRIPTION: &str = "\
Odoo cloc is a tool to count the number of relevant lines written
in Python, Javascript or XML. This can be used as rough metric for
pricing maintenance of customizations.

It has two modes of operation, either by providing a path:

    odoo-bin cloc -p module_path

Or by providing the name of a database:

    odoo-bin --addons-path=dirs cloc -d database

In the latter mode, only the custom code is accounted for.
";

/// The options of `Cloc.run` (added to the parser in the Python source).
fn cloc_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::opt("database", Some('d'), "--database", "Database name"),
        ArgSpec::append("path", Some('p'), "--path", "File or directory path"),
        ArgSpec::count("verbose", Some('v'), "--verbose", ""),
    ]
}

/// `Cloc.run(args)`: count lines of code per modules.
pub async fn run(args: Vec<String>) -> i32 {
    let specs = cloc_arg_specs();
    let all_args: Vec<String> = args.iter().cloned().chain(["--no-http".to_string()]).collect();
    // opt, unknown = self.parser.parse_known_args(args + ['--no-http'])
    let opt = match parse_known_args(&specs, &all_args) {
        Ok(opt) => opt,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };
    // if not opt.database and not opt.path:
    //     self.parser.print_help()
    //     sys.exit()
    if opt.str("database").is_none() && opt.list("path").is_empty() {
        print!("{}", format_help(&specs, &prog_for("cloc"), DESCRIPTION));
        return 0;
    }

    let mut cloc = Cloc::new();
    let mut unknown = opt.unknown.clone();
    if let Some(database) = opt.str("database") {
        if database.contains(',') {
            eprintln!("-d/--database has multiple databases, please provide a single one");
            return 1;
        }
        // config.parse_config(['-d', opt.database] + unknown, setup_logging=True)
        let mut parse_args = vec!["-d".to_string(), database.to_string()];
        parse_args.append(&mut unknown);
        if let Err(err) = parse_config(&parse_args) {
            eprintln!("{err}");
            return 2;
        }
        let db_names = odoo::config::config().db_name.clone().unwrap_or_default();
        // c.count_database(config['db_name'][0]) — implemented in
        // odoo_tools::cloc, it needs the ORM (registry and environment).
        if let Some(database) = db_names.first() {
            cloc.count_database(database);
        }
    }
    for path in opt.list("path") {
        // c.count_path(i)
        if let Err(err) = cloc.count_path(path, None) {
            eprintln!("{err}");
            return 1;
        }
    }
    // c.report(opt.verbose) — the Rust report() returns the text instead of
    // printing it.
    print!("{}", cloc.report(opt.count("verbose") > 0, None));
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options_and_unknown_arguments() {
        let specs = cloc_arg_specs();
        let opt = parse_known_args(&specs, &args(&["-d", "base", "--no-http"])).unwrap();
        assert_eq!(opt.str("database"), Some("base"));
        assert!(opt.list("path").is_empty());
        // '--no-http' is forwarded to config.parse_config
        assert_eq!(opt.unknown, args(&["--no-http"]));
        assert_eq!(opt.count("verbose"), 0);

        let opt = parse_known_args(&specs, &args(&["-p", "mod1", "--path=mod2", "-vv"])).unwrap();
        assert_eq!(opt.list("path"), &["mod1".to_string(), "mod2".to_string()]);
        assert_eq!(opt.count("verbose"), 2);
    }

    #[test]
    fn run_without_options_prints_the_help() {
        let code = futures::executor::block_on(run(Vec::new()));
        // self.parser.print_help(); sys.exit() — exit code 0
        assert_eq!(code, 0);
    }

    #[test]
    fn run_counts_the_lines_of_a_path() {
        // The path mode needs no database and no configuration: the arguments
        // are turned into the Cloc::count_path() call of odoo-tools.
        let root = std::env::temp_dir().join(format!(
            "odoo_cli_cloc_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("__init__.py"),
            "# a comment\nvalue = 1\n\n\ndef f():\n    return 2\n",
        )
        .unwrap();
        std::fs::write(root.join("data.xml"), "<a>\n  <b/>\n</a>\n").unwrap();
        std::fs::write(root.join("notes.txt"), "not counted\n").unwrap();

        let code = futures::executor::block_on(run(vec![
            "-p".to_string(),
            root.to_string_lossy().to_string(),
        ]));
        assert_eq!(code, 0);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn run_rejects_multiple_databases() {
        // The ',' check happens before any database is opened, so the exit
        // code can be asserted without PostgreSQL.
        let code = futures::executor::block_on(run(args(&["-d", "a,b"])));
        assert_eq!(code, 1);
    }
}
