//! Port of `odoo/logging.py`: the log formatters (`ColoredPercentStyle`,
//! `Formatter`, `ColoredFormatter`, `JSONFormatter`), the `PostgreSQLHandler`
//! and the color constants. The record type they format (`LogRecord`) and the
//! logger setup (`init_logger`) live in [`crate::netsvc`], as in the Python
//! tree (`odoo/netsvc.py` imports `odoo.logging`).
//!
//! Messages are emitted with the standard `log` macros (`info!`, `warn!`,
//! ...); the logger name is the Rust module path, the equivalent of Python's
//! `logging.getLogger(__name__)`. The default format is Odoo's:
//!
//! ```text
//! 2026-12-21 00:00:00,123 1234 INFO dbname odoo.modules.loading: message
//! ```

use std::collections::BTreeSet;

use crate::config::{Colors, DEFAULT_COLOR_SPEC};
use crate::exceptions::{OdooError, OdooResult};
use crate::loglevels;
use crate::netsvc::LogRecord;
use crate::value::py_float_repr;

/// A named logger, the port of `odoo.netsvc.Logger` (`logging.getLogger(name)`).
#[derive(Debug, Clone)]
pub struct Logger {
    pub name: String,
}

impl Logger {
    pub fn new(name: impl Into<String>) -> Self {
        Logger { name: name.into() }
    }

    fn emit(&self, level: log::Level, message: std::fmt::Arguments) {
        let mut builder = log::Record::builder();
        let record = builder.args(message).level(level).target(&self.name).build();
        log::logger().log(&record);
    }

    pub fn debug(&self, message: impl std::fmt::Display) {
        self.emit(log::Level::Debug, format_args!("{message}"));
    }

    pub fn info(&self, message: impl std::fmt::Display) {
        self.emit(log::Level::Info, format_args!("{message}"));
    }

    pub fn warning(&self, message: impl std::fmt::Display) {
        self.emit(log::Level::Warn, format_args!("{message}"));
    }

    pub fn error(&self, message: impl std::fmt::Display) {
        self.emit(log::Level::Error, format_args!("{message}"));
    }

    pub fn critical(&self, message: impl std::fmt::Display) {
        self.emit(log::Level::Error, format_args!("{message}"));
    }

    /// `logger.log(level, message, ...)` with a numeric Python level.
    pub fn log(&self, level: i32, message: impl std::fmt::Display) {
        match level {
            i32::MIN..=10 => self.debug(message),
            11..=20 => self.info(message),
            21..=30 => self.warning(message),
            _ => self.error(message),
        }
    }

    pub fn is_debug(&self) -> bool {
        let metadata = log::Metadata::builder().level(log::Level::Debug).target(&self.name).build();
        log::logger().enabled(&metadata)
    }
}

tokio::task_local! {
    static DBNAME: String;
}

thread_local! {
    static DBNAME_THREAD: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Run `fut` with `dbname` shown in every log line it emits (workers log for
/// the database they serve).
pub async fn with_dbname<F: std::future::Future>(dbname: &str, fut: F) -> F::Output {
    DBNAME.scope(dbname.to_string(), fut).await
}

/// The same for non-async code.
pub fn with_dbname_sync<T>(dbname: &str, f: impl FnOnce() -> T) -> T {
    DBNAME_THREAD.with(|slot| {
        let previous = slot.borrow_mut().replace(dbname.to_string());
        let out = f();
        *slot.borrow_mut() = previous;
        out
    })
}

/// The dbname of the current thread/task (`getattr(current_thread, 'dbname',
/// '?')`): `None` when not inside a database context.
pub(crate) fn current_dbname_option() -> Option<String> {
    if let Ok(name) = DBNAME.try_with(|n| n.clone()) {
        return Some(name);
    }
    DBNAME_THREAD.with(|slot| slot.borrow().clone())
}

/// The same with Python's `'?'` default (`LogRecord.dbname`).
pub(crate) fn current_dbname() -> String {
    current_dbname_option().unwrap_or_else(|| "?".to_string())
}

// ---------------------------------------------------------------------------
// Color constants (logging.py exports).
// ---------------------------------------------------------------------------

pub const BLACK: i32 = 0;
pub const RED: i32 = 1;
pub const GREEN: i32 = 2;
pub const YELLOW: i32 = 3;
pub const BLUE: i32 = 4;
pub const MAGENTA: i32 = 5;
pub const CYAN: i32 = 6;
pub const WHITE: i32 = 7;
pub const HIGH_INTENSITY: i32 = 8;
pub const DEFAULT: i32 = 9;

pub const HI_BLACK: i32 = BLACK + HIGH_INTENSITY;
pub const HI_RED: i32 = RED + HIGH_INTENSITY;
pub const HI_GREEN: i32 = GREEN + HIGH_INTENSITY;
pub const HI_YELLOW: i32 = YELLOW + HIGH_INTENSITY;
pub const HI_BLUE: i32 = BLUE + HIGH_INTENSITY;
pub const HI_MAGENTA: i32 = MAGENTA + HIGH_INTENSITY;
pub const HI_CYAN: i32 = CYAN + HIGH_INTENSITY;
pub const HI_WHITE: i32 = WHITE + HIGH_INTENSITY;

/// The background is set with 40 plus the number of the color, and the
/// foreground with 30; these are the sequences needed to get colored output.
pub const RESET_SEQ: &str = "\x1b[0m";
pub const COLOR_SEQ: &str = "\x1b[1;%dm";
pub const BOLD_SEQ: &str = "\x1b[1m";
pub const COLOR_PATTERN: &str = "\x1b[1;%dm\x1b[1;%dm%s\x1b[0m";
pub const TRUE_COLOR_PATTERN: &str = "\x1b[38;5;%dm%s\x1b[0m";

/// `LEVEL_COLOR_MAPPING`: `(foreground, background)` per numeric level.
pub fn level_color_mapping(levelno: i32) -> (i32, i32) {
    match levelno {
        loglevels::DEBUG => (BLUE, DEFAULT),
        loglevels::INFO => (GREEN, DEFAULT),
        loglevels::WARNING => (YELLOW, DEFAULT),
        loglevels::ERROR => (RED, DEFAULT),
        loglevels::CRITICAL => (WHITE, RED),
        _ => (GREEN, DEFAULT),
    }
}

/// All colors but black, grey, silver, WARNING and ERROR; length is prime (11).
pub const PID_COLORS: [i32; 11] = [
    GREEN, BLUE, MAGENTA, CYAN, HI_RED, HI_GREEN, HI_YELLOW, HI_BLUE, HI_MAGENTA, HI_CYAN, HI_WHITE,
];

// ---------------------------------------------------------------------------
// `%(key)s`-style substitution.
// ---------------------------------------------------------------------------

/// Python's `%(key)s` substitution over a value lookup (`PercentStyle._fmt`).
/// Unknown keys are left empty (Python raises KeyError on them).
fn percent_format(fmt: &str, value: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(fmt.len());
    let mut chars = fmt.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('%') => {
                chars.next();
                out.push('%');
            }
            Some('(') => {
                chars.next();
                let mut name = String::new();
                let mut closed = false;
                for c in chars.by_ref() {
                    if c == ')' {
                        closed = true;
                        break;
                    }
                    name.push(c);
                }
                if closed {
                    // the conversion character ('s', 'd', ...) is consumed
                    let _ = chars.next();
                    out.push_str(&value(&name).unwrap_or_default());
                } else {
                    out.push_str("%(");
                    out.push_str(&name);
                }
            }
            _ => out.push('%'),
        }
    }
    out
}

/// Python's `fmt % args` for the color pattern constants (`%d` / `%s`).
fn percent_args(fmt: &str, args: &[String]) -> String {
    let mut args = args.iter();
    let mut out = String::with_capacity(fmt.len());
    let mut chars = fmt.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('d') | Some('s') | Some('i') => {
                out.push_str(args.next().map(|s| s.as_str()).unwrap_or(""))
            }
            Some('%') => out.push('%'),
            Some(other) => {
                out.push('%');
                out.push(other);
            }
            None => out.push('%'),
        }
    }
    out
}

/// The string value of a record attribute, the keys of
/// `logging.LogRecord.__dict__` plus the Odoo additions (`thread_native`,
/// `dbname`, `test`).
fn record_field_str(record: &LogRecord, key: &str) -> Option<String> {
    match key {
        "name" => Some(record.name.clone()),
        "msg" => Some(record.msg.clone()),
        "message" | "colored_message" => Some(record.message.clone()),
        "levelname" => Some(record.levelname.clone()),
        "levelno" => Some(record.levelno.to_string()),
        "pathname" => Some(record.pathname.clone()),
        "filename" => Some(record.filename.clone()),
        "module" => Some(record.module.clone()),
        "lineno" => Some(record.lineno.to_string()),
        "funcName" => Some(record.func.clone()),
        "created" => Some(py_float_repr(record.created)),
        "msecs" => Some(record.msecs.to_string()),
        "relativeCreated" => Some(py_float_repr(record.relative_created)),
        "thread" => Some(record.thread.to_string()),
        "threadName" => Some(record.thread_name.clone()),
        "thread_native" => Some(record.thread_native.to_string()),
        "process" => Some(record.process.to_string()),
        "processName" => Some(record.process_name.clone()),
        "taskName" => record.task_name.clone(),
        "dbname" => Some(record.dbname.clone()),
        "test" => record.test.clone(),
        "exc_text" => Some(record.exc_text.clone()),
        "stack_info" => Some(record.stack_info.clone()),
        _ => None,
    }
}

/// `Formatter.formatTime` (Python's default format appends `,mmm`).
fn format_time_value(record: &LogRecord, datefmt: Option<&str>) -> String {
    let secs = record.created.floor() as i64;
    let millis = ((record.created - record.created.floor()) * 1000.0).floor() as u32;
    let dt = chrono::DateTime::from_timestamp(secs, 0)
        .unwrap_or_default()
        .with_timezone(&chrono::Local);
    match datefmt {
        // chrono patterns cover the strftime specifiers Odoo passes; this is
        // not a full strftime port.
        Some(datefmt) => dt.format(datefmt).to_string(),
        None => format!("{},{:03}", dt.format("%Y-%m-%d %H:%M:%S"), millis),
    }
}

// ---------------------------------------------------------------------------
// ColoredPercentStyle, Formatter, ColoredFormatter.
// ---------------------------------------------------------------------------

/// `logging.PercentStyle` that colors the level name and the process id.
#[derive(Debug, Clone)]
pub struct ColoredPercentStyle {
    pub fmt: String,
    pub datefmt: Option<String>,
    pub colors: Option<Colors>,
}

impl ColoredPercentStyle {
    pub fn new(fmt: impl Into<String>, datefmt: Option<&str>, colors: Option<Colors>) -> Self {
        ColoredPercentStyle { fmt: fmt.into(), datefmt: datefmt.map(|s| s.to_string()), colors }
    }

    pub fn _format(&self, record: &LogRecord) -> String {
        // tools.config.colors may be updated after the Formatter
        // initialization, so we need to get the latest value.
        let colors = self
            .colors
            .clone()
            .unwrap_or_else(|| crate::config::config().colors.clone());
        let asctime = format_time_value(record, self.datefmt.as_deref());
        let (fg_color, bg_color) = level_color_mapping(record.levelno);
        let mut acc: Vec<(&str, String)> = Vec::new();
        if colors.loglevel {
            acc.push((
                "levelname",
                // COLOR_PATTERN % (30 + fg_color, 40 + bg_color, record.levelname)
                percent_args(
                    COLOR_PATTERN,
                    &[(30 + fg_color).to_string(), (40 + bg_color).to_string(), record.levelname.clone()],
                ),
            ));
        }
        if colors.pid {
            let color = PID_COLORS[(record.thread_native as usize) % PID_COLORS.len()];
            acc.push((
                "process",
                // TRUE_COLOR_PATTERN % (PID_COLORS[...], record.thread_native)
                percent_args(
                    TRUE_COLOR_PATTERN,
                    &[color.to_string(), record.thread_native.to_string()],
                ),
            ));
        }
        percent_format(&self.fmt, &|key| {
            if key == "asctime" {
                Some(asctime.clone())
            } else {
                acc.iter().find(|(k, _)| *k == key)
                    .map(|(_, v)| v.clone())
                    .or_else(|| record_field_str(record, key))
            }
        })
    }
}

/// `logging.Formatter` with Odoo's default format.
#[derive(Debug, Clone)]
pub struct Formatter {
    pub fmt: String,
    pub datefmt: Option<String>,
}

impl Formatter {
    pub const DEFAULT_FORMAT: &'static str =
        "%(asctime)s %(process)s %(levelname)s %(dbname)s %(name)s: %(message)s";

    pub fn new(fmt: Option<&str>, datefmt: Option<&str>) -> Self {
        Formatter {
            fmt: fmt.map(|s| s.to_string()).unwrap_or_else(|| Formatter::DEFAULT_FORMAT.to_string()),
            datefmt: datefmt.map(|s| s.to_string()),
        }
    }

    /// `formatTime(record, datefmt)`.
    pub fn format_time(&self, record: &LogRecord) -> String {
        format_time_value(record, self.datefmt.as_deref())
    }

    pub fn format(&self, record: &LogRecord) -> String {
        let asctime = self.format_time(record);
        percent_format(&self.fmt, &|key| {
            if key == "asctime" {
                Some(asctime.clone())
            } else {
                record_field_str(record, key)
            }
        })
    }
}

/// `logging.Formatter` whose style colors the level name and process id.
#[derive(Debug, Clone)]
pub struct ColoredFormatter {
    pub _style: ColoredPercentStyle,
}

impl ColoredFormatter {
    pub fn new(
        fmt: Option<&str>,
        datefmt: Option<&str>,
        colors: Option<Colors>,
    ) -> Self {
        let fmt = fmt
            .map(|s| s.to_string())
            .unwrap_or_else(|| Formatter::DEFAULT_FORMAT.to_string());
        // fmt.replace('%(message)s', '%(colored_message)s')
        let fmt = fmt.replace("%(message)s", "%(colored_message)s");
        ColoredFormatter { _style: ColoredPercentStyle::new(fmt, datefmt, colors) }
    }

    pub fn format(&self, record: &LogRecord) -> String {
        // if not hasattr(record, 'colored_message'): record.colored_message =
        // record.getMessage() — our records always have the formatted message.
        self._style._format(record)
    }
}

// ---------------------------------------------------------------------------
// JSONFormatter.
// ---------------------------------------------------------------------------

/// `logging.Formatter` producing JSON documents.
#[derive(Debug, Clone)]
pub struct JSONFormatter {
    pub datefmt: Option<String>,
    pub record_keys: Option<Vec<String>>,
    pub additional_record_keys: BTreeSet<String>,
    pub ignore_record_keys: BTreeSet<String>,
}

impl JSONFormatter {
    pub const DEFAULT_IMPLICIT_RECORD_KEYS: [&'static str; 3] =
        ["message", "test", "exc_info"];
    pub const DEFAULT_IGNORED_RECORD_KEYS: [&'static str; 7] =
        ["msecs", "relativeCreated", "asctime", "filename", "module", "msg", "args"];

    /// `__init__(record_keys=..., ignore_record_keys=..., additional_record_keys=...)`.
    pub fn new(
        datefmt: Option<&str>,
        record_keys: Option<Vec<String>>,
        ignore_record_keys: Option<Vec<String>>,
        additional_record_keys: Option<Vec<String>>,
    ) -> OdooResult<Self> {
        if record_keys.is_some() && (ignore_record_keys.is_some() || additional_record_keys.is_some()) {
            return Err(OdooError::internal(
                "record_keys is exclusive with ignore_record_keys / additional_record_keys",
            ));
        }
        Ok(JSONFormatter {
            datefmt: datefmt.map(|s| s.to_string()),
            record_keys,
            additional_record_keys: additional_record_keys.unwrap_or_default().into_iter().collect(),
            ignore_record_keys: ignore_record_keys.unwrap_or_default().into_iter().collect(),
        })
    }

    pub fn format(&self, record: &LogRecord) -> String {
        let mut record_json = serde_json::Map::new();
        let keys = self
            .record_keys
            .clone()
            .unwrap_or_else(|| self._get_default_record_keys(record));
        for key in keys {
            match key.as_str() {
                "exc_info" => {
                    if record.exc_info {
                        if record.exc_text.is_empty() {
                            // formatException: our records carry the formatted
                            // traceback in exc_text already.
                        }
                        record_json.insert(key, serde_json::Value::from(record.exc_text.clone()));
                    }
                }
                "stack_info" => {
                    if !record.stack_info.is_empty() {
                        record_json.insert(key, serde_json::Value::from(record.stack_info.clone()));
                    }
                }
                "message" => {
                    record_json.insert(key, serde_json::Value::from(record.message.clone()));
                }
                "asctime" => {
                    record_json.insert(
                        key,
                        serde_json::Value::from(format_time_value(record, self.datefmt.as_deref())),
                    );
                }
                _ => {
                    if let Some(value) = record_attr_json(record, &key) {
                        record_json.insert(key, value);
                    }
                }
            }
        }
        serde_json::to_string(&record_json).unwrap_or_else(|_| "{}".to_string())
    }

    pub fn _get_default_record_keys(&self, _record: &LogRecord) -> Vec<String> {
        let mut keys: BTreeSet<String> = record_field_names()
            .into_iter()
            .map(|s| s.to_string())
            .collect();
        for key in Self::DEFAULT_IMPLICIT_RECORD_KEYS {
            keys.insert(key.to_string());
        }
        for key in Self::DEFAULT_IGNORED_RECORD_KEYS {
            keys.remove(key);
        }
        for key in &self.ignore_record_keys {
            keys.remove(key);
        }
        for key in &self.additional_record_keys {
            keys.insert(key.clone());
        }
        keys.into_iter().collect()
    }
}

/// The record attribute names this port models (Python `record.__dict__`).
fn record_field_names() -> [&'static str; 24] {
    [
        "name", "msg", "args", "levelname", "levelno", "pathname", "filename", "module",
        "exc_info", "exc_text", "stack_info", "lineno", "funcName", "created", "msecs",
        "relativeCreated", "thread", "threadName", "thread_native", "process", "processName",
        "taskName", "dbname", "test",
    ]
}

fn record_attr_json(record: &LogRecord, key: &str) -> Option<serde_json::Value> {
    let s = record_field_str(record, key)?;
    match key {
        "levelno" | "lineno" | "thread" | "thread_native" | "process" => {
            s.parse::<i64>().ok().map(serde_json::Value::from)
        }
        "created" | "msecs" | "relativeCreated" => {
            s.parse::<f64>().ok().map(serde_json::Value::from)
        }
        "exc_info" => Some(serde_json::Value::from(record.exc_info)),
        _ => Some(serde_json::Value::from(s)),
    }
}

// ---------------------------------------------------------------------------
// PostgreSQLHandler.
// ---------------------------------------------------------------------------

/// `logging.Handler` storing logs in the database, by default the current
/// database, can be set using `--log-db=DBNAME`.
#[derive(Debug, Clone)]
pub struct PostgreSQLHandler {
    _log_db: Option<String>,
    _support_metadata: bool,
    level: i32,
}

impl PostgreSQLHandler {
    pub fn new(log_db: &str) -> Self {
        let _log_db = if log_db == "%d" { None } else { Some(log_db.to_string()) };
        // __init__ also probes `information_schema.columns` for the
        // `metadata` column of ir_logging; that needs a synchronous database
        // connection (sql_db is async), so the probe is part of the emit gap.
        PostgreSQLHandler { _log_db, _support_metadata: false, level: loglevels::NOTSET }
    }

    /// `handler.setLevel(level)`.
    pub fn set_level(&mut self, level: i32) {
        self.level = level;
    }

    pub fn level(&self) -> i32 {
        self.level
    }

    /// `logging.getLevelName(record.levelno)`. RUNBOT (25) names INFO,
    /// like `logging._levelToName[RUNBOT] = "INFO"` in
    /// `odoo/_monkeypatches/logging.py`.
    fn python_level_name(levelno: i32) -> String {
        match levelno {
            loglevels::CRITICAL => "CRITICAL".to_string(),
            loglevels::ERROR => "ERROR".to_string(),
            loglevels::WARNING => "WARNING".to_string(),
            loglevels::RUNBOT => "INFO".to_string(),
            loglevels::INFO => "INFO".to_string(),
            loglevels::DEBUG => "DEBUG".to_string(),
            loglevels::NOTSET => "NOTSET".to_string(),
            other => format!("Level {other}"),
        }
    }

    /// `handler.emit(record)`: the level filter and the message formatting of
    /// the Python source; the database write itself is a porting gap.
    pub fn emit(&self, record: &LogRecord) {
        if record.levelno < self.level {
            return;
        }
        let ct_db = current_dbname_option();
        let dbname = self._log_db.clone().or(ct_db.clone());
        let Some(dbname) = dbname else {
            return;
        };
        // record.msg % record.args — the `log` macros format the message.
        let mut msg = record.message.clone();
        let traceback = &record.exc_text;
        if !traceback.is_empty() {
            msg = format!("{msg}\n{traceback}");
        }
        // we do not use record.levelname because it may have been changed by
        // ColoredFormatter.
        let levelname = Self::python_level_name(record.levelno);
        let _val = ("server", ct_db, &record.name, levelname, msg, &record.pathname, record.lineno, &record.func);
        let metadata = if self._support_metadata { record.test.clone() } else { None };
        todo!(
            "TODO(port): logging.py:41 PostgreSQLHandler.emit inserts into ir_logging of database {dbname:?} \
             (metadata={metadata:?}); needs a synchronous DB write (sql_db is async) and tools.mute_logger (unit tools)"
        );
    }
}

/// The default `[colors]` spec values, for the save path of the config.
pub fn default_color_spec() -> &'static [(&'static str, &'static str)] {
    &DEFAULT_COLOR_SPEC
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(levelno: i32, levelname: &str, name: &str, message: &str) -> LogRecord {
        let mut r = LogRecord::new(levelno, levelname, name, message);
        r.thread_native = 7;
        r.process = 123;
        r.dbname = "demo".to_string();
        r
    }

    #[test]
    fn formatter_default_format() {
        let f = Formatter::new(None, None);
        let r = record(loglevels::INFO, "INFO", "odoo.test", "hello");
        let line = f.format(&r);
        assert!(line.ends_with(" INFO demo odoo.test: hello"), "{line}");
        assert!(line.contains(" 123 "), "{line}");
        // asctime: `2026-01-01 00:00:00,mmm`
        let asctime = f.format_time(&r);
        assert!(asctime.contains(','), "{asctime}");
        assert_eq!(asctime.split(',').next().unwrap().len(), 19);
        assert_eq!(asctime.split(',').nth(1).unwrap().len(), 3);
    }

    #[test]
    fn percent_format_substitutes() {
        let out = percent_format("%(asctime)s %(levelname)s: %(message)s", &|k| match k {
            "asctime" => Some("T".to_string()),
            "levelname" => Some("INFO".to_string()),
            "message" => Some("hi".to_string()),
            _ => None,
        });
        assert_eq!(out, "T INFO: hi");
        assert_eq!(percent_format("100%% sure", &|_| None), "100% sure");
    }

    #[test]
    fn colored_formatter_coloring() {
        let colors = Colors::all(true);
        let f = ColoredFormatter::new(None, None, Some(colors));
        let r = record(loglevels::WARNING, "WARNING", "odoo.w", "boom");
        let line = f.format(&r);
        assert!(line.contains(RESET_SEQ), "{line}");
        assert!(line.contains("WARNING"), "{line}");
        // pid colored with TRUE_COLOR_PATTERN
        assert!(line.contains("\x1b[38;5;"), "{line}");

        let f = ColoredFormatter::new(None, None, Some(Colors::all(false)));
        let line = f.format(&r);
        assert!(!line.contains(RESET_SEQ), "{line}");
    }

    #[test]
    fn json_formatter_keys() {
        let f = JSONFormatter::new(None, None, None, None).unwrap();
        let mut r = record(loglevels::ERROR, "ERROR", "odoo.j", "bad");
        r.exc_info = true;
        r.exc_text = "Traceback...".to_string();
        r.test = Some("test_demo".to_string());
        let json = f.format(&r);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["message"], "bad");
        assert_eq!(v["name"], "odoo.j");
        assert_eq!(v["dbname"], "demo");
        assert_eq!(v["exc_info"], "Traceback...");
        assert_eq!(v["test"], "test_demo");
        assert_eq!(v["levelname"], "ERROR");
        // ignored keys are absent
        assert!(v.get("msecs").is_none());
        assert!(v.get("msg").is_none());
        assert!(v.get("args").is_none());
        assert!(v.get("filename").is_none());
        assert!(v.get("module").is_none());
        assert!(v.get("asctime").is_none());
        assert!(v.get("relativeCreated").is_none());
        // keys are sorted
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(|k| k.as_str()).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(keys, sorted);

        // None-valued attributes are skipped
        let r = record(loglevels::INFO, "INFO", "odoo.j", "x");
        let json = JSONFormatter::new(None, None, None, None).unwrap().format(&r);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(v.get("taskName").is_none());
        assert!(v.get("test").is_none());
    }

    #[test]
    fn json_formatter_explicit_keys() {
        let f = JSONFormatter::new(
            None,
            Some(vec!["name".to_string(), "message".to_string()]),
            None,
            None,
        )
        .unwrap();
        let r = record(loglevels::INFO, "INFO", "odoo.j", "m");
        let json = f.format(&r);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 2);

        // record_keys is exclusive with ignore/additional
        assert!(JSONFormatter::new(
            None,
            Some(vec!["name".to_string()]),
            Some(vec!["msg".to_string()]),
            None,
        )
        .is_err());
    }

    #[test]
    fn json_formatter_ignore_and_additional() {
        let f = JSONFormatter::new(
            None,
            None,
            Some(vec!["name".to_string()]),
            Some(vec!["custom".to_string()]),
        )
        .unwrap();
        let r = record(loglevels::INFO, "INFO", "odoo.j", "m");
        let keys = f._get_default_record_keys(&r);
        assert!(!keys.contains(&"name".to_string()));
        assert!(keys.contains(&"custom".to_string()));
        // the additional key has no value: it is skipped in the output
        let json = f.format(&r);
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(v.get("custom").is_none());
    }

    #[test]
    fn postgresql_handler_level_filter() {
        let mut h = PostgreSQLHandler::new("mydb");
        assert_eq!(h.level(), loglevels::NOTSET);
        h.set_level(loglevels::WARNING);
        // below the level: filtered out without reaching the (todo!) emit
        let r = record(loglevels::INFO, "INFO", "odoo.p", "x");
        h.emit(&r);
    }

    #[test]
    fn level_name_mapping() {
        assert_eq!(PostgreSQLHandler::python_level_name(loglevels::INFO), "INFO");
        // RUNBOT (25) is displayed as INFO (odoo/_monkeypatches/logging.py)
        assert_eq!(PostgreSQLHandler::python_level_name(loglevels::RUNBOT), "INFO");
        assert_eq!(PostgreSQLHandler::python_level_name(26), "Level 26");
    }

    #[test]
    fn color_constants() {
        assert_eq!(PID_COLORS.len(), 11);
        assert_eq!(HI_WHITE, 15);
        assert_eq!(level_color_mapping(loglevels::CRITICAL), (WHITE, RED));
        assert_eq!(level_color_mapping(25), (GREEN, DEFAULT));
        assert!(default_color_spec().iter().any(|(k, _)| *k == "loglevel"));
    }
}
