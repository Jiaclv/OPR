//! Port of `odoo/loglevels.py`: the log level names used by `--log-level`.

pub const LOG_NOTSET: &str = "notset";
pub const LOG_DEBUG: &str = "debug";
pub const LOG_INFO: &str = "info";
pub const LOG_WARNING: &str = "warn";
pub const LOG_ERROR: &str = "error";
pub const LOG_CRITICAL: &str = "critical";

/// Numeric levels, as in Python's `logging` module.
pub const CRITICAL: i32 = 50;
pub const ERROR: i32 = 40;
pub const WARNING: i32 = 30;
/// `logging.RUNBOT` (25): the level registered by
/// `odoo/_monkeypatches/logging.py`, between INFO and WARNING, displayed as
/// INFO (`logging._levelToName[RUNBOT] = "INFO"`).
pub const RUNBOT: i32 = 25;
pub const INFO: i32 = 20;
pub const DEBUG: i32 = 10;
pub const NOTSET: i32 = 0;

/// The numeric level for a `--log-level` name (`loglevels.LOG_*`), or `None`.
pub fn level_number(name: &str) -> Option<i32> {
    match name.trim().to_ascii_lowercase().as_str() {
        LOG_NOTSET | "" => Some(NOTSET),
        LOG_DEBUG => Some(DEBUG),
        "info" => Some(INFO),
        LOG_WARNING | "warning" => Some(WARNING),
        LOG_ERROR => Some(ERROR),
        LOG_CRITICAL => Some(CRITICAL),
        "rpc" | "warnrpc" => Some(WARNING),
        _ => None,
    }
}

/// The canonical `--log-level` name for a numeric level.
pub fn level_name(level: i32) -> &'static str {
    match level {
        i32::MIN..=0 => LOG_NOTSET,
        1..=10 => LOG_DEBUG,
        11..=20 => LOG_INFO,
        21..=30 => LOG_WARNING,
        31..=40 => LOG_ERROR,
        _ => LOG_CRITICAL,
    }
}

/// Translate a value into a `log::LevelFilter`.
pub fn to_level_filter(level: i32) -> log::LevelFilter {
    match level {
        i32::MIN..=0 => log::LevelFilter::Off,
        1..=10 => log::LevelFilter::Debug,
        11..=20 => log::LevelFilter::Info,
        21..=30 => log::LevelFilter::Warn,
        31..=40 => log::LevelFilter::Error,
        _ => log::LevelFilter::Error,
    }
}
