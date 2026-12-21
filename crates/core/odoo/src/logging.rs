//! Port of `odoo/logging.py` and `odoo/netsvc.py`: logging setup.
//!
//! Messages are emitted with the standard `log` macros (`info!`, `warn!`, ...);
//! the logger name is the Rust module path, the equivalent of Python's
//! `logging.getLogger(__name__)`. The format is Odoo's:
//!
//! ```text
//! 2026-12-21 00:00:00,123 1234 INFO dbname odoo.modules.loading: message
//! ```

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::Mutex;

use chrono::Local;

use crate::config;
use crate::loglevels;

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

fn current_dbname() -> Option<String> {
    if let Ok(name) = DBNAME.try_with(|n| n.clone()) {
        return Some(name);
    }
    DBNAME_THREAD.with(|slot| slot.borrow().clone())
}

/// The logger installed by [`init_logger`].
struct OdooLogger {
    level: log::LevelFilter,
    file: Mutex<Option<std::fs::File>>,
}

impl log::Log for OdooLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= self.level
    }

    fn log(&self, record: &log::Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let line = format!(
            "{} {} {} {} {}: {}\n",
            Local::now().format("%Y-%m-%d %H:%M:%S%.3f"),
            std::process::id(),
            record.level(),
            current_dbname().unwrap_or_default(),
            record.target(),
            record.args()
        );
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(line.as_bytes());
        if let Ok(mut file) = self.file.lock() {
            if let Some(f) = file.as_mut() {
                let _ = f.write_all(line.as_bytes());
            }
        }
    }

    fn flush(&self) {}
}

/// `odoo.netsvc.init_logger()`: install the logger from the configuration.
/// Returns false when a logger was already installed.
pub fn init_logger() -> bool {
    let config = config::config();
    let level = loglevels::level_number(&config.log_level)
        .or_else(|| config.log_level.parse::<i32>().ok())
        .unwrap_or(loglevels::INFO);
    let file = match &config.logfile {
        Some(path) if !path.is_empty() => OpenOptions::new().create(true).append(true).open(path).ok(),
        _ => None,
    };
    log::set_boxed_logger(Box::new(OdooLogger { level: loglevels::to_level_filter(level), file: Mutex::new(file) })).is_ok()
}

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
