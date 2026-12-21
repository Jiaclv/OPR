//! Port of `odoo/cli/shell.py` (unit: cli-db).
//!
//! The Python `Shell` command starts the server stack and then hands the
//! terminal to a REPL (IPython, ptpython, bpython or `code.InteractiveConsole`)
//! with the Odoo objects injected as local variables. Rust has neither a
//! Python interpreter nor one of those REPLs: the namespace construction
//! ([`LocalVars`]), the `Console` class and the whole startup flow are ported,
//! and the REPL loops themselves are `todo!()` (each interface says so in its
//! message). The one thing a REPL needs that cannot be represented here is an
//! `Environment`/`Records` value — `odoo::Value` has no variant for them — so
//! even a `safe_eval`-based loop could not expose the injected namespace.
//!
//! ```text
//!     Shell exit behaviors
//!     ====================
//!
//!     Legend:
//!         stop = The REPL main loop stop.
//!         raise = Exception raised.
//!         loop = Stay in REPL.
//!
//!    Shell  | ^D    | exit() | quit() | sys.exit() | raise SystemExit()
//! ----------------------------------------------------------------------
//!  python   | stop  | raise  | raise  | raise      | raise
//!  ipython  | stop  | stop   | stop   | loop       | loop
//!  ptpython | stop  | raise  | raise  | raise      | raise
//!  bpython  | stop  | stop   | stop   | stop       | stop
//! ```

use std::io::IsTerminal;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use odoo::prelude::*;
use odoo::value::Object;

use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;

/// `_logger = logging.getLogger(__name__)`.

/// The `supported_shells` class attribute of `Shell`.
const SUPPORTED_SHELLS: &[&str] = &["ipython", "ptpython", "bpython", "python"];

/// The flag `raise_keyboard_interrupt` sets (Python raises
/// `KeyboardInterrupt` in the main thread; there is no interrupt to raise
/// into the Rust REPL, so the handler records it and the REPL — ported by the
/// integrator — decides what to do with it).
pub static KEYBOARD_INTERRUPT: AtomicBool = AtomicBool::new(false);

/// `raise_keyboard_interrupt(*a)`: raise KeyboardInterrupt.
pub fn raise_keyboard_interrupt() {
    KEYBOARD_INTERRUPT.store(true, Ordering::SeqCst);
}

/// `signal.signal(signal.SIGINT, raise_keyboard_interrupt)`: a Ctrl+C calls
/// [`raise_keyboard_interrupt`] instead of killing the process.
fn install_keyboard_interrupt_handler() {
    tokio::spawn(async {
        loop {
            if tokio::signal::ctrl_c().await.is_err() {
                break;
            }
            raise_keyboard_interrupt();
        }
    });
}

// ---------------------------------------------------------------------------
// Console — code.InteractiveConsole
// ---------------------------------------------------------------------------

/// `class Console(code.InteractiveConsole)`. The `readline`/`rlcompleter`
/// setup of `__init__` has no Rust equivalent (dropped: there is no line
/// editor).
pub struct Console {
    /// The `locals` of `__init__(self, local_vars=None, filename="<console>")`.
    ///
    /// Deviation: the shell namespace holds `Environment`/`Records` objects
    /// no `Value` can represent; only the `Value`-representable names can be
    /// evaluated here (see the status file).
    pub locals: Object,
    /// The `filename` argument.
    pub filename: String,
}

impl Console {
    /// `Console(local_vars, filename="<console>")`.
    pub fn new(local_vars: Object) -> Console {
        Console { locals: local_vars, filename: "<console>".to_string() }
    }

    /// `runsource(source, filename=..., symbol='exec')`: compile and run the
    /// source in the console namespace. Python returns `True` while the
    /// source is incomplete; safe_eval raises a syntax error instead (there
    /// is no multi-line buffer to feed).
    pub fn runsource(&mut self, source: &str) -> OdooResult<Value> {
        odoo_tools::safe_eval::safe_eval(source, Some(&mut self.locals), "exec", Some(&self.filename))
    }

    /// `interact(banner='')`: the REPL loop (prompt, read a line,
    /// [`Console::runsource`], print the result). No Python interpreter and
    /// no line editor exist in Rust — the loop is ported by the integrator,
    /// together with a decision on the host language of the shell.
    pub fn interact(&mut self) {
        let _ = &mut self.locals;
        todo!(
            "TODO(port): shell.py:128 Console.interact() — the REPL loop (no Python \
             interpreter / line editor in Rust; safe_eval cannot hold the \
             Environment/Records of the injected namespace)"
        )
    }
}

// ---------------------------------------------------------------------------
// The namespace (`Shell.shell`'s `local_vars`)
// ---------------------------------------------------------------------------

/// The namespace injected in the shell: `{'openerp': odoo, 'odoo': odoo}`,
/// plus `'env'` and `'self'` (`env.user`) when a database was given, and
/// `'__name__': '__main__'` in the non-tty branch.
///
/// The `odoo` module objects have no Rust equivalent; the two names stay in
/// the listing with a placeholder value.
pub struct LocalVars {
    /// `local_vars['env']`.
    pub env: Option<Environment>,
    /// `local_vars['self']`.
    pub user: Option<Records>,
    /// `local_vars['__name__']` — `'__main__'` in the non-tty branch.
    pub name_main: bool,
}

impl Default for LocalVars {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalVars {
    /// `local_vars = {'openerp': odoo, 'odoo': odoo}`.
    pub fn new() -> LocalVars {
        LocalVars { env: None, user: None, name_main: false }
    }

    /// Whether the name is in the namespace (`'env' not in local_vars`).
    pub fn contains(&self, name: &str) -> bool {
        match name {
            "openerp" | "odoo" => true,
            "env" => self.env.is_some(),
            "self" => self.user.is_some(),
            "__name__" => self.name_main,
            _ => false,
        }
    }

    /// The `for i in sorted(local_vars): print('%s: %s' % (i, local_vars[i]))`
    /// listing: the sorted `(name, str(value))` pairs.
    pub fn sorted_entries(&self) -> Vec<(&'static str, String)> {
        let mut entries: Vec<(&'static str, String)> = vec![
            ("odoo", "<module 'odoo'>".to_string()),
            ("openerp", "<module 'odoo'>".to_string()),
        ];
        if let Some(env) = &self.env {
            entries.push(("env", format!("{env:?}")));
        }
        if let Some(user) = &self.user {
            entries.push(("self", user.to_string()));
        }
        if self.name_main {
            entries.push(("__name__", "__main__".to_string()));
        }
        entries.sort_by_key(|(name, _)| *name);
        entries
    }
}

// ---------------------------------------------------------------------------
// Shell.init
// ---------------------------------------------------------------------------

/// `report_configuration()` (`odoo/cli/server.py`) — ported by unit cli-base.
fn report_configuration() {
    todo!(
        "TODO(port): shell.py:75 uses server.report_configuration (unit cli-base; the \
         integrator replaces this body with crate::cli_server::report_configuration())"
    )
}

/// `server.start(preload=[], stop=True)` — ported by unit service-server.
fn start_server() {
    todo!(
        "TODO(port): shell.py:76 uses service.server.start(preload=[], stop=True) (unit \
         service-server; the integrator replaces this body with crate::server::start)"
    )
}

/// The option group `Shell.init` adds to the config parser
/// (`--shell-file`, `--shell-interface`). The Rust config table has no such
/// options, so they are extracted here and stored into the `Config`
/// (`config.set()`: the custom map for `shell_file`, the legacy
/// `shell_interface` field), which `config.get()` reads back — the way
/// `config.options.get(...)` does in the Python source. The extracted values
/// are returned for [`console`].
fn extract_shell_options(args: &[String]) -> OdooResult<(Vec<String>, Option<String>, Option<String>)> {
    let mut remaining = Vec::new();
    let mut shell_file = None;
    let mut shell_interface = None;
    let mut index = 0usize;
    while index < args.len() {
        let arg = &args[index];
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        if name == "--shell-file" || name == "--shell-interface" {
            // optparse: an option without its value is a parser error
            let value = match inline {
                Some(value) => value,
                None => {
                    index += 1;
                    args.get(index).cloned().ok_or_else(|| {
                        OdooError::internal(format!("option {name} requires a value"))
                    })?
                }
            };
            odoo::config::update_config(|config| {
                let _ = config.set(name.trim_start_matches('-'), &value);
            });
            if name == "--shell-file" {
                shell_file = Some(value);
            } else {
                shell_interface = Some(value);
            }
        } else {
            remaining.push(arg.clone());
        }
        index += 1;
    }
    Ok((remaining, shell_file, shell_interface))
}

/// `Shell.init(args)`: parse the configuration, report it, start the server
/// stack (`stop=True`: load the registries and return) and install the
/// SIGINT handler. Returns the values of the shell option group for
/// [`console`] (Python reads them back from `config.options`).
fn init(args: &[String]) -> OdooResult<(Option<String>, Option<String>)> {
    // config.parser.prog = self.prog — there is no parser object to rename
    // (dropped, like the other `config.parser` bits).
    let (args, shell_file, shell_interface) = extract_shell_options(args)?;
    // config.parse_config(args, setup_logging=True)
    crate::cli_command::parse_config(&args)?;
    // cli_server.report_configuration()
    report_configuration();
    // server.start(preload=[], stop=True)
    start_server();
    // signal.signal(signal.SIGINT, raise_keyboard_interrupt)
    install_keyboard_interrupt_handler();
    Ok((shell_file, shell_interface))
}

// ---------------------------------------------------------------------------
// Shell.console and the interfaces
// ---------------------------------------------------------------------------

/// The startup file: `config.options.get('shell_file') or
/// os.environ.get('PYTHONSTARTUP')` (an empty option is falsy, like the
/// `my_default=''` of the Python option).
fn pythonstartup(shell_file: Option<&str>) -> Option<String> {
    pythonstartup_from(shell_file, &odoo::config::config().get("shell_file"), std::env::var("PYTHONSTARTUP").ok())
}

/// The rule of [`pythonstartup`] apart from its global sources: the option (an
/// empty one is falsy), then the config's `shell_file`, then the environment.
fn pythonstartup_from(shell_file: Option<&str>, config_shell_file: &Value, env: Option<String>) -> Option<String> {
    shell_file
        .map(str::to_string)
        .filter(|value| !value.is_empty())
        .or_else(|| match config_shell_file {
            Value::Str(value) if !value.is_empty() => Some(value.clone()),
            _ => None,
        })
        .or(env)
}

/// `Shell.console(local_vars)`.
fn console(
    local_vars: &LocalVars,
    shell_file: Option<&str>,
    preferred_interface: Option<&str>,
) {
    // if not os.isatty(sys.stdin.fileno()):
    //     local_vars['__name__'] = '__main__'
    //     exec(sys.stdin.read(), local_vars)
    if !std::io::stdin().is_terminal() {
        let _ = local_vars;
        todo!(
            "TODO(port): shell.py:82 exec(sys.stdin.read(), local_vars) — the piped \
             script mode (no Python interpreter in Rust; safe_eval cannot hold the \
             Environment/Records of the namespace)"
        );
    }
    if !local_vars.contains("env") {
        println!(
            "No environment set, use `{}` shell -d dbname to get one.",
            crate::cli_command::prog_name()
        );
    }
    for (name, value) in local_vars.sorted_entries() {
        println!("{name}: {value}");
    }

    let pythonstartup = pythonstartup(shell_file);

    // preferred_interface: [preferred_interface, 'python']; otherwise the
    // supported shells in order
    let shells_to_try: Vec<&str> = match preferred_interface {
        Some(preferred) => vec![preferred, "python"],
        None => SUPPORTED_SHELLS.to_vec(),
    };

    // for shell in shells_to_try:
    //     try: return shell_func(local_vars, pythonstartup)
    //     except ImportError: pass
    //     except Exception: _logger.warning("Could not start '%s' shell.", shell)
    for shell in shells_to_try {
        // every interface below is a todo!(): the first one fails loudly
        // instead of falling through to the next, until the integrator ports
        // a REPL.
        match shell {
            "ipython" => {
                let _ = ipython(local_vars, pythonstartup.as_deref());
            }
            "ptpython" => {
                let _ = ptpython(local_vars, pythonstartup.as_deref());
            }
            "bpython" => {
                let _ = bpython(local_vars, pythonstartup.as_deref());
            }
            "python" => {
                let _ = python(local_vars, pythonstartup.as_deref());
            }
            other => log::warn!("Could not start '{other}' shell."),
        }
    }
}

/// `Shell.ipython(local_vars, pythonstartup=None)`.
fn ipython(_local_vars: &LocalVars, _pythonstartup: Option<&str>) -> OdooResult<()> {
    todo!(
        "TODO(port): shell.py:107 start_ipython(argv, user_ns=local_vars) — IPython does \
         not exist in Rust"
    )
}

/// `Shell.ptpython(local_vars, pythonstartup=None)`.
fn ptpython(_local_vars: &LocalVars, _pythonstartup: Option<&str>) -> OdooResult<()> {
    todo!(
        "TODO(port): shell.py:115 ptpython.repl.embed(repl_locals, local_vars, \
         startup_paths=...) — ptpython does not exist in Rust"
    )
}

/// `Shell.bpython(local_vars, pythonstartup=None)`.
fn bpython(_local_vars: &LocalVars, _pythonstartup: Option<&str>) -> OdooResult<()> {
    todo!(
        "TODO(port): shell.py:119 bpython.embed(local_vars, args=['-q', '-i', \
         pythonstartup]) — bpython does not exist in Rust"
    )
}

/// `Shell.python(local_vars, pythonstartup=None)`: the `code.InteractiveConsole`
/// fallback. Running the startup file through [`Console::runsource`] is ported
/// (the `safe_eval` subset); the interaction itself is [`Console::interact`].
fn python(local_vars: &LocalVars, pythonstartup: Option<&str>) -> OdooResult<()> {
    // console = Console(local_vars) — the shell namespace holds ORM objects
    // no Value can represent; the console only gets the names that fit
    let mut console = Console::new(Object::new());
    let _ = local_vars;
    if let Some(pythonstartup) = pythonstartup {
        // with open(pythonstartup, encoding='utf-8') as f:
        //     console.runsource(f.read(), filename=pythonstartup, symbol='exec')
        let source =
            std::fs::read_to_string(Path::new(pythonstartup)).map_err(|err| OdooError::internal(err.to_string()))?;
        console.runsource(&source)?;
    }
    console.interact();
    Ok(())
}

// ---------------------------------------------------------------------------
// Shell.shell and Shell.run
// ---------------------------------------------------------------------------

/// The `Object` a model method call returned (`context_get()`).
fn ret_object(ret: Ret) -> OdooResult<Object> {
    match ret {
        Ret::Value(Value::Object(object)) => Ok(object),
        Ret::Value(value) => Err(OdooError::internal(format!(
            "expected a dict, got {}",
            value.py_repr()
        ))),
        Ret::None => Err(OdooError::internal("expected a dict, got None".to_string())),
        Ret::Records(_) => Err(OdooError::internal("expected a dict, got a recordset".to_string())),
    }
}

/// `Shell.shell(dbname)`: build the namespace and hand it to [`console`].
async fn shell(
    dbname: Option<&str>,
    shell_file: Option<&str>,
    preferred_interface: Option<&str>,
) -> OdooResult<()> {
    let mut local_vars = LocalVars::new();
    if let Some(dbname) = dbname {
        // registry = Registry(dbname)
        let registry = Registry::get_or_new(dbname)?;
        let cr = registry.cursor(false).await?;
        // the `with registry.cursor() as cr:` block: commit on a clean exit,
        // close in any case
        let result = async {
            let uid = odoo::init::SUPERUSER_ID;
            // ctx = api.Environment(cr, uid, {})['res.users'].context_get()
            let bootstrap = Environment::new(
                cr.clone(),
                uid,
                Object::new(),
                false,
                Arc::clone(&registry),
            )?;
            let users = bootstrap.try_model("res.users")?;
            let ctx = ret_object(users.call("context_get", &[], &Object::new()).await?)?;
            // env = api.Environment(cr, uid, ctx)
            let env = Environment::new(cr.clone(), uid, ctx, false, Arc::clone(&registry))?;
            local_vars.env = Some(env.clone());
            local_vars.user = Some(env.user());
            // context_get() has started the transaction already. Rollback to
            // avoid logging warning "rolling back the transaction before
            // testing" from odoo.tests.shell.run_tests if the user hasn't
            // done anything.
            cr.rollback().await?;
            console(&local_vars, shell_file, preferred_interface);
            cr.rollback().await?;
            Ok(())
        }
        .await;
        let exit = match &result {
            Ok(()) => cr.commit().await,
            Err(_) => Ok(()),
        };
        let _ = cr.close().await;
        exit?;
        result
    } else {
        console(&local_vars, shell_file, preferred_interface);
        Ok(())
    }
}

/// `Shell.run(args)`.
pub async fn run(args: Vec<String>) -> i32 {
    // self.init(args) — an optparse error exits 2
    let (shell_file, preferred_interface) = match init(&args) {
        Ok(options) => options,
        Err(err) => {
            eprintln!("{err}");
            return 2;
        }
    };

    // dbnames = config['db_name']
    let dbnames = odoo::config::config().db_name.clone().unwrap_or_default();
    if dbnames.len() > 1 {
        // sys.exit("-d/--database/db_name has multiple database, please
        //           provide a single one")
        eprintln!("-d/--database/db_name has multiple database, please provide a single one");
        return 1;
    }
    match shell(
        dbnames.first().map(String::as_str),
        shell_file.as_deref(),
        preferred_interface.as_deref(),
    )
    .await
    {
        Ok(()) => 0,
        // Python: an uncaught exception prints the traceback and exits 1
        Err(err) => {
            eprintln!("{err}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_namespace_lists_its_names_sorted() {
        let local_vars = LocalVars::new();
        let entries = local_vars.sorted_entries();
        assert_eq!(
            entries.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
            ["odoo", "openerp"],
            "{entries:?}"
        );
        assert!(local_vars.contains("odoo"));
        assert!(local_vars.contains("openerp"));
        assert!(!local_vars.contains("env"));
        assert!(!local_vars.contains("self"));

        // the listing of the Python source: `name: str(value)`
        let printed = entries.iter().map(|(n, v)| format!("{n}: {v}")).collect::<Vec<_>>();
        assert_eq!(printed[0], "odoo: <module 'odoo'>");
    }

    #[test]
    fn supported_shells_in_order() {
        assert_eq!(SUPPORTED_SHELLS, ["ipython", "ptpython", "bpython", "python"]);
    }

    #[test]
    fn the_shell_options_are_extracted_and_stored() {
        let (remaining, shell_file, shell_interface) = extract_shell_options(&args(&[
            "-d",
            "mydb",
            "--shell-file",
            "startup.py",
            "--shell-interface=python",
        ]))
        .unwrap();
        assert_eq!(remaining, args(&["-d", "mydb"]));
        assert_eq!(shell_file.as_deref(), Some("startup.py"));
        assert_eq!(shell_interface.as_deref(), Some("python"));

        // stored into the Config, like the optparse group would (config.get()
        // reads them back, the way `config.options.get()` does)
        assert_eq!(odoo::config::config().get("shell_file").as_str(), Some("startup.py"));
        assert_eq!(odoo::config::config().get("shell_interface").as_str(), Some("python"));

        // an option without its value is a parser error
        let err = extract_shell_options(&args(&["--shell-file"])).unwrap_err().to_string();
        assert!(err.contains("requires a value"), "{err}");
    }

    #[test]
    fn pythonstartup_from_the_option_or_the_environment() {
        // the rule, away from the global config (other tests store into it):
        // the option wins over the config and PYTHONSTARTUP
        let env = || Some("env.py".to_string());
        let cfg = Value::from("cfg.py");
        assert_eq!(pythonstartup_from(Some("a.py"), &cfg, env()), Some("a.py".to_string()));
        // an empty option is falsy: the config's shell_file
        assert_eq!(pythonstartup_from(Some(""), &cfg, env()), Some("cfg.py".to_string()));
        assert_eq!(pythonstartup_from(None, &cfg, env()), Some("cfg.py".to_string()));
        // an empty config value is falsy too: PYTHONSTARTUP
        assert_eq!(pythonstartup_from(None, &Value::from(""), env()), Some("env.py".to_string()));
        assert_eq!(pythonstartup_from(Some(""), &Value::Null, env()), Some("env.py".to_string()));
        // nothing given
        assert_eq!(pythonstartup_from(None, &Value::Null, None), None);
        // the option wins even with the real config
        assert_eq!(pythonstartup(Some("a.py")), Some("a.py".to_string()));
    }

    #[test]
    fn console_runsource_evaluates_in_the_namespace() {
        let mut console = Console::new(Object::new());
        // a statement writes into the locals
        console.runsource("x = 40 + 2").unwrap();
        assert_eq!(console.locals.get("x").unwrap().to_i64(), Some(42));
        // a broken source is a syntax error, not a panic
        assert!(console.runsource("1 +").is_err());
        assert_eq!(console.filename, "<console>");
    }

    #[test]
    fn the_keyboard_interrupt_flag() {
        raise_keyboard_interrupt();
        assert!(KEYBOARD_INTERRUPT.load(Ordering::SeqCst));
        KEYBOARD_INTERRUPT.store(false, Ordering::SeqCst);
    }
}
