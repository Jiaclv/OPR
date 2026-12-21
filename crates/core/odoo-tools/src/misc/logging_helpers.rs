//! Port of the logging helpers of `odoo/tools/misc.py`:
//! `unquote`, `mute_logger`, `lower_logging` (+ `MungedTracebackLogRecord`),
//! `stripped_sys_argv`, `dumpstacks`.
//!
//! The Python versions mutate `logging` handler/level objects; Rust's `log`
//! crate has no mutable global handler registry, so the guards here maintain a
//! process-wide registry ([`is_muted`], [`adjust_level`]) that the logging
//! backend (`odoo::logging` / `netsvc`, unit of the base crate) must consult
//! — see the status file, "For the integrator".
//!
//! Dropped (Python-interpreter specific): `MungedTracebackLogRecord` as a
//! `logging.LogRecord` subclass — its observable behaviour (munging
//! `Traceback (most recent call last):` in messages) is [`munge_message`].

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use once_cell::sync::Lazy;

use odoo::prelude::*;

/// `unquote`: a string whose `repr()` has no enclosing quotation marks or
/// escaping, keeping the original string untouched. One of the uses is to
/// preserve or insert bare variable names within dicts during eval() of a
/// dict's repr(). Use with care.
///
/// Some examples (notice that there are never quotes surrounding the
/// `active_id` name):
///
/// ```text
/// >>> unquote('active_id')
/// active_id
/// >>> d = {'test': unquote('active_id')}
/// >>> d
/// {'test': active_id}
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Unquote(pub String);

impl Unquote {
    /// `repr()`: the raw string, without quotes.
    pub fn py_repr(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Unquote {
    /// `str()`: the raw string.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for Unquote {
    fn from(s: &str) -> Unquote {
        Unquote(s.to_string())
    }
}

static MUTED_LOGGERS: Lazy<Mutex<HashSet<String>>> = Lazy::new(|| Mutex::new(HashSet::new()));

/// The state installed by [`lower_logging`], consulted by the logging backend
/// through [`adjust_level`].
static LOWERED_LOGGING: Lazy<Mutex<Option<(i32, i32)>>> = Lazy::new(|| Mutex::new(None));
static HAD_ERROR_LOG: AtomicBool = AtomicBool::new(false);

/// Temporary suppression of logging, the guard version of Python's
/// `mute_logger(*loggers)` context manager / decorator. The named loggers are
/// silenced (their messages are dropped) while the guard is alive; children
/// are silenced too, like Python records propagating to an ancestor handler.
///
/// ```text
/// let _guard = mute_logger(&["odoo.plic.ploc"]);
/// // ... nothing logged to 'odoo.plic.ploc' shows up
/// drop(_guard);
/// ```
///
/// The suppression only takes effect if the installed logging backend checks
/// [`is_muted`] (the `log` crate has no global registry the guard could
/// patch). For the closure form, prefer [`with_muted_loggers`].
pub fn mute_logger(loggers: &[&str]) -> MuteLogger {
    let guard = MuteLogger { loggers: loggers.iter().map(|s| s.to_string()).collect() };
    MUTED_LOGGERS.lock().expect("muted loggers mutex").extend(guard.loggers.iter().cloned());
    guard
}

/// The `@mute_logger(...)` decorator form: run `f` with the loggers muted.
pub fn with_muted_loggers<T>(loggers: &[&str], f: impl FnOnce() -> T) -> T {
    let _guard = mute_logger(loggers);
    f()
}

/// The guard returned by [`mute_logger`]: restoring happens on drop
/// (`__exit__`).
pub struct MuteLogger {
    loggers: Vec<String>,
}

impl Drop for MuteLogger {
    fn drop(&mut self) {
        let mut muted = MUTED_LOGGERS.lock().expect("muted loggers mutex");
        for logger in &self.loggers {
            muted.remove(logger);
        }
    }
}

/// Whether `logger_name` (a logger/target name like `odoo.models.dataset`)
/// is currently silenced by [`mute_logger`]. Hierarchical like Python:
/// muting `odoo.foo.bar` also silences `odoo.foo.bar.baz`.
pub fn is_muted(logger_name: &str) -> bool {
    let muted = MUTED_LOGGERS.lock().expect("muted loggers mutex");
    muted.contains(logger_name)
        || muted.iter().any(|m| logger_name.starts_with(m) && logger_name[m.len()..].starts_with('.'))
}

/// Temporary lowering of the max logging level, the guard version of Python's
/// `lower_logging(max_level, to_level=None)` handler: while the guard is
/// alive, records above `max_level` are reported at `to_level` (default
/// `max_level`) and [`had_error_log`] reports whether any was lowered.
///
/// The mapping only takes effect if the logging backend routes levels through
/// [`adjust_level`].
pub fn lower_logging(max_level: i32, to_level: Option<i32>) -> LowerLogging {
    let to_level = to_level.unwrap_or(max_level);
    {
        let mut state = LOWERED_LOGGING.lock().expect("lowered logging mutex");
        if state.is_some() {
            log::warn!("lower_logging: a lowering guard is already active, replacing it");
        }
        *state = Some((max_level, to_level));
    }
    HAD_ERROR_LOG.store(false, Ordering::SeqCst);
    LowerLogging { max_level, to_level }
}

/// The guard returned by [`lower_logging`] (`__enter__` returns the handler;
/// `had_error_log` is read from it).
pub struct LowerLogging {
    pub max_level: i32,
    pub to_level: i32,
}

impl LowerLogging {
    /// `self.had_error_log`: whether at least one record was lowered while
    /// the guard was alive.
    pub fn had_error_log(&self) -> bool {
        HAD_ERROR_LOG.load(Ordering::SeqCst)
    }
}

impl Drop for LowerLogging {
    /// `__exit__`: restore the previous handlers/level.
    fn drop(&mut self) {
        *LOWERED_LOGGING.lock().expect("lowered logging mutex") = None;
    }
}

/// For the logging backend: the effective level of a record, and whether it
/// had to be lowered (which marks the guard's `had_error_log`). With no
/// active guard this is `(level, false)`.
pub fn adjust_level(level: i32) -> (i32, bool) {
    match *LOWERED_LOGGING.lock().expect("lowered logging mutex") {
        Some((max_level, to_level)) if level > max_level => {
            HAD_ERROR_LOG.store(true, Ordering::SeqCst);
            (to_level, true)
        }
        _ => (level, false),
    }
}

/// `MungedTracebackLogRecord.getMessage`: munge a message so that the
/// traceback header is not picked up by tools scanning for real tracebacks
/// (`Traceback (most recent call last):` → `_Traceback_ (…)`).
pub fn munge_message(message: &str) -> String {
    message.replace("Traceback (most recent call last):", "_Traceback_ (most recent call last):")
}

/// The options always stripped by [`stripped_sys_argv`], and whether each
/// takes a value (`config.parser.get_option(s).takes_value()` in the Python
/// version; the Rust `Config` does not model option arity, so it is a table).
const DEFAULT_STRIP_ARGS: [(&str, bool); 6] = [
    ("--save", false),
    ("-u", true),
    ("--update", true),
    ("-i", true),
    ("--init", true),
    ("--i18n-overwrite", false),
];

/// Return sys.argv with some arguments stripped, suitable for reexecution or
/// subprocesses.
///
/// The Python version validates every strip argument against
/// `config.parser.has_option`; here the modelled options of
/// `odoo::config::config()` are checked (short options `-u` / `-i` map to
/// their long forms).
pub fn stripped_sys_argv(strip_args: &[String]) -> OdooResult<Vec<String>> {
    let argv: Vec<String> = std::env::args().collect();
    stripped_sys_argv_from(strip_args, &argv)
}

/// [`stripped_sys_argv`] on an explicit `argv` (the pure part, testable).
pub fn stripped_sys_argv_from(strip_args: &[String], argv: &[String]) -> OdooResult<Vec<String>> {
    // strip_args = sorted(set(strip_args) | DEFAULT)
    let mut all: Vec<String> = strip_args.to_vec();
    for (name, _) in DEFAULT_STRIP_ARGS {
        if !all.iter().any(|s| s == name) {
            all.push(name.to_string());
        }
    }
    all.sort();
    all.dedup();

    // `config.parser.has_option(s)` check
    for option in &all {
        let known = DEFAULT_STRIP_ARGS.iter().any(|(name, _)| name == option)
            || odoo::config::config().has(option.trim_start_matches('-'));
        if !known {
            return Err(OdooError::internal(format!("config option not found: {option}")));
        }
    }
    let takes_value = |option: &str| -> bool {
        DEFAULT_STRIP_ARGS
            .iter()
            .find(|(name, _)| *name == option)
            .map(|(_, takes)| *takes)
            .unwrap_or(false)
    };

    // longs, shorts = groupby(strip_args, key=startswith('--')) — sorted puts
    // the `--` options first
    let (longs, shorts): (Vec<&String>, Vec<&String>) =
        all.iter().partition(|option| option.starts_with("--"));
    let longs_eq: Vec<String> = longs.iter().filter(|l| takes_value(l)).map(|l| format!("{l}=")).collect();

    let starts_with_any = |arg: &str, prefixes: &[&String]| prefixes.iter().any(|p| arg.starts_with(p.as_str()));
    let strip = |args: &[String], i: usize| -> bool {
        starts_with_any(&args[i], &shorts)
            || starts_with_any(&args[i], &longs_eq.iter().collect::<Vec<_>>())
            || longs.iter().any(|l| args[i] == **l)
            || (i >= 1 && longs.iter().any(|l| **l == args[i - 1]) && takes_value(&args[i - 1]))
            || (i >= 1 && shorts.iter().any(|s| **s == args[i - 1]) && takes_value(&args[i - 1]))
    };

    let mut result = Vec::new();
    for (i, arg) in argv.iter().enumerate() {
        if !strip(argv, i) {
            result.push(arg.clone());
        }
    }
    Ok(result)
}

/// `dumpstacks()`: Signal handler: dump a stack trace for each existing
/// thread or given thread(s).
///
/// Rust has no access to the frames of *other* threads (the Python version
/// walks `sys._current_frames()`), so this logs a backtrace of the current
/// thread; thread metadata (db name, query counts) and greenlet dumps have no
/// equivalent and are not rendered.
pub fn dumpstacks() {
    let backtrace = std::backtrace::Backtrace::force_capture();
    log::info!("\n# Thread: {:?}", backtrace);
}

/// `odoo.loglevels.exception_to_unicode(e)`, re-exported by `misc`: the
/// exception message (`"\n".join(map(str, e.args))`, falling back to
/// `str(e)`).
pub fn exception_to_unicode(e: &OdooError) -> String {
    let args = e.args();
    if args.is_empty() {
        return e.to_string();
    }
    args.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unquote_repr() {
        // doctest of unquote
        let active_id = Unquote::from("active_id");
        assert_eq!(active_id.py_repr(), "active_id"); // no quotes
        assert_eq!(active_id.to_string(), "active_id");
        let d = v!({"test": Value::from(active_id.to_string())});
        assert_eq!(d.get("test").and_then(Value::as_str), Some("active_id"));
    }

    #[test]
    fn test_mute_logger_guard() {
        assert!(!is_muted("odoo.plic.ploc"));
        {
            let _guard = mute_logger(&["odoo.plic.ploc"]);
            assert!(is_muted("odoo.plic.ploc"));
            // children are muted too (records propagate to the ancestor)
            assert!(is_muted("odoo.plic.ploc.deeper"));
            assert!(!is_muted("odoo.plic"));
            assert!(!is_muted("odoo.plic.other"));
        }
        assert!(!is_muted("odoo.plic.ploc"));
    }

    #[test]
    fn test_with_muted_loggers() {
        assert!(!is_muted("odoo.foo.bar"));
        let result = with_muted_loggers(&["odoo.foo.bar"], || {
            assert!(is_muted("odoo.foo.bar"));
            6
        });
        assert_eq!(result, 6);
        assert!(!is_muted("odoo.foo.bar"));
    }

    #[test]
    fn test_lower_logging() {
        // levels strictly above max_level are lowered to to_level
        assert_eq!(adjust_level(40), (40, false));
        {
            let guard = lower_logging(odoo::loglevels::WARNING, Some(odoo::loglevels::INFO));
            assert_eq!(adjust_level(20), (20, false)); // at max_level: unchanged
            assert_eq!(adjust_level(40), (20, true)); // ERROR lowered to INFO
            assert!(guard.had_error_log());
        }
        assert_eq!(adjust_level(40), (40, false));
    }

    #[test]
    fn test_munge_message() {
        // MungedTracebackLogRecord.getMessage behaviour
        let msg = "Traceback (most recent call last):\n  File x";
        assert_eq!(munge_message(msg), "_Traceback_ (most recent call last):\n  File x");
        assert_eq!(munge_message("plain"), "plain");
    }

    #[test]
    fn test_exception_to_unicode() {
        // "\n".join(map(str, e.args))
        let e = OdooError::user("something went wrong");
        assert_eq!(exception_to_unicode(&e), "something went wrong");
        // a multi-argument exception joins its args (RedirectWarning has 4)
        let e = OdooError::RedirectWarning {
            message: "msg".to_string(),
            action: Value::Int(1),
            button_text: "go".to_string(),
            additional_context: Value::Null,
        };
        assert_eq!(exception_to_unicode(&e), "msg\n1\ngo\nNone");
    }

    #[test]
    fn test_stripped_sys_argv() {
        // -u base and --save are stripped (with the value of -u); -d keeps its value
        let argv = ["odoo-bin".to_string(), "-u".to_string(), "base".to_string(), "-d".to_string(), "db".to_string(), "--save".to_string()];
        let stripped = stripped_sys_argv_from(&["-u".to_string()], &argv).unwrap();
        assert_eq!(stripped, vec!["odoo-bin", "-d", "db"]);
        // --i18n-overwrite is a flag: stripped without consuming a value
        let argv = ["odoo-bin".to_string(), "--i18n-overwrite".to_string(), "--stop-after-init".to_string()];
        let stripped = stripped_sys_argv_from(&[], &argv).unwrap();
        assert_eq!(stripped, vec!["odoo-bin", "--stop-after-init"]);
        // unknown strip options are rejected (the Python assert)
        assert!(stripped_sys_argv_from(&["--not-an-option".to_string()], &argv).is_err());
    }
}
