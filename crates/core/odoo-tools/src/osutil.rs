//! Port of `odoo/tools/osutil.py` (unit: tools-b).
//!
//! Some functions related to the os and os.path module. `zip_dir` needs a
//! ZIP *writer* (Python uses `zipfile.ZipFile` with `ZIP_DEFLATED`); there is
//! no zip-writing crate in the dependency list, so it is a `todo!()`.
//! `memory_info` needs process memory metrics (psutil in Python) — also
//! `todo!()`. `is_running_as_nt_service` keeps the non-Windows behaviour
//! (`False`) and is a `todo!()` on Windows (win32service).

use std::io::Write;
use std::path::Path;

use once_cell::sync::Lazy;
use regex::Regex;

// No `odoo` types are used in this module, so the `odoo::prelude::*` import
// other files start with is left out here (it would warn as unused).

/// `platform.system()`: `'Windows'`, `'Darwin'` or `'Linux'`.
pub fn system_name() -> &'static str {
    if cfg!(windows) {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "Darwin"
    } else {
        "Linux"
    }
}

/// The `WINDOWS_RESERVED` pattern (`^(:?CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])
/// (:?\..*)?$`, ignorecase) — copied verbatim from the Python source,
/// including the `(:?` groups (an optional colon, *not* a non-capturing one).
static WINDOWS_RESERVED: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(:?CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(:?\..*)?$").unwrap()
});

/// The `[^\w_.()\[\] -]+` pattern of problematic filename characters.
static FORBIDDEN_CHARS: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^\w_.()\[\] -]+").unwrap());

/// Strips or replaces possibly problematic or annoying characters out of
/// the input string, in order to make it a valid filename in most operating
/// systems (including dropping reserved Windows filenames).
///
/// If this results in an empty string, results in "Untitled".
///
/// Allows:
/// - any alphanumeric character (unicode)
/// - underscore (`_`) as that's innocuous
/// - dot (`.`) except in leading position to avoid creating dotfiles
/// - dash (`-`) except in leading position to avoid annoyance / confusion
///   with command options
/// - brackets (`[` and `]`), while they correspond to shell *character
///   class* they're a common way to mark / tag files especially on windows
/// - parenthesis ("(" and ")"), a more natural though less common version of
///   the former
/// - space (" ")
///
/// # Parameters
///
/// - `name`: file name to clean up
/// - `replacement`: replacement string to use for sequences of problematic
///   input, by default an empty string to remove them entirely; each
///   contiguous sequence of problems is replaced by a single replacement
pub fn clean_filename(name: &str, replacement: &str) -> String {
    if WINDOWS_RESERVED.is_match(name) {
        return "Untitled".to_string();
    }
    let cleaned = FORBIDDEN_CHARS.replace_all(name, replacement);
    let cleaned = cleaned.trim_start_matches(['.', '-']);
    if cleaned.is_empty() {
        "Untitled".to_string()
    } else {
        cleaned.to_string()
    }
}

/// `clean_filename(name)` with the default empty `replacement`.
pub fn clean_filename_default(name: &str) -> String {
    clean_filename(name, "")
}

/// Zip a directory tree into a stream (`zip_dir`).
///
/// # Parameters
///
/// - `path`: the directory to zip
/// - `stream`: the output stream
/// - `include_dir`: when false, the archive entries are relative to `path`
///   itself instead of its parent
/// - `fnct_sort`: comparison function providing flexibility of sorting files
///   inside the ZIP archive according to specific requirements (the Python
///   version takes a `key=` function for `sorted()`; the Rust port takes a
///   comparator)
///
/// The `.pyc`, `.pyo`, `.swp` and `.DS_Store` files are skipped, and so are
/// files that are not under the real path of `path` (symlinked out).
///
/// # Errors
///
/// Python raises on unreadable files; the Rust port is a `todo!()` until a
/// zip-writing crate is added.
pub fn zip_dir(
    path: &Path,
    stream: &mut dyn Write,
    include_dir: bool,
    fnct_sort: Option<&dyn Fn(&str, &str) -> std::cmp::Ordering>,
) {
    let _ = (path, stream, include_dir, fnct_sort);
    todo!(
        "TODO(port): osutil.py:66 uses zipfile.ZipFile(stream, 'w', ZIP_DEFLATED, \
         allowZip64=True); needs a zip-writing crate (e.g. `zip`) — not in the \
         dependency list"
    )
}

/// Return the relevant memory usage according to the OS in bytes
/// (`memory_info(process)`, where `process` is a psutil `Process` in Python;
/// the Rust port takes a `std::process::Child` until a process-metrics crate
/// is available).
///
/// MacOSX allocates very large vms to all processes so we only monitor the
/// rss usage.
pub fn memory_info(process: &std::process::Child) -> u64 {
    let _ = process;
    todo!(
        "TODO(port): osutil.py:83 reads psutil Process.memory_info().rss/vms; needs a \
         process-metrics crate (e.g. `sysinfo`) or windows-sys GetProcessMemoryInfo"
    )
}

/// Whether the current process was started as the Odoo Windows service. On
/// non-Windows platforms: `False` (the Python `os.name != 'nt'` branch).
pub fn is_running_as_nt_service() -> bool {
    if !cfg!(windows) {
        return false;
    }
    todo!(
        "TODO(port): osutil.py:99 uses win32service (OpenSCManager / SmartOpenService / \
         QueryServiceStatusEx); needs windows-sys (Win32_System_Services)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_filename() {
        // reserved windows names, with or without extension
        assert_eq!(clean_filename_default("CON"), "Untitled");
        assert_eq!(clean_filename_default("con.txt"), "Untitled");
        assert_eq!(clean_filename_default("COM1"), "Untitled");
        assert_eq!(clean_filename_default("LPT4"), "Untitled");
        assert_eq!(clean_filename_default("contents.txt"), "contents.txt");
        // :? group: an optional colon before the name also matches
        assert_eq!(clean_filename_default(":CON"), "Untitled");
        // regular names are kept
        assert_eq!(clean_filename_default("report_v2.pdf"), "report_v2.pdf");
        assert_eq!(clean_filename_default("a (copy) [final].txt"), "a (copy) [final].txt");
        // problematic characters removed, leading dots and dashes stripped
        assert_eq!(clean_filename_default("a/b\\c:*?\"<>|"), "abc");
        assert_eq!(clean_filename_default("..hidden"), "hidden");
        // lstrip('.-') stops at the first other character (the space stays)
        assert_eq!(clean_filename_default("-- dash.txt"), " dash.txt");
        assert_eq!(clean_filename_default("--dash.txt"), "dash.txt");
        // empty result
        assert_eq!(clean_filename_default("---"), "Untitled");
        assert_eq!(clean_filename_default("..."), "Untitled");
        // replacement — spaces are allowed characters, slashes are not
        assert_eq!(clean_filename("a/b\\c:d", "_"), "a_b_c_d");
        assert_eq!(clean_filename("a//b", "_"), "a_b"); // contiguous run -> one replacement
        assert_eq!(clean_filename("a b  c", "_"), "a b  c");
        assert_eq!(clean_filename("éèü", "_"), "éèü");
    }

    #[test]
    fn test_system_name() {
        let name = system_name();
        assert!(name == "Windows" || name == "Darwin" || name == "Linux");
    }
}
