//! Port of `odoo/tests/common.py` L2502-2534 (unit: tests-http):
//! `_find_executable`, the search of the Chrome browser binary.
//!
//! Python decorates the function with `functools.cache` (the result of a
//! successful lookup is cached; a failure is looked up again on the next
//! call). The port keeps the cache in a static.

use std::path::Path;
use std::sync::{LazyLock, Mutex};

use odoo::prelude::*;

use crate::case::skip_test;

/// The `functools.cache` of the Python: the found path, remembered across
/// calls (None until the first successful lookup).
static CACHE: LazyLock<Mutex<Option<String>>> = LazyLock::new(|| Mutex::new(None));

/// `_find_executable` (common.py:2502): the path of the Chrome binary, from
/// `ODOO_BROWSER_BIN` (used for testing specific Chrome builds) or the
/// per-OS default locations. Raises `unittest.SkipTest("Chrome executable
/// not found")` when nothing is found.
pub fn _find_executable() -> OdooResult<String> {
    if let Some(cached) = CACHE.lock().unwrap_or_else(|p| p.into_inner()).clone() {
        return Ok(cached);
    }
    // `browser_bin_path = os.environ.get('ODOO_BROWSER_BIN')`
    if let Ok(browser_bin_path) = std::env::var("ODOO_BROWSER_BIN") {
        if !browser_bin_path.is_empty() && Path::new(&browser_bin_path).exists() {
            *CACHE.lock().unwrap_or_else(|p| p.into_inner()) = Some(browser_bin_path.clone());
            return Ok(browser_bin_path);
        }
    }
    // `system = platform.system()`
    let mut found: Option<String> = None;
    if cfg!(target_os = "linux") {
        // `for bin_ in ['google-chrome', 'chromium', 'chromium-browser',
        //               'google-chrome-stable']: return find_in_path(bin_)`
        for bin_ in ["google-chrome", "chromium", "chromium-browser", "google-chrome-stable"] {
            if let Ok(path) = odoo_tools::misc::find_in_path(bin_) {
                found = Some(path.to_string_lossy().into_owned());
                break;
            }
        }
    } else if cfg!(target_os = "macos") {
        // the fixed application paths of Darwin
        for bin_ in [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ] {
            if Path::new(bin_).exists() {
                found = Some(bin_.to_string());
                break;
            }
        }
    } else if cfg!(windows) {
        // the `%ProgramFiles%`-style candidates of Windows
        for bin_ in [
            "%ProgramFiles%\\Google\\Chrome\\Application\\chrome.exe",
            "%ProgramFiles(x86)%\\Google\\Chrome\\Application\\chrome.exe",
            "%LocalAppData%\\Google\\Chrome\\Application\\chrome.exe",
        ] {
            // `bin_ = os.path.expandvars(bin_)`
            let expanded = expandvars(bin_);
            if Path::new(&expanded).exists() {
                found = Some(expanded);
                break;
            }
        }
    }

    let Some(found) = found else {
        return Err(skip_test("Chrome executable not found"));
    };
    *CACHE.lock().unwrap_or_else(|p| p.into_inner()) = Some(found.clone());
    Ok(found)
}

/// `os.path.expandvars(bin_)`: the `%VAR%` forms of Windows (the only shapes
/// the Python uses here). An unknown variable expands to nothing, an
/// unpaired `%` is kept.
fn expandvars(path: &str) -> String {
    let mut expanded = path.to_string();
    while let Some(start) = expanded.find('%') {
        let Some(end_rel) = expanded[start + 1..].find('%') else { break };
        let end = start + 1 + end_rel;
        let name = &expanded[start + 1..end];
        let value = std::env::var(name).unwrap_or_default();
        expanded = format!("{}{}{}", &expanded[..start], value, &expanded[end + 1..]);
    }
    expanded
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common_http::encoding;

    /// An env-var guard restoring the previous value (this module's tests
    /// are the only readers of `ODOO_BROWSER_BIN`).
    struct EnvGuard {
        previous: Option<std::ffi::OsString>,
    }

    impl EnvGuard {
        fn set(value: &str) -> EnvGuard {
            let previous = std::env::var_os("ODOO_BROWSER_BIN");
            std::env::set_var("ODOO_BROWSER_BIN", value);
            EnvGuard { previous }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            match &self.previous {
                Some(previous) => std::env::set_var("ODOO_BROWSER_BIN", previous),
                None => std::env::remove_var("ODOO_BROWSER_BIN"),
            }
        }
    }

    /// Reset the cache before/after every test of this module (the tests run
    /// in one process; the Python's `@cache` is the same global).
    fn reset_cache() {
        *CACHE.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    #[test]
    fn test_uses_odoo_browser_bin() {
        reset_cache();
        let binary = std::env::temp_dir().join(format!("chrome_{}", encoding::uuid4_str()));
        std::fs::write(&binary, b"MZ").unwrap();
        let _guard = EnvGuard::set(&binary.display().to_string());
        let found = _find_executable().unwrap();
        assert_eq!(found, binary.display().to_string());
        // the result is cached: the file can disappear, the cache answers
        let _ = std::fs::remove_file(&binary);
        assert_eq!(_find_executable().unwrap(), found);
        reset_cache();
    }

    #[test]
    fn test_ignores_a_missing_odoo_browser_bin() {
        reset_cache();
        let _guard = EnvGuard::set(&format!(
            "{}\\no-such-chrome-{}",
            std::env::temp_dir().display(),
            encoding::uuid4_str()
        ));
        // the env var points nowhere: the system search runs; on a machine
        // with Chrome installed it answers, otherwise the test is skipped —
        // both are the Python behaviour
        match _find_executable() {
            Ok(path) => assert!(!path.is_empty()),
            Err(error) => assert!(crate::case::is_skip_test(&error), "{error}"),
        }
        reset_cache();
    }

    #[test]
    fn test_expandvars_forms() {
        // the `%VAR%` shapes the Windows branch uses
        std::env::set_var("OPR_TEST_PROGRAM", "C:\\Tools");
        assert_eq!(expandvars("%OPR_TEST_PROGRAM%\\chrome.exe"), "C:\\Tools\\chrome.exe");
        assert_eq!(
            expandvars("a%OPR_TEST_PROGRAM%b%OPR_TEST_PROGRAM%"),
            "aC:\\ToolsbC:\\Tools"
        );
        // an unknown variable expands to nothing
        assert_eq!(expandvars("%OPR_TEST_NOPE%\\x"), "\\x");
        // an unpaired % is kept as-is
        assert_eq!(expandvars("50% off"), "50% off");
        std::env::remove_var("OPR_TEST_PROGRAM");
    }
}
