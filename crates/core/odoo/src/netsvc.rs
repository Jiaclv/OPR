//! Port of `odoo/netsvc.py`: the log record factory (`LogRecord`), the logger
//! setup (`init_logger`) and `showwarning_with_traceback`. The formatters and
//! the `PostgreSQLHandler` live in [`crate::logging`].

use std::io::Write;
use std::sync::Mutex;
use std::time::Instant;

use crate::config;
use crate::loglevels;
use crate::logging::{ColoredFormatter, PostgreSQLHandler};

pub use crate::logging::{with_dbname, with_dbname_sync, Logger};

/// `DEFAULT_LOG_CONFIGURATION`.
pub const DEFAULT_LOG_CONFIGURATION: [&str; 1] = [":INFO"];

/// `PSEUDOCONFIG_MAPPER`: the `--log-level` values that expand to log
/// handler configurations.
pub fn pseudoconfig_mapper(level: &str) -> &'static [&'static str] {
    match level {
        "debug" => &["odoo:DEBUG", "odoo.sql_db:INFO"],
        "debug_sql" => &["odoo.sql_db:DEBUG"],
        "info" => &[],
        "runbot" => &["odoo:RUNBOT"],
        "warn" => &["odoo:WARNING"],
        "error" => &["odoo:ERROR"],
        "critical" => &["odoo:CRITICAL"],
        // 'debug_rpc', 'test', 'debug_rpc_answer', 'notset' and unknown
        // values map to no extra configuration.
        _ => &[],
    }
}

/// Python's numeric levels for the level names used by `init_logger`
/// (`getattr(logging, level, logging.INFO)`). `RUNBOT` is the level the
/// `odoo/_monkeypatches/logging.py` patch registers on the logging module.
fn python_level_number(level: &str) -> i32 {
    match level {
        "NOTSET" => loglevels::NOTSET,
        "DEBUG" => loglevels::DEBUG,
        "INFO" => loglevels::INFO,
        "RUNBOT" => loglevels::RUNBOT,
        "WARNING" | "WARN" => loglevels::WARNING,
        "ERROR" => loglevels::ERROR,
        "CRITICAL" | "FATAL" | "CRIT" => loglevels::CRITICAL,
        _ => loglevels::INFO,
    }
}

/// The log level name of a numeric Python level (`logging.getLevelName`).
/// RUNBOT records are displayed as INFO (`logging._levelToName[RUNBOT] =
/// "INFO"` in `odoo/_monkeypatches/logging.py`).
pub(crate) fn level_name(levelno: i32) -> &'static str {
    match levelno {
        loglevels::CRITICAL => "CRITICAL",
        loglevels::ERROR => "ERROR",
        loglevels::WARNING => "WARNING",
        loglevels::RUNBOT => "INFO",
        loglevels::INFO => "INFO",
        loglevels::DEBUG => "DEBUG",
        loglevels::NOTSET => "NOTSET",
        // log::Level::Trace and other out-of-Python levels
        _ => "TRACE",
    }
}

fn log_level_to_python(level: log::Level) -> i32 {
    match level {
        log::Level::Error => loglevels::ERROR,
        log::Level::Warn => loglevels::WARNING,
        log::Level::Info => loglevels::INFO,
        log::Level::Debug => loglevels::DEBUG,
        log::Level::Trace => 5,
    }
}

fn start_instant() -> &'static Instant {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now)
}

static THREAD_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_thread_id(counter: &'static std::sync::atomic::AtomicU64) -> u64 {
    thread_local! {
        static NATIVE: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
    }
    NATIVE.with(|slot| {
        if slot.get().is_none() {
            slot.set(Some(counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        }
        slot.get().unwrap()
    })
}

/// The port of `netsvc.LogRecord` (a `logging.LogRecord` with the Odoo
/// additions `thread_native`, `dbname` and `test`).
#[derive(Debug, Clone)]
pub struct LogRecord {
    pub name: String,
    /// numeric level (`record.levelno`)
    pub levelno: i32,
    pub levelname: String,
    pub msg: String,
    /// the formatted message (`record.getMessage()`)
    pub message: String,
    /// `record.args` — the `log` macros format them already
    pub args: Vec<String>,
    pub exc_info: bool,
    pub exc_text: String,
    pub stack_info: String,
    pub pathname: String,
    pub filename: String,
    pub module: String,
    pub lineno: u32,
    /// `record.funcName` (the Rust module path)
    pub func: String,
    pub created: f64,
    pub msecs: f64,
    pub relative_created: f64,
    /// `threading.get_ident()` equivalent
    pub thread: u64,
    pub thread_name: String,
    /// `threading.get_native_id()` equivalent: a per-process thread sequence
    /// (std exposes no native thread id).
    pub thread_native: u64,
    pub process: u32,
    pub process_name: String,
    pub task_name: Option<String>,
    /// `getattr(threading.current_thread(), 'dbname', '?')`
    pub dbname: String,
    /// `modules.module.current_test` metadata (unit modules — always None here)
    pub test: Option<String>,
}

impl LogRecord {
    /// Build a record from a `log` crate record.
    pub fn from_log(record: &log::Record) -> LogRecord {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let created = now.as_secs_f64();
        let msecs = (created - created.floor()) * 1000.0;
        let pathname = record.file().unwrap_or("").to_string();
        let filename = pathname.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        let module = filename.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(&filename).to_string();
        LogRecord {
            name: record.target().to_string(),
            levelno: log_level_to_python(record.level()),
            levelname: level_name(log_level_to_python(record.level())).to_string(),
            msg: record.args().to_string(),
            message: record.args().to_string(),
            args: Vec::new(),
            exc_info: false,
            exc_text: String::new(),
            stack_info: String::new(),
            pathname,
            filename,
            module,
            lineno: record.line().unwrap_or(0),
            func: record.module_path().unwrap_or("").to_string(),
            created,
            msecs,
            relative_created: start_instant().elapsed().as_secs_f64(),
            thread: next_thread_id(&THREAD_SEQ),
            thread_name: std::thread::current().name().unwrap_or("thread").to_string(),
            thread_native: next_thread_id(&THREAD_SEQ),
            process: std::process::id(),
            process_name: "MainProcess".to_string(),
            task_name: None,
            dbname: crate::logging::current_dbname(),
            // TODO(port): netsvc.py:37 uses modules.module.current_test
            // (unit modules) to attach the test log metadata. A todo!() here
            // would panic on every log line, so the metadata is None and the
            // gap is tracked in porting/status/base-config.md instead.
            test: None,
        }
    }

    /// A synthetic record (used by tests and by ported code that logs
    /// programmatically).
    pub fn new(levelno: i32, levelname: &str, name: &str, message: &str) -> LogRecord {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let created = now.as_secs_f64();
        LogRecord {
            name: name.to_string(),
            levelno,
            levelname: levelname.to_string(),
            msg: message.to_string(),
            message: message.to_string(),
            args: Vec::new(),
            exc_info: false,
            exc_text: String::new(),
            stack_info: String::new(),
            pathname: String::new(),
            filename: String::new(),
            module: String::new(),
            lineno: 0,
            func: String::new(),
            created,
            msecs: (created - created.floor()) * 1000.0,
            relative_created: start_instant().elapsed().as_secs_f64(),
            thread: next_thread_id(&THREAD_SEQ),
            thread_name: std::thread::current().name().unwrap_or("thread").to_string(),
            thread_native: next_thread_id(&THREAD_SEQ),
            process: std::process::id(),
            process_name: "MainProcess".to_string(),
            task_name: None,
            dbname: crate::logging::current_dbname(),
            // TODO(port): netsvc.py:37 uses modules.module.current_test (unit modules).
            test: None,
        }
    }

    /// `record.getMessage()`.
    pub fn get_message(&self) -> String {
        self.message.clone()
    }
}

// ---------------------------------------------------------------------------
// The root handler installed by init_logger (logging's root logger with a
// StreamHandler / FileHandler).
// ---------------------------------------------------------------------------

struct OdooLogger {
    /// the effective level per logger name ('' is the root logger)
    root_level: i32,
    logger_levels: Vec<(String, i32)>,
    file: Mutex<Option<std::fs::File>>,
    postgresql: Option<PostgreSQLHandler>,
}

impl OdooLogger {
    /// The effective level of a logger name: the level of the nearest
    /// configured ancestor logger, or the root level.
    fn effective_level(&self, target: &str) -> i32 {
        let mut best: Option<(usize, i32)> = None;
        for (name, level) in &self.logger_levels {
            if target.starts_with(name.as_str()) {
                match best {
                    Some((len, _)) if len >= name.len() => {}
                    _ => best = Some((name.len(), *level)),
                }
            }
        }
        best.map(|(_, level)| level).unwrap_or(self.root_level)
    }

    fn enabled_level(&self, target: &str, level: i32) -> bool {
        // Python: a record is emitted when its levelno >= the logger level.
        level >= self.effective_level(target)
    }

    fn write_line(&self, line: &str) {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(line.as_bytes());
        if let Ok(mut file) = self.file.lock() {
            if let Some(f) = file.as_mut() {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }
}

impl log::Log for OdooLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        self.enabled_level(metadata.target(), log_level_to_python(metadata.level()))
    }

    fn log(&self, record: &log::Record) {
        let levelno = log_level_to_python(record.level());
        if !self.enabled_level(record.target(), levelno) {
            return;
        }
        let record = LogRecord::from_log(record);

        // Normal Handler on stderr, formatter = ColoredFormatter()
        let formatter = ColoredFormatter::new(None, None, None);
        let mut line = formatter.format(&record);
        line.push('\n');
        self.write_line(&line);

        if let Some(postgresql) = &self.postgresql {
            postgresql.emit(&record);
        }
    }

    fn flush(&self) {}
}

/// `odoo.netsvc.init_logger()`: install the logger from the configuration.
/// Returns false when a logger was already installed (Python returns early
/// when `logging.getLogRecordFactory()` is already `LogRecord`).
pub fn init_logger() -> bool {
    let config = config::config();

    // Python replaces warnings.showwarning and enables deprecation warnings:
    // there is no warnings machinery in Rust (see showwarning_with_traceback).

    if let Some(conf) = config.log_config.clone().filter(|c| !c.is_empty()) {
        todo!("TODO(port): netsvc.py:94 --log-config applies a dictConfig JSON/TOML logging \
               configuration (the log crate has no dictConfig equivalent); conf={conf:?}")
    }

    let logfile = config.logfile.clone().filter(|p| !p.is_empty());

    if config.syslog {
        // SysLog Handler — NTEventLogHandler / SysLogHandler need platform
        // syslog APIs.
        todo!("TODO(port): netsvc.py:112 --syslog installs NTEventLogHandler (Windows) or \
               SysLogHandler (/dev/log, /var/run/log); needs platform syslog APIs")
    }

    // LogFile Handler
    let file = logfile.and_then(|logf| {
        if let Some(dirname) = std::path::Path::new(&logf).parent().filter(|d| !d.as_os_str().is_empty()) {
            if !dirname.is_dir() && std::fs::create_dir_all(dirname).is_err() {
                eprintln!("ERROR: couldn't create the logfile directory. Logging to the standard output.");
                return None;
            }
        }
        std::fs::OpenOptions::new().create(true).append(true).open(&logf).ok()
    });

    // Configure loggers levels
    let pseudo_config = pseudoconfig_mapper(&config.log_level);
    let logconfig = &config.log_handler;
    let mut logging_configurations: Vec<String> = DEFAULT_LOG_CONFIGURATION
        .iter()
        .map(|s| s.to_string())
        .collect();
    logging_configurations.extend(pseudo_config.iter().map(|s| s.to_string()));
    logging_configurations.extend(logconfig.iter().cloned());

    let mut root_level = loglevels::INFO;
    let mut logger_levels: Vec<(String, i32)> = Vec::new();
    for logconfig_item in &logging_configurations {
        // loggername, level = logconfig_item.strip().split(':')
        let item = logconfig_item.trim();
        let (loggername, level) = match item.split_once(':') {
            Some(parts) => parts,
            None => continue,
        };
        let levelno = python_level_number(level);
        if loggername.is_empty() {
            root_level = levelno;
        } else if levelno != loglevels::NOTSET {
            // setLevel(NOTSET) makes the logger inherit its parent's level
            logger_levels.push((loggername.to_string(), levelno));
        }
    }
    for logconfig_item in &logging_configurations {
        log::debug!("logger level set: \"{}\"", logconfig_item.trim());
    }

    // if log_db := tools.config['log_db']: add the PostgreSQLHandler
    let postgresql = config.log_db.clone().filter(|db| !db.is_empty()).map(|log_db| {
        // int(db_levels.get(tools.config['log_db_level'], tools.config['log_db_level']))
        let level = match config.log_db_level.as_str() {
            "debug" => loglevels::DEBUG,
            "info" => loglevels::INFO,
            "warning" => loglevels::WARNING,
            "error" => loglevels::ERROR,
            "critical" => loglevels::CRITICAL,
            // a numeric level; Python raises on anything else, the port
            // defaults to INFO
            other => other.parse::<i32>().unwrap_or(loglevels::INFO),
        };
        let mut handler = PostgreSQLHandler::new(&log_db);
        handler.set_level(level);
        handler
    });

    let logger = OdooLogger {
        root_level,
        logger_levels,
        file: Mutex::new(file),
        postgresql,
    };
    log::set_max_level(log::LevelFilter::Trace);
    log::set_boxed_logger(Box::new(logger)).is_ok()
}

// ---------------------------------------------------------------------------
// showwarning_with_traceback (the Python warnings machinery).
// ---------------------------------------------------------------------------

/// Warnings whose text is ignored (`netsvc.IGNORE`).
const IGNORE: [&str; 1] = ["Comparison between bytes and int"];

/// `netsvc.showwarning_with_traceback(message, category, filename, lineno)`:
/// the Python function filters the traceback frames and passes them to
/// `warnings.showwarning`. Rust has no warnings machinery (nothing replaces
/// `warnings.showwarning`), so the filtered frames are not ported and the
/// warning is emitted through the logging system instead.
pub fn showwarning_with_traceback(message: &str, category: &str, filename: &str, lineno: u32) {
    if category == "BytesWarning" && IGNORE.contains(&message) {
        return;
    }
    log::warn!("{filename}:{lineno}: {category}: {message}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pseudoconfig_mapper_values() {
        assert_eq!(pseudoconfig_mapper("debug"), &["odoo:DEBUG", "odoo.sql_db:INFO"]);
        assert_eq!(pseudoconfig_mapper("debug_sql"), &["odoo.sql_db:DEBUG"]);
        assert!(pseudoconfig_mapper("info").is_empty());
        assert_eq!(pseudoconfig_mapper("runbot"), &["odoo:RUNBOT"]);
        assert_eq!(pseudoconfig_mapper("warn"), &["odoo:WARNING"]);
        assert_eq!(pseudoconfig_mapper("error"), &["odoo:ERROR"]);
        assert_eq!(pseudoconfig_mapper("critical"), &["odoo:CRITICAL"]);
        // old level names without pseudoconfig
        assert!(pseudoconfig_mapper("debug_rpc").is_empty());
        assert!(pseudoconfig_mapper("notset").is_empty());
        assert!(pseudoconfig_mapper("test").is_empty());
        assert!(pseudoconfig_mapper("debug_rpc_answer").is_empty());
    }

    #[test]
    fn logrecord_defaults() {
        let r = LogRecord::new(loglevels::INFO, "INFO", "odoo.test", "hello");
        assert_eq!(r.dbname, "?");
        assert_eq!(r.message, "hello");
        assert_eq!(r.get_message(), "hello");
        assert_eq!(r.process_name, "MainProcess");
        assert!(r.thread_native > 0);
        assert!(r.created > 0.0);
        assert!(r.test.is_none());
    }

    #[test]
    fn showwarning_ignore() {
        // the BytesWarning in IGNORE is dropped
        showwarning_with_traceback("Comparison between bytes and int", "BytesWarning", "f.py", 1);
        // other warnings go through the log system
        showwarning_with_traceback("something", "DeprecationWarning", "f.py", 2);
    }

    #[test]
    fn effective_levels() {
        let logger = OdooLogger {
            root_level: loglevels::INFO,
            logger_levels: vec![
                ("odoo".to_string(), loglevels::DEBUG),
                ("odoo.sql_db".to_string(), loglevels::INFO),
                ("werkzeug".to_string(), loglevels::CRITICAL),
            ],
            file: Mutex::new(None),
            postgresql: None,
        };
        assert!(logger.enabled_level("odoo.orm", loglevels::DEBUG));
        assert!(logger.enabled_level("odoo.sql_db", loglevels::INFO));
        assert!(!logger.enabled_level("odoo.sql_db", loglevels::DEBUG));
        assert!(!logger.enabled_level("werkzeug", loglevels::INFO));
        assert!(logger.enabled_level("other.module", loglevels::INFO));
        assert!(!logger.enabled_level("other.module", loglevels::DEBUG));
    }

    #[test]
    fn python_level_numbers() {
        assert_eq!(python_level_number("DEBUG"), 10);
        assert_eq!(python_level_number("WARN"), 30);
        assert_eq!(python_level_number("CRITICAL"), 50);
        // logging.RUNBOT (25), registered by odoo/_monkeypatches/logging.py
        assert_eq!(python_level_number("RUNBOT"), loglevels::RUNBOT);
        assert_eq!(level_name(loglevels::RUNBOT), "INFO");
    }
}
