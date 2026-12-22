//! Port of `odoo/cli/start.py` (unit: cli-base).

use std::path::{Path, PathBuf};

use odoo::prelude::*;

use crate::cli_command::{ArgSpec, Namespace, parse_known_args};

/// `odoo.modules.module.MANIFEST_NAMES`.
const MANIFEST_NAMES: [&str; 1] = ["__manifest__.py"];

/// The option specs of `Start.run`: `--path` and `-d/--database` (added to
/// the parser in the Python source).
fn start_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::opt(
            "path",
            None,
            "--path",
            "Directory where your project's modules are stored (will autodetect from current dir)",
        )
        .with_default("."),
        ArgSpec::opt(
            "db_name",
            Some('d'),
            "--database",
            "Specify the database name (default to project's directory name",
        ),
    ]
}

/// `Start.get_module_list(path)`: the names of the modules directly below
/// `path` (the subdirectories holding a manifest file).
pub fn get_module_list(path: &Path) -> Vec<String> {
    // mods = itertools.chain.from_iterable(
    //     glob.glob(os.path.join(path, '*/%s' % mname)) for mname in MANIFEST_NAMES)
    // return [mod.split(os.path.sep)[-2] for mod in mods]
    let mut mods = Vec::new();
    for manifest_name in MANIFEST_NAMES {
        let Ok(entries) = std::fs::read_dir(path) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let module_dir = entry.path();
            if module_dir.is_dir() && module_dir.join(manifest_name).is_file() {
                if let Some(name) = module_dir.file_name().and_then(|n| n.to_str()) {
                    mods.push(name.to_string());
                }
            }
        }
    }
    // glob.glob() has no defined order; sort the result to be deterministic.
    mods.sort();
    mods
}

/// `is_path_in_module(path)`: whether `path` or one of its parents is an
/// addon module.
///
/// (Python goes through `Manifest._from_path`, which reads and parses the
/// manifest through `tools.file_open`; for a local directory this reduces to
/// the presence of a manifest file, which is what is checked here — the
/// Manifest class itself is ported by the modules unit.)
pub fn is_path_in_module(path: &Path) -> bool {
    let mut path = Some(path);
    while let Some(dir) = path {
        if MANIFEST_NAMES.iter().any(|manifest_name| dir.join(manifest_name).is_file()) {
            return true;
        }
        path = dir.parent();
    }
    false
}

/// `os.path.expanduser`: a leading `~` is the home directory (`~user` is not
/// expanded).
fn expand_user(path: &str) -> String {
    if let Some(rest) = path.strip_prefix('~') {
        if rest.is_empty() || rest.starts_with('/') || rest.starts_with('\\') {
            let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
            if let Some(home) = home {
                return format!("{}{}", home.to_string_lossy(), rest);
            }
        }
    }
    path.to_string()
}

/// `os.path.expandvars`: `$NAME`, `${NAME}` and `%NAME%` on Windows; names
/// missing from the environment are left as they are.
fn expand_vars(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut chars = path.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '$' {
            let rest = &path[i + 1..];
            let (name, skip) = if let Some(braced) = rest.strip_prefix('{') {
                match braced.find('}') {
                    Some(end) => (&braced[..end], end + 2),
                    None => (rest, rest.len()),
                }
            } else {
                let end = rest
                    .char_indices()
                    .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_'))
                    .map(|(idx, _)| idx)
                    .unwrap_or(rest.len());
                (&rest[..end], end)
            };
            if !name.is_empty() {
                if let Ok(value) = std::env::var(name) {
                    out.push_str(&value);
                    for (_, c) in chars.by_ref().take(skip) {
                        let _ = c;
                    }
                    continue;
                }
            }
            out.push('$');
        } else if c == '%' {
            // Windows: %NAME%
            let rest = &path[i + 1..];
            if let Some(end) = rest.find('%') {
                let name = &rest[..end];
                if let Ok(value) = std::env::var(name) {
                    out.push_str(&value);
                    for (_, c) in chars.by_ref().take(end + 1) {
                        let _ = c;
                    }
                    continue;
                }
            }
            out.push('%');
        } else {
            out.push(c);
        }
    }
    out
}

/// `os.path.abspath(os.path.expanduser(os.path.expandvars(args.path)))`.
fn abspath_expand(path: &str) -> String {
    crate::cli_command::abspath(&expand_vars(&expand_user(path)))
}

/// The `--path` / `-p` options are removed from the command arguments before
/// it is handed to the server (the `to_remove()` closure of `Start.run`).
fn without_path_options(cmdargs: &[String]) -> Vec<String> {
    let to_remove = |i: usize| -> bool {
        cmdargs[i] == "-p"
            || cmdargs[i].starts_with("--path")
            || (i > 0 && (cmdargs[i - 1] == "-p" || cmdargs[i - 1] == "--path"))
    };
    let keep: Vec<bool> = (0..cmdargs.len()).map(|i| !to_remove(i)).collect();
    cmdargs
        .iter()
        .zip(keep)
        .filter(|(_, keep)| *keep)
        .map(|(value, _)| value.clone())
        .collect()
}

/// `db._create_empty_database(db_name)` + `config['init']['base'] = True` /
/// `except DatabaseExists: pass` of `Start.run` (`odoo.modules.db`).
async fn create_empty_database_and_enable_base(db_name: &str) -> OdooResult<()> {
    match odoo_modules::db::_create_empty_database(db_name).await {
        Ok(()) => {
            // config['init']['base'] = True
            odoo::config::update_config(|config| config.init.push("base".to_string()));
            Ok(())
        }
        // except DatabaseExists as e: pass
        Err(OdooError::UserError(_)) => Ok(()),
        // except Exception as e: raise SystemExit("Could not create database `%s`. (%s)")
        Err(err) => Err(OdooError::user(format!(
            "Could not create database `{}`. ({err})",
            Value::from(db_name).py_repr(),
        ))),
    }
}

/// `Start.run(cmdargs)`: quickly start the odoo server with default options.
pub async fn run(cmdargs: Vec<String>) -> i32 {
    let specs = start_arg_specs();
    // args, _unknown = self.parser.parse_known_args(args=cmdargs)
    let parsed: Namespace = match parse_known_args(&specs, &cmdargs) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };

    // When in a virtualenv, by default use it's path rather than the cwd
    let mut path = parsed.str("path").unwrap_or(".").to_string();
    if path == "." {
        if let Ok(virtual_env) = std::env::var("VIRTUAL_ENV") {
            path = virtual_env;
        }
    }
    let mut project_path = PathBuf::from(abspath_expand(&path));
    let mut db_name: Option<String> = None;
    if is_path_in_module(&project_path) {
        // started in a module so we choose this module name for database
        db_name = project_path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string);
        // go to the parent's directory of the module root
        let parent = project_path
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_default();
        project_path = PathBuf::from(abspath_expand(&parent));
    }

    let mut cmdargs = cmdargs;
    // check if one of the subfolders has at least one module
    let mods = get_module_list(&project_path);
    if !mods.is_empty() && !cmdargs.iter().any(|arg| arg == "--addons-path") {
        cmdargs.push(format!("--addons-path={}", project_path.display()));
    }

    let db_name = match parsed.str("db_name") {
        Some(db_name) => db_name.to_string(),
        None => {
            // args.db_name = db_name or project_path.split(os.path.sep)[-1]
            let db_name = db_name.unwrap_or_else(|| {
                project_path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default()
                    .to_string()
            });
            cmdargs.push("-d".to_string());
            cmdargs.push(db_name.clone());
            db_name
        }
    };

    // TODO: forbid some database names ? eg template1, ...
    // try: _create_empty_database(args.db_name); config['init']['base'] = True
    // except DatabaseExists as e: pass
    // except Exception as e: sys.exit("Could not create database `%s`. (%s)" % ...)
    if let Err(err) = create_empty_database_and_enable_base(&db_name).await {
        eprintln!("Could not create database `{db_name}`. ({err})");
        return 1;
    }

    if !cmdargs.iter().any(|arg| arg == "--db-filter") {
        cmdargs.push(format!("--db-filter=^{db_name}$"));
    }

    // Remove --path /-p options from the command arguments
    let cmdargs = without_path_options(&cmdargs);

    // main(cmdargs)
    crate::cli_server::main(cmdargs).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir_unique(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("odoo_cli_start_test_{name}_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn module_list_finds_the_modules_below_the_path() {
        let root = temp_dir_unique("module_list");
        for name in ["mymodule", "other_module"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
            std::fs::write(root.join(name).join("__manifest__.py"), "{}").unwrap();
        }
        // a directory without a manifest is not a module
        std::fs::create_dir_all(root.join("not_a_module")).unwrap();
        // a nested module is not part of the list
        std::fs::create_dir_all(root.join("mymodule").join("sub")).unwrap();
        std::fs::write(root.join("mymodule").join("sub").join("__manifest__.py"), "{}").unwrap();

        let mut mods = get_module_list(&root);
        mods.sort();
        assert_eq!(mods, vec!["mymodule", "other_module"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn path_in_module_walks_up_to_the_manifest() {
        let root = temp_dir_unique("path_in_module");
        let module = root.join("mymodule");
        let inside = module.join("models").join("deep");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::write(module.join("__manifest__.py"), "{}").unwrap();

        assert!(is_path_in_module(&inside));
        assert!(is_path_in_module(&module));
        assert!(!is_path_in_module(&root));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn path_options_are_removed_from_the_command_arguments() {
        // to_remove(i, l): '-p' or anything starting with '--path', and the
        // value right after '-p'/'--path'
        let cmdargs = ["-d", "base", "--path", "sub", "--path=x", "-p", "y", "-z"];
        let cmdargs: Vec<String> = cmdargs.iter().map(|s| s.to_string()).collect();
        assert_eq!(
            without_path_options(&cmdargs),
            vec!["-d".to_string(), "base".to_string(), "-z".to_string()]
        );
        assert_eq!(without_path_options(&[]), Vec::<String>::new());
    }

    #[test]
    fn expand_and_absolute_paths() {
        // $NAME / ${NAME} / %NAME% expansion, from the environment
        std::env::set_var("ODOO_CLI_TEST_VAR", "expanded");
        assert_eq!(expand_vars("$ODOO_CLI_TEST_VAR"), "expanded");
        assert_eq!(expand_vars("a${ODOO_CLI_TEST_VAR}b"), "aexpandedb");
        assert_eq!(expand_vars("a%ODOO_CLI_TEST_VAR%b"), "aexpandedb");
        assert_eq!(expand_vars("$UNSET_ZZ_VAR"), "$UNSET_ZZ_VAR");
        assert_eq!(expand_vars("no vars"), "no vars");
        std::env::remove_var("ODOO_CLI_TEST_VAR");

        // the current directory makes relative paths absolute
        let cwd = std::env::current_dir().unwrap();
        let abs = abspath_expand("sub/dir");
        assert_eq!(abs, cwd.join("sub").join("dir").to_string_lossy().to_string());

        // `.` and `..` components are resolved
        let abs = crate::cli_command::abspath(&format!("{}/x/../y/./z", cwd.to_string_lossy()));
        assert_eq!(abs, cwd.join("y").join("z").to_string_lossy().to_string());
    }

    #[test]
    fn run_parses_the_options_and_defaults_the_database_name() {
        // The option specs and their defaults: `parsed` mirrors the argparse
        // Namespace of Start.run. Note Python's --path has no -p short form.
        let specs = start_arg_specs();
        let parsed = parse_known_args(
            &specs,
            &["--path", "somewhere", "--unknown", "x"]
                .iter()
                .map(|s| s.to_string())
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(parsed.str("path"), Some("somewhere"));
        assert_eq!(parsed.str("db_name"), None);
        // the unknown options stay in the list handed to the server
        assert_eq!(parsed.unknown, vec!["--unknown".to_string(), "x".to_string()]);

        let parsed = parse_known_args(
            &specs,
            &["-d", "base"].iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        )
        .unwrap();
        assert_eq!(parsed.str("db_name"), Some("base"));
        assert_eq!(parsed.str("path"), Some("."));

        // run() itself needs the database creation of the modules unit; it is
        // not called here.
    }
}
