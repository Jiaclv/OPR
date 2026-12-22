//! Port of `odoo/cli/command.py` (unit: cli-base).
//!
//! Python discovers the commands by importing every `odoo/cli/*.py` module,
//! whose `Command` subclasses register themselves into the `commands` dict
//! through `__init_subclass__`; the Rust port has the static [`COMMANDS`]
//! table instead (same names, same order as `load_internal_commands()`, i.e.
//! the directory listing). Every command exports `pub async fn run(args)`,
//! the `Command.run(args)` of the Python source, returning the code of the
//! `sys.exit` it would raise. The `argparse` parser each Python command
//! builds is replaced by the minimal parser at the bottom of this module
//! ([`ArgSpec`], [`parse_known_args`], [`parse_args`], [`format_help`]).

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::OnceLock;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

/// `COMMAND_NAME_RE`: a command name is a Python identifier, compiled with
/// `re.I` (so upper case letters are accepted too).
static COMMAND_NAME_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^[a-z][a-z0-9_]*$").unwrap());

/// `PROG_NAME = Path(sys.argv[0]).name`.
pub fn prog_name() -> String {
    prog_name_from(std::env::args().next().as_deref())
}

/// [`prog_name`] with an injectable `sys.argv[0]`.
pub fn prog_name_from(argv0: Option<&str>) -> String {
    match argv0 {
        Some(argv0) => Path::new(argv0)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(argv0)
            .to_string(),
        None => String::new(),
    }
}

/// `Command.is_valid_name(name)`.
pub fn is_valid_name(name: &str) -> bool {
    COMMAND_NAME_RE.is_match(name)
}

// ---------------------------------------------------------------------------
// The command table
// ---------------------------------------------------------------------------

/// The boxed future every command entry point returns.
pub type BoxedRun = Pin<Box<dyn Future<Output = i32> + Send>>;

/// The signature of `Command.run(args)`: the command arguments (`args`, what
/// follows the command name on the command line), the returned value is the
/// argument of the `sys.exit` the Python source raises (`0`, `1`, `2`).
pub type RunFn = fn(Vec<String>) -> BoxedRun;

/// A CLI command (`class Command`): its name, the one-line description shown
/// by `odoo help` (the Python class docstring) and its `run` entry point.
pub struct Command {
    pub name: &'static str,
    pub description: &'static str,
    /// `Command.run(args)`.
    pub run: RunFn,
}

impl Command {
    /// `Command.prog`: the usage line prefix of the command's parser.
    pub fn prog(&self) -> String {
        prog_for(self.name)
    }
}

/// `Command.prog` for the command `name`, with an injectable `PROG_NAME`.
pub fn prog_for_from(prog_name: &str, name: &str) -> String {
    format!("{prog_name} [--addons-path=PATH,...] {name}")
}

/// `Command.prog` for the command `name`.
pub fn prog_for(name: &str) -> String {
    prog_for_from(&prog_name(), name)
}

// ---------------------------------------------------------------------------
// Shared helpers for the `os.path` bits of the commands' Python source.
// ---------------------------------------------------------------------------

/// `os.path.abspath`: make `path` absolute against the current directory and
/// drop the `.` and `..` components, without touching the filesystem.
pub fn abspath(path: &str) -> String {
    let path = Path::new(path);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut normalized = std::path::PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized.to_string_lossy().to_string()
}

/// `Command.run` of this unit's commands: box the async entry point.
fn run_cloc(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_cloc::run(args))
}
fn run_deploy(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_deploy::run(args))
}
fn run_duplicate(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_duplicate::run(args))
}
fn run_help(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_help::run(args))
}
fn run_neutralize(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_neutralize::run(args))
}
fn run_db(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_db::run(args))
}
fn run_i18n(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_i18n::run(args))
}
fn run_module(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_module::run(args))
}
fn run_obfuscate(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_obfuscate::run(args))
}
fn run_scaffold(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_scaffold::run(args))
}
fn run_shell(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_shell::run(args))
}
fn run_upgrade_code(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_upgrade_code::run(args))
}
fn run_server(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_server::run(args))
}
fn run_start(args: Vec<String>) -> BoxedRun {
    Box::pin(crate::cli_start::run(args))
}

/// All the commands (`odoo.cli.command.commands`), in the order
/// `load_internal_commands()` registers them: the listing of `odoo/cli/`.
pub static COMMANDS: [Command; 14] = [
    Command { name: "cloc", description: "Count lines of code per modules", run: run_cloc },
    Command { name: "db", description: "Create, drop, dump, load databases", run: run_db },
    Command { name: "deploy", description: "Deploy a module on an Odoo instance", run: run_deploy },
    Command { name: "duplicate", description: "Populate database via duplication of existing data for testing/demo purposes", run: run_duplicate },
    Command { name: "help", description: "Display the list of available commands", run: run_help },
    Command { name: "i18n", description: "Import, export, setup languages and internationalization files", run: run_i18n },
    Command { name: "module", description: "Manage modules, install demo data", run: run_module },
    Command { name: "neutralize", description: "Neutralize a production database for testing: no emails sent, etc.", run: run_neutralize },
    Command { name: "obfuscate", description: "Obfuscate data in a given odoo database", run: run_obfuscate },
    Command { name: "scaffold", description: "Generates an Odoo module skeleton.", run: run_scaffold },
    Command { name: "server", description: "Start the odoo server (default command)", run: run_server },
    Command { name: "shell", description: "Start odoo in an interactive shell", run: run_shell },
    Command { name: "start", description: "Quickly start the odoo server with default options", run: run_start },
    Command { name: "upgrade_code", description: "Rewrite the entire source code using the scripts found at /odoo/upgrade_code", run: run_upgrade_code },
];

/// `odoo.cli.COMMAND`: the name of the command being run (read by the test
/// harness of the Python source, `tests/common.py`).
pub static COMMAND: OnceLock<String> = OnceLock::new();

/// The `--addons-path` parsed by [`main`] before the command ran. Python's
/// ConfigManager persists it across the second parse
/// (`tools/config.py:680`, `_load_cli_options`); `odoo::config::parse_config`
/// builds the configuration from scratch, so the value is carried over by
/// [`parse_config`].
static PRE_PARSED_ADDONS_PATH: OnceLock<Vec<String>> = OnceLock::new();

/// `find_command(name)`: get command by name.
///
/// Python also imports `odoo.cli.<name>` and the addon `cli` scripts on
/// demand (`load_internal_commands()`, `load_addons_commands()`); here the
/// table is complete at compile time.
pub fn find_command(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|command| command.name == name)
}

/// The command and command arguments of a full command line (`main`).
fn split_command_args(args: &[String]) -> (String, Vec<String>) {
    // if len(args) and not args[0].startswith('-'):
    //     # Command specified, search for it
    if let Some(first) = args.first() {
        if !first.starts_with('-') {
            return (first.clone(), args[1..].to_vec());
        }
    }
    // elif '-h' in args or '--help' in args:
    //     # No command specified, but help is requested
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        let rest = args
            .iter()
            .filter(|arg| arg.as_str() != "-h" && arg.as_str() != "--help")
            .cloned()
            .collect();
        return ("help".to_string(), rest);
    }
    // else:
    //     # No command specified, default command used
    ("server".to_string(), args.to_vec())
}

/// `odoo.tools.config.parse_config(args, setup_logging=True)`, the shared
/// entry point of the commands: parse into the global configuration, set up
/// the logging, and restore the `--addons-path` of the pre-parse of [`main`].
pub fn parse_config(args: &[String]) -> OdooResult<()> {
    odoo::config::parse_config(args)?;
    if let Some(addons_path) = PRE_PARSED_ADDONS_PATH.get() {
        if odoo::config::config().addons_path.is_empty() {
            odoo::config::update_config(|config| config.addons_path = addons_path.clone());
        }
    }
    Ok(())
}

/// Drive an odoo-modules future to completion in place: the loading/convert
/// machinery holds non-`Send` XML nodes across its awaits (and `db::dump`
/// its `&mut dyn Write`), so those futures cannot cross the `Send`-bounded
/// command futures of [`BoxedRun`]. This is the `block_on_loading` pattern of
/// odoo-modules itself: on a multi-thread runtime the worker blocks
/// (`block_in_place` keeps the other workers alive), without a runtime a
/// temporary current-thread one drives the future. (`block_in_place` is a
/// no-go on a *current-thread* runtime — the caller is expected to run the
/// commands on the multi-thread runtime of `crates/core/odoo-server`.)
pub(crate) fn block_on_modules<T>(future: impl std::future::Future<Output = OdooResult<T>>) -> OdooResult<T> {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(future)),
        Err(_) => futures::executor::block_on(future),
    }
}

/// `command.main()`: the entry point of the `odoo` binary.
///
/// `args` is `sys.argv` (including `argv[0]`); the returned code is the
/// argument of Python's `sys.exit` — the binary of `crates/core/odoo-server`
/// passes it to `std::process::exit`.
pub async fn main(args: Vec<String>) -> i32 {
    let mut args: Vec<String> = args.into_iter().skip(1).collect();

    // The only shared option is '--addons-path=' needed to discover additional
    // commands from modules
    if args.len() > 1 && args[0].starts_with("--addons-path=") && !args[1].starts_with('-') {
        // parse only the addons-path, do not setup the logger...
        let addons_path_arg = args.remove(0);
        let outcome = std::cell::RefCell::new(None);
        odoo::config::update_config(|config| {
            *outcome.borrow_mut() = Some(config.parse_args(&[addons_path_arg.clone()]));
        });
        match outcome.into_inner().unwrap() {
            Ok(()) => {
                let _ = PRE_PARSED_ADDONS_PATH.set(odoo::config::config().addons_path.clone());
            }
            // Python's _parse_config() ends in parser.error(): the message on
            // stderr and exit code 2.
            Err(err) => {
                eprintln!("{err}");
                return 2;
            }
        }
    }

    // The hidden `--worker=<http|cron>` entry point: the child process of the
    // prefork server (`PreforkServer::worker_spawn` re-executes this binary
    // with that argument). Python's fork keeps running `worker.run()` in the
    // parent's image; the port intercepts the option before the command
    // dispatch (`-c odoo.conf --worker=http` is not a command line).
    if let Some(worker_class) = args.iter().find_map(|arg| arg.strip_prefix("--worker=")) {
        let worker_class = worker_class.to_string();
        args.retain(|arg| !arg.starts_with("--worker="));
        return crate::server_workers::run_worker_entry(&worker_class, &args).await;
    }

    // The imports Python gets with `import odoo`: the module loading hook of
    // `odoo.modules.loading` (the `Registry` loader) and the RPC services of
    // `odoo.service` (the `dispatch_rpc` hook of docs/HTTP_DESIGN.md §6) —
    // both are installed once, before any command can open a registry (the
    // hooks themselves ignore or refuse a second install).
    if odoo_orm::addon::module_loader().is_err() {
        odoo_orm::addon::set_module_loader(std::sync::Arc::new(odoo_modules::loading::ModuleLoaderImpl));
    }
    odoo_http::router::set_rpc_services(std::sync::Arc::new(crate::model::ModelRpcServices));

    let (command_name, command_args) = split_command_args(&args);
    if let Some(command) = find_command(&command_name) {
        // odoo.cli.COMMAND = command_name
        let _ = COMMAND.set(command_name.to_string());
        (command.run)(command_args).await
    } else {
        let prog_name = prog_name();
        eprintln!(
            "Unknown command '{command_name}'.\nUse '{prog_name} --help' to see the list of available commands."
        );
        1
    }
}

// ---------------------------------------------------------------------------
// The minimal argparse of the commands. Python adds the options of a command
// to an `argparse` parser (or to the shared optparse `config.parser`, whose
// Rust port only knows the server options in `odoo::config`); this parser
// knows the per-command options and positional arguments, and returns the
// arguments it did not recognise (`parse_known_args`) so that the command can
// forward them to the configuration parser.
// ---------------------------------------------------------------------------

/// The action of an option (`argparse.add_argument(action=...)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgAction {
    /// `store`: the option takes one value.
    Store,
    /// `append`: repeatable, the values accumulate.
    Append,
    /// `count`: the number of occurrences.
    Count,
    /// `store_true`: a flag.
    StoreTrue,
}

/// One option or positional argument (`parser.add_argument(...)`).
#[derive(Debug, Clone)]
pub struct ArgSpec {
    /// The destination the value is stored under (`dest`).
    pub dest: &'static str,
    pub short: Option<char>,
    pub long: Option<&'static str>,
    pub action: ArgAction,
    /// A positional argument (`add_argument('path', ...)`).
    pub positional: bool,
    /// `nargs='?'`: the positional may be absent.
    pub nargs_question_mark: bool,
    pub default: Option<&'static str>,
    pub help: &'static str,
}

impl ArgSpec {
    /// `add_argument('--x', help=...)`: an option taking one value.
    pub const fn opt(dest: &'static str, short: Option<char>, long: &'static str, help: &'static str) -> Self {
        ArgSpec {
            dest,
            short,
            long: Some(long),
            action: ArgAction::Store,
            positional: false,
            nargs_question_mark: false,
            default: None,
            help,
        }
    }

    /// `add_argument('--x', action='store_true', help=...)`.
    pub const fn flag(dest: &'static str, short: Option<char>, long: &'static str, help: &'static str) -> Self {
        ArgSpec { action: ArgAction::StoreTrue, ..Self::opt(dest, short, long, help) }
    }

    /// `add_argument('--x', action='append', help=...)`.
    pub const fn append(dest: &'static str, short: Option<char>, long: &'static str, help: &'static str) -> Self {
        ArgSpec { action: ArgAction::Append, ..Self::opt(dest, short, long, help) }
    }

    /// `add_argument('--x', action='count', help=...)`.
    pub const fn count(dest: &'static str, short: Option<char>, long: &'static str, help: &'static str) -> Self {
        ArgSpec { action: ArgAction::Count, ..Self::opt(dest, short, long, help) }
    }

    /// `add_argument('name', help=...)`: a positional argument.
    pub const fn positional(dest: &'static str, help: &'static str) -> Self {
        ArgSpec {
            dest,
            short: None,
            long: None,
            action: ArgAction::Store,
            positional: true,
            nargs_question_mark: false,
            default: None,
            help,
        }
    }

    /// `default=...`.
    pub const fn with_default(mut self, default: &'static str) -> Self {
        self.default = Some(default);
        self
    }

    /// `nargs='?'`.
    pub const fn optional(mut self) -> Self {
        self.nargs_question_mark = true;
        self
    }

    /// Whether the option consumes a value.
    pub const fn takes_value(&self) -> bool {
        matches!(self.action, ArgAction::Store | ArgAction::Append)
    }

    /// The option as argparse names it in its error messages
    /// (`-d/--database`).
    fn flag_str(&self) -> String {
        match (self.short, self.long) {
            (Some(short), Some(long)) => format!("-{short}/{long}"),
            (Some(short), None) => format!("-{short}"),
            (None, Some(long)) => long.to_string(),
            (None, None) => self.dest.to_string(),
        }
    }
}

/// A parsed option value.
#[derive(Debug, Clone, PartialEq)]
pub enum ArgValue {
    Str(String),
    List(Vec<String>),
    Count(u32),
    Flag(bool),
}

/// The parsed arguments (`argparse.Namespace`): `values` maps the dests to
/// the values found on the command line or to the defaults; `unknown` holds
/// the arguments that matched no spec, in order (`parse_known_args`).
#[derive(Debug, Default, PartialEq)]
pub struct Namespace {
    values: IndexMap<&'static str, ArgValue>,
    pub unknown: Vec<String>,
}

impl Namespace {
    /// `getattr(ns, dest)` as a string, when the argument was given.
    pub fn str(&self, dest: &str) -> Option<&str> {
        match self.values.get(dest) {
            Some(ArgValue::Str(value)) => Some(value),
            _ => None,
        }
    }

    /// `getattr(ns, dest)` as a list (`action='append'`).
    pub fn list(&self, dest: &str) -> &[String] {
        match self.values.get(dest) {
            Some(ArgValue::List(list)) => list,
            _ => &[],
        }
    }

    /// `getattr(ns, dest)` as a count (`action='count'`).
    pub fn count(&self, dest: &str) -> u32 {
        match self.values.get(dest) {
            Some(ArgValue::Count(count)) => *count,
            _ => 0,
        }
    }

    /// `getattr(ns, dest)` as a boolean (`action='store_true'`).
    pub fn flag(&self, dest: &str) -> bool {
        match self.values.get(dest) {
            Some(ArgValue::Flag(value)) => *value,
            _ => false,
        }
    }

    /// Whether the argument was given on the command line.
    pub fn is_present(&self, dest: &str) -> bool {
        self.values.contains_key(dest)
    }
}

/// `parser.error(message)` — argparse prints the usage and exits with code 2.
fn parse_error(message: impl Into<String>) -> OdooError {
    OdooError::internal(message.into())
}

fn store(ns: &mut Namespace, spec: &ArgSpec, value: ArgValue) {
    if spec.action == ArgAction::Append {
        let ArgValue::Str(value) = value else { unreachable!("append stores strings") };
        match ns.values.entry(spec.dest) {
            indexmap::map::Entry::Occupied(mut entry) => {
                if let ArgValue::List(list) = entry.get_mut() {
                    list.push(value);
                }
            }
            indexmap::map::Entry::Vacant(entry) => {
                entry.insert(ArgValue::List(vec![value]));
            }
        }
    } else {
        ns.values.insert(spec.dest, value);
    }
}

/// Consume the value of an option given without `=` (`--database foo`,
/// `-d foo`, `-dfoo`): the next argument, unless it looks like an option
/// (argparse then fails with "expected one argument").
fn option_value(
    ns: &mut Namespace,
    spec: &ArgSpec,
    inline: Option<String>,
    args: &[String],
    index: &mut usize,
) -> OdooResult<()> {
    let value = match inline {
        Some(value) => value,
        None => {
            let next = args.get(*index);
            let looks_like_option = match next {
                Some(arg) => arg.starts_with('-') && arg.len() > 1 && arg.parse::<f64>().is_err(),
                None => true,
            };
            if looks_like_option {
                return Err(parse_error(format!(
                    "argument {}: expected one argument",
                    spec.flag_str()
                )));
            }
            *index += 1;
            next.unwrap().clone()
        }
    };
    store(ns, spec, ArgValue::Str(value));
    Ok(())
}

/// A flag or a count occurrence.
fn option_occurrence(ns: &mut Namespace, spec: &ArgSpec) {
    match spec.action {
        ArgAction::StoreTrue => store(ns, spec, ArgValue::Flag(true)),
        ArgAction::Count => {
            let count = match ns.values.get(spec.dest) {
                Some(ArgValue::Count(count)) => *count + 1,
                _ => 1,
            };
            ns.values.insert(spec.dest, ArgValue::Count(count));
        }
        ArgAction::Store | ArgAction::Append => unreachable!("flags take no value"),
    }
}

/// `parser.parse_known_args(args)`: everything matching a spec is stored,
/// the rest is collected into `unknown`, in order.
pub fn parse_known_args(specs: &[ArgSpec], args: &[String]) -> OdooResult<Namespace> {
    let mut ns = Namespace { values: IndexMap::new(), unknown: Vec::new() };
    // The positional arguments, consumed in declaration order.
    let mut positionals = specs.iter().filter(|spec| spec.positional);
    let mut only_positionals = false;
    let mut index = 0usize;

    while index < args.len() {
        let arg = args[index].as_str();
        index += 1;

        if arg == "--" && !only_positionals {
            // Everything after `--` is positional.
            only_positionals = true;
            continue;
        }
        if !only_positionals && arg.starts_with("--") {
            // A long option, with its value either attached (`--db=x`) or in
            // the next argument.
            let (name, inline) = match arg.split_once('=') {
                Some((name, value)) => (name, Some(value.to_string())),
                None => (arg, None),
            };
            let Some(spec) = specs.iter().find(|spec| spec.long == Some(name)) else {
                ns.unknown.push(arg.to_string());
                continue;
            };
            if spec.takes_value() {
                option_value(&mut ns, spec, inline, args, &mut index)?;
            } else {
                if inline.is_some() {
                    return Err(parse_error(format!("ignored explicit argument '{arg}'")));
                }
                option_occurrence(&mut ns, spec);
            }
            continue;
        }
        if !only_positionals && arg.len() > 1 && arg.starts_with('-') {
            // A cluster of short options: `-vv`, `-p 8069`, `-p8069`.
            let chars: Vec<char> = arg.chars().skip(1).collect();
            let mut offset = 0usize;
            let mut known = true;
            while offset < chars.len() {
                let short = chars[offset];
                offset += 1;
                let Some(spec) = specs.iter().find(|spec| spec.short == Some(short)) else {
                    // argparse rejects the whole argument.
                    known = false;
                    break;
                };
                if spec.takes_value() {
                    // Any characters left in the argument? They are the value.
                    let rest: String = chars[offset..].iter().collect();
                    offset = chars.len();
                    option_value(&mut ns, spec, if rest.is_empty() { None } else { Some(rest) }, args, &mut index)?;
                } else {
                    option_occurrence(&mut ns, spec);
                }
            }
            if known {
                continue;
            }
        }
        // A positional value, or an unknown argument.
        if let Some(spec) = positionals.next() {
            ns.values.insert(spec.dest, ArgValue::Str(arg.to_string()));
        } else {
            ns.unknown.push(arg.to_string());
        }
    }

    // The defaults of the specs never given.
    for spec in specs {
        if ns.values.contains_key(spec.dest) {
            continue;
        }
        let value = match spec.default {
            Some(default) => ArgValue::Str(default.to_string()),
            None => match spec.action {
                ArgAction::StoreTrue => ArgValue::Flag(false),
                ArgAction::Count => ArgValue::Count(0),
                ArgAction::Append => ArgValue::List(Vec::new()),
                ArgAction::Store => continue,
            },
        };
        ns.values.insert(spec.dest, value);
    }
    Ok(ns)
}

/// `parser.parse_args(args)`: the arguments argparse would exit 2 on (an
/// unknown argument, a missing required positional) are errors here; the
/// command prints the message and returns 2.
pub fn parse_args(specs: &[ArgSpec], args: &[String]) -> OdooResult<Namespace> {
    let ns = parse_known_args(specs, args)?;
    if !ns.unknown.is_empty() {
        return Err(parse_error(format!(
            "unrecognized arguments: {}",
            ns.unknown.join(" ")
        )));
    }
    for spec in specs.iter().filter(|spec| spec.positional && !spec.nargs_question_mark) {
        if !ns.is_present(spec.dest) {
            return Err(parse_error(format!(
                "the following arguments are required: {}",
                spec.dest
            )));
        }
    }
    Ok(ns)
}

/// `parser.format_help(prog, description)`: the usage line and the option
/// list, in the shape argparse prints them (the description is not re-wrapped
/// and the option help is not wrapped at the 24th column).
pub fn format_help(specs: &[ArgSpec], prog: &str, description: &str) -> String {
    let options: Vec<&ArgSpec> = specs.iter().filter(|spec| !spec.positional).collect();
    // usage: prog [-h] [-d DATABASE] [-v] [url] module
    let mut usage = format!("usage: {prog}");
    if !options.is_empty() {
        usage.push_str(" [-h]");
    }
    for spec in &options {
        // the first option string, like argparse
        let flag = match (spec.short, spec.long) {
            (Some(short), _) => format!("-{short}"),
            (None, Some(long)) => long.to_string(),
            (None, None) => String::new(),
        };
        if spec.takes_value() {
            usage.push_str(&format!(" [{flag} {}]", spec.dest.to_uppercase()));
        } else {
            usage.push_str(&format!(" [{flag}]"));
        }
    }
    for spec in specs.iter().filter(|spec| spec.positional) {
        if spec.nargs_question_mark {
            usage.push_str(&format!(" [{}]", spec.dest));
        } else {
            usage.push_str(&format!(" {}", spec.dest));
        }
    }

    let mut out = usage + "\n\n";
    if !description.is_empty() {
        out.push_str(description);
        out.push_str("\n\n");
    }

    // The left option column of the argparse help (`-d DATABASE, --database
    // DATABASE`), the help text following on column 24.
    let left_column = |spec: &ArgSpec| -> String {
        let mut left = String::from("  ");
        let dest = spec.dest.to_uppercase();
        match (spec.short, spec.long) {
            (Some(short), Some(long)) => {
                if spec.takes_value() {
                    left.push_str(&format!("-{short} {dest}, {long} {dest}"));
                } else {
                    left.push_str(&format!("-{short}, {long}"));
                }
            }
            (Some(short), None) => {
                if spec.takes_value() {
                    left.push_str(&format!("-{short} {dest}"));
                } else {
                    left.push_str(&format!("-{short}"));
                }
            }
            (None, Some(long)) => {
                if spec.takes_value() {
                    left.push_str(&format!("{long} {dest}"));
                } else {
                    left.push_str(long);
                }
            }
            (None, None) => left.push_str(spec.dest),
        }
        left
    };
    let render_line = |left: &str, help: &str| -> String {
        if help.is_empty() {
            return format!("{}\n", left.trim_end());
        }
        if left.chars().count() < 24 {
            format!("{left:<24}{help}\n")
        } else {
            format!("{left}\n                        {help}\n")
        }
    };

    let positionals: Vec<&ArgSpec> = specs.iter().filter(|spec| spec.positional).collect();
    if !positionals.is_empty() {
        out.push_str("positional arguments:\n");
        for spec in &positionals {
            out.push_str(&render_line(&left_column(spec), spec.help));
        }
        out.push('\n');
    }
    out.push_str("options:\n");
    if !options.is_empty() {
        out.push_str("  -h, --help            show this help message and exit\n");
    }
    for spec in &options {
        out.push_str(&render_line(&left_column(spec), spec.help));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn prog_name_is_the_basename_of_argv0() {
        assert_eq!(prog_name_from(Some("/usr/bin/odoo-bin")), "odoo-bin");
        assert_eq!(prog_name_from(Some("odoo-bin")), "odoo-bin");
        assert_eq!(prog_name_from(Some("")), "");
        assert_eq!(prog_name_from(None), "");
    }

    #[test]
    fn command_names_are_identifiers() {
        assert!(is_valid_name("db"));
        assert!(is_valid_name("upgrade_code"));
        assert!(is_valid_name("Db")); // the regex is compiled with re.I
        assert!(!is_valid_name("2db"));
        assert!(!is_valid_name("db-name"));
        assert!(!is_valid_name(""));
    }

    #[test]
    fn command_table_lists_every_python_command_in_order() {
        // The order `load_internal_commands()` registers: the listing of
        // odoo/cli/ (Help sorts it again).
        let names: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        assert_eq!(
            names,
            [
                "cloc", "db", "deploy", "duplicate", "help", "i18n", "module",
                "neutralize", "obfuscate", "scaffold", "server", "shell", "start",
                "upgrade_code",
            ]
        );
        // Every entry has a description and a name `__init_subclass__` accepts.
        for command in &COMMANDS {
            assert!(is_valid_name(command.name), "{}", command.name);
            assert!(!command.description.is_empty(), "{}", command.name);
        }
    }

    #[test]
    fn find_command_gets_command_by_name() {
        assert_eq!(find_command("server").unwrap().name, "server");
        assert_eq!(find_command("upgrade_code").unwrap().name, "upgrade_code");
        assert!(find_command("nope").is_none());
    }

    #[test]
    fn prog_of_a_command() {
        // prog_for() prefixes the prog with PROG_NAME, i.e. argv[0] (here the
        // test binary); the injectable variant is the one asserted.
        assert_eq!(prog_for_from("odoo", "cloc"), "odoo [--addons-path=PATH,...] cloc");
        assert_eq!(
            prog_for_from("odoo-bin", "upgrade_code"),
            "odoo-bin [--addons-path=PATH,...] upgrade_code"
        );
        assert_eq!(prog_for("cloc"), prog_for_from(&prog_name(), "cloc"));
    }

    #[test]
    fn command_line_splits_into_command_and_args() {
        let (name, rest) = split_command_args(&args(&["cloc", "-d", "db"]));
        assert_eq!(name, "cloc");
        assert_eq!(rest, args(&["-d", "db"]));

        // -h/--help without a command runs `help`
        let (name, rest) = split_command_args(&args(&["-h"]));
        assert_eq!(name, "help");
        assert_eq!(rest, args(&[]));

        let (name, rest) = split_command_args(&args(&["--addons-path=x", "--help"]));
        assert_eq!(name, "help");
        assert_eq!(rest, args(&["--addons-path=x"]));

        // otherwise the default command is `server`
        let (name, rest) = split_command_args(&args(&["--save"]));
        assert_eq!(name, "server");
        assert_eq!(rest, args(&["--save"]));

        let (name, rest) = split_command_args(&args(&[]));
        assert_eq!(name, "server");
        assert!(rest.is_empty());
    }

    #[test]
    fn stores_values_and_flags() {
        let specs = [
            ArgSpec::opt("database", Some('d'), "--database", "Database name"),
            ArgSpec::opt("path", None, "--path", "Path").with_default("."),
            ArgSpec::flag("force", None, "--force", "Force"),
            ArgSpec::count("verbose", Some('v'), "--verbose", "Verbose"),
        ];
        let ns = parse_known_args(&specs, &args(&["--database=base", "--path", "x", "-vv", "--force"])).unwrap();
        assert_eq!(ns.str("database"), Some("base"));
        assert_eq!(ns.str("path"), Some("x"));
        assert_eq!(ns.count("verbose"), 2);
        assert!(ns.flag("force"));
        assert_eq!(ns.unknown, Vec::<String>::new());

        // short option with an attached value
        let ns = parse_known_args(&specs, &args(&["-dbase2"])).unwrap();
        assert_eq!(ns.str("database"), Some("base2"));

        // defaults for everything not given
        let ns = parse_known_args(&specs, &args(&[])).unwrap();
        assert_eq!(ns.str("path"), Some("."));
        assert_eq!(ns.str("database"), None);
        assert!(!ns.flag("force"));
        assert_eq!(ns.count("verbose"), 0);
    }

    #[test]
    fn append_action_accumulates() {
        let specs = [ArgSpec::append("path", Some('p'), "--path", "Path")];
        let ns = parse_known_args(&specs, &args(&["-p", "a", "--path=b", "--path", "c"])).unwrap();
        assert_eq!(ns.list("path"), &["a", "b", "c"]);
    }

    #[test]
    fn unknown_arguments_are_collected_in_order() {
        let specs = [
            ArgSpec::opt("database", Some('d'), "--database", "Database name"),
            ArgSpec::flag("verbose", Some('v'), "--verbose", "Verbose"),
        ];
        // parse_known_args(args + ['--no-http']) of cloc.run
        let ns = parse_known_args(&specs, &args(&["--no-http", "-d", "base", "--save"])).unwrap();
        assert_eq!(ns.str("database"), Some("base"));
        assert_eq!(ns.unknown, args(&["--no-http", "--save"]));

        // an unknown short option rejects the whole cluster
        let ns = parse_known_args(&specs, &args(&["-vz", "x"])).unwrap();
        assert_eq!(ns.unknown, args(&["-vz", "x"]));
    }

    #[test]
    fn value_options_reject_option_looking_values() {
        let specs = [ArgSpec::opt("database", Some('d'), "--database", "Database name")];
        let err = parse_known_args(&specs, &args(&["-d", "--save"])).unwrap_err().to_string();
        assert_eq!(err, "argument -d/--database: expected one argument");

        let err = parse_known_args(&specs, &args(&["--database"])).unwrap_err().to_string();
        assert_eq!(err, "argument -d/--database: expected one argument");

        // negative numbers are values, not options
        let ns = parse_known_args(&specs, &args(&["-d", "-1"])).unwrap();
        assert_eq!(ns.str("database"), Some("-1"));
    }

    #[test]
    fn flags_reject_explicit_values() {
        let specs = [ArgSpec::flag("force", Some('f'), "--force", "Force")];
        let err = parse_known_args(&specs, &args(&["--force=1"])).unwrap_err().to_string();
        assert_eq!(err, "ignored explicit argument '--force=1'");
    }

    #[test]
    fn positionals_fill_in_order_and_extra_ones_are_unknown() {
        let specs = [
            ArgSpec::positional("path", "Path of the module to deploy"),
            ArgSpec::positional("url", "Url of the server").optional().with_default("http://localhost:8069"),
        ];
        let ns = parse_known_args(&specs, &args(&["mymodule", "https://host"])).unwrap();
        assert_eq!(ns.str("path"), Some("mymodule"));
        assert_eq!(ns.str("url"), Some("https://host"));

        // url defaults when absent
        let ns = parse_known_args(&specs, &args(&["mymodule"])).unwrap();
        assert_eq!(ns.str("path"), Some("mymodule"));
        assert_eq!(ns.str("url"), Some("http://localhost:8069"));

        // a third positional value is unknown
        let ns = parse_known_args(&specs, &args(&["a", "b", "c"])).unwrap();
        assert_eq!(ns.unknown, args(&["c"]));
    }

    #[test]
    fn parse_args_is_strict() {
        let specs = [
            ArgSpec::positional("path", "Path of the module to deploy"),
            ArgSpec::opt("db", None, "--db", "Database"),
        ];
        let err = parse_args(&specs, &args(&["--nope"])).unwrap_err().to_string();
        assert_eq!(err, "unrecognized arguments: --nope");

        let err = parse_args(&specs, &args(&[])).unwrap_err().to_string();
        assert_eq!(err, "the following arguments are required: path");

        let ns = parse_args(&specs, &args(&["mymodule", "--db", "base"])).unwrap();
        assert_eq!(ns.str("path"), Some("mymodule"));
        assert_eq!(ns.str("db"), Some("base"));
    }

    #[test]
    fn everything_after_dashdash_is_positional_or_unknown() {
        let specs = [ArgSpec::flag("force", None, "--force", "Force")];
        let ns = parse_known_args(&specs, &args(&["--", "--force", "x"])).unwrap();
        assert!(!ns.flag("force"));
        assert_eq!(ns.unknown, args(&["--force", "x"]));
    }

    #[test]
    fn help_shows_usage_and_options() {
        let specs = [
            ArgSpec::opt("database", Some('d'), "--database", "Database name"),
            ArgSpec::append("path", Some('p'), "--path", "File or directory path"),
            ArgSpec::count("verbose", Some('v'), "--verbose", ""),
            ArgSpec::positional("module", "The module"),
        ];
        let help = format_help(&specs, "odoo cloc", "Count lines of code per modules");
        assert!(
            help.starts_with("usage: odoo cloc [-h] [-d DATABASE] [-p PATH] [-v] module\n\n"),
            "{help}"
        );
        assert!(help.contains("Count lines of code per modules\n\npositional arguments:\n"), "{help}");
        assert!(help.contains("  module                The module\n\n"), "{help}");
        assert!(help.contains("  -h, --help            show this help message and exit\n"), "{help}");
        assert!(
            help.contains("  -d DATABASE, --database DATABASE\n                        Database name\n"),
            "{help}"
        );
        assert!(help.contains("  -p PATH, --path PATH  File or directory path\n"), "{help}");
        assert!(help.ends_with("  -v, --verbose\n"), "{help}");
    }

    #[test]
    fn main_dispatches_to_the_command() {
        // odoo-bin help
        assert_eq!(cli_command_main(&args(&["odoo-bin", "help"])), 0);

        // odoo-bin wrongcmd
        assert_eq!(cli_command_main(&args(&["odoo-bin", "wrongcmd"])), 1);

        // odoo-bin --help (no command, help requested)
        assert_eq!(cli_command_main(&args(&["odoo-bin", "--help"])), 0);
        assert_eq!(COMMAND.get().map(String::as_str), Some("help"));
    }

    /// [`main`] with an injectable argv (the tests must not depend on the
    /// binary running them).
    fn cli_command_main(argv: &[String]) -> i32 {
        // Rebuild what main does without touching std::env::args: the first
        // element is argv[0].
        futures::executor::block_on(main(argv.to_vec()))
    }
}
