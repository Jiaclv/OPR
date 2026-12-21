//! Port of `odoo/tools/which.py` (unit: tools-b).
//!
//! `which` / `which_files` — locate a command, adapted from Brian Curtin's
//! `shutil.which` patch. Uses `PATHEXT` on Windows and searches the current
//! directory before `PATH` there.
//!
//! Deviations: the Python functions accept a string *or an iterable* for
//! `path`/`pathext` — the Rust port takes `&str` (iterables are joined with
//! the path separator by the caller). `defpath`/`defpathext` are computed
//! lazily instead of at import time (same visible behaviour: the environment
//! is read once).

use std::env;
use std::path::{Path, PathBuf};

use once_cell::sync::Lazy;

use odoo::prelude::*;

/// `os.F_OK` / `os.X_OK` / `os.W_OK` / `os.R_OK`.
pub const F_OK: u32 = 0;
pub const X_OK: u32 = 1;
pub const W_OK: u32 = 2;
pub const R_OK: u32 = 4;

/// `errno.ENOENT`.
pub const ENOENT: i32 = 2;

/// `sys.platform.startswith('win')`.
pub const WINDOWS: bool = cfg!(windows);

/// The path separator of the `PATH` variable (`os.pathsep`).
pub(crate) const PATHSEP: char = if cfg!(windows) { ';' } else { ':' };

/// `os.defpath`.
pub(crate) const OS_DEFPATH: &str = if cfg!(windows) { r".;C:\bin" } else { "/bin:/usr/bin" };

/// `defpath`: the `PATH` environment variable split, `os.defpath` as
/// fallback. On Windows the current directory is inserted first and
/// duplicates are removed (case-insensitively).
pub static DEFPATH: Lazy<Vec<String>> = Lazy::new(|| {
    let raw = env::var("PATH").unwrap_or_else(|_| OS_DEFPATH.to_string());
    let mut defpath: Vec<String> = raw.split(PATHSEP).map(str::to_string).collect();
    if WINDOWS {
        defpath.insert(0, ".".to_string());
        // given the quite usual mess in PATH on Windows, let's remove duplicates
        let mut seen = std::collections::HashSet::new();
        defpath.retain(|dir| seen.insert(dir.to_lowercase()));
    }
    defpath
});

/// `defpathext`: `""` plus the `PATHEXT` variable (lowercased), or the
/// Windows XP/Vista defaults; only `""` on the other platforms.
pub static DEFPATHEXT: Lazy<Vec<String>> = Lazy::new(|| {
    if WINDOWS {
        let raw = env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC".to_string())
            .to_lowercase();
        let mut pathext = vec![String::new()];
        pathext.extend(raw.split(PATHSEP).map(str::to_string));
        pathext
    } else {
        vec![String::new()]
    }
});

/// `os.path.split`: split at the last `/` or `\` separator.
fn _split(file: &str) -> (&str, &str) {
    match file.rfind(|c| c == '/' || c == '\\') {
        Some(i) => (&file[..i], &file[i + 1..]),
        None => ("", file),
    }
}

/// `os.access(path, mode)`. On Unix the permission bits are checked (an
/// approximation: any class granting the mode counts, without uid
/// resolution); on Windows `os.access` reduces to existence, which the caller
/// already checked.
fn _access(path: &Path, mode: u32) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Ok(metadata) = std::fs::metadata(path) else {
            return false;
        };
        let bits = metadata.permissions().mode();
        let mut mask = 0;
        if mode & R_OK != 0 {
            mask |= 0o444;
        }
        if mode & W_OK != 0 {
            mask |= 0o222;
        }
        if mode & X_OK != 0 {
            mask |= 0o111;
        }
        mask == 0 || bits & mask == mask
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        true
    }
}

/// `os.path.exists`.
fn _exists(path: &Path) -> bool {
    path.exists()
}

/// Locate a file in a path supplied as a part of the file name, or the user's
/// path, or a supplied path (`which_files`). The returned iterator yields
/// full paths (not necessarily absolute ones) in which the given file name
/// matches an existing file in a directory on the path.
///
/// # Parameters
///
/// - `file`: the file (or command) name to locate
/// - `mode`: `F_OK | X_OK` by default in Python — an existing executable
///   file. Pass `F_OK` for a plain existing file.
/// - `path`: the directories to search, path-separator separated; `None` for
///   [`DEFPATH`]. A `file` name that contains a directory part is only looked
///   up there.
/// - `pathext`: the extensions to append (used on Windows), path-separator
///   separated; `None` for [`DEFPATHEXT`]. The command is always searched
///   without extension first.
pub fn which_files<'a>(
    file: &'a str,
    mode: u32,
    path: Option<&'a str>,
    pathext: Option<&'a str>,
) -> impl Iterator<Item = String> + 'a {
    let (filepath, file) = _split(file);

    let path: Vec<String> = if !filepath.is_empty() {
        vec![filepath.to_string()]
    } else if let Some(path) = path {
        path.split(PATHSEP).map(str::to_string).collect()
    } else {
        DEFPATH.clone()
    };

    let mut pathext: Vec<String> = match pathext {
        Some(pathext) => pathext.split(PATHSEP).map(str::to_string).collect(),
        None => DEFPATHEXT.clone(),
    };
    // always check command without extension, even for custom pathext
    if !pathext.iter().any(|ext| ext.is_empty()) {
        pathext.insert(0, String::new());
    }

    path.into_iter()
        .flat_map(move |dir| {
            let basepath: PathBuf = Path::new(&dir).join(file);
            let base_str = basepath.display().to_string();
            pathext
                .iter()
                .map(move |ext| format!("{base_str}{ext}"))
                .collect::<Vec<_>>()
        })
        .filter(move |fullpath| {
            let fullpath = Path::new(fullpath);
            _exists(fullpath) && _access(fullpath, mode)
        })
}

/// Locate a file in a path supplied as a part of the file name, or the user's
/// path, or a supplied path (`which`): the first match of [`which_files`].
///
/// # Errors
///
/// Python raises `IOError(errno.ENOENT, 'command not found'|'file not
/// found', file)`; the Rust port returns an internal `OdooError`.
pub fn which(file: &str, mode: u32, path: Option<&str>, pathext: Option<&str>) -> OdooResult<String> {
    match which_files(file, mode, path, pathext).next() {
        Some(path) => Ok(path),
        None => Err(OdooError::internal(format!(
            "[Errno {ENOENT}] {} not found: '{file}'",
            if mode & X_OK != 0 { "command" } else { "file" }
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nonexisting_path() -> String {
        if WINDOWS {
            "<nonexistent>".to_string()
        } else {
            "/nonexistent_path_for_which_tests".to_string()
        }
    }

    #[cfg(windows)]
    #[test]
    fn test_which_cmd() {
        let cmd = env::var("COMSPEC").expect("COMSPEC not set");
        // which('cmd') finds %COMSPEC%
        assert_eq!(which("cmd", X_OK, None, None).unwrap(), cmd);
        // which('cmd.exe') too
        assert_eq!(which("cmd.exe", X_OK, None, None).unwrap(), cmd);
        // explicit path: the directory of cmd
        let dir = Path::new(&cmd).parent().unwrap().display().to_string();
        assert_eq!(which("cmd", X_OK, Some(&dir), None).unwrap(), cmd);
        // custom pathext still finds it
        assert_eq!(which("cmd", X_OK, None, Some(".exe")).unwrap(), cmd);
        // full path with its extension
        assert_eq!(which(&cmd, X_OK, None, None).unwrap(), cmd);
        // full path even with a bogus path / pathext
        assert_eq!(which(&cmd, X_OK, Some("<nonexistent>"), None).unwrap(), cmd);
        assert_eq!(which(&cmd, X_OK, None, Some("<nonexistent>")).unwrap(), cmd);
        // without the extension
        assert_eq!(which(&cmd[..cmd.len() - 4], X_OK, None, None).unwrap(), cmd);
        assert_eq!(
            which(&cmd[..cmd.len() - 4], X_OK, Some("<nonexistent>"), None).unwrap(),
            cmd
        );

        // error cases
        assert!(which("cmd", X_OK, Some("<nonexistent>"), None).is_err());
        assert!(which("cmd", X_OK, None, Some("<nonexistent>")).is_err());
        assert!(which("<nonexistent>/cmd", X_OK, None, None).is_err());
        assert!(which(&cmd[..cmd.len() - 4], X_OK, None, Some("<nonexistent>")).is_err());
    }

    #[test]
    fn test_which_explicit_path() {
        // portable test: a file in an explicitly given directory
        let dir = tempfile::tempdir().unwrap();
        let probe_path = dir.path().join("probe");
        std::fs::write(&probe_path, b"").unwrap();
        let dir_str = dir.path().display().to_string();
        // F_OK only: the file exists but is not executable
        let found = which("probe", F_OK, Some(&dir_str), None).unwrap();
        assert!(found.ends_with("probe"));
        // a file in a subdirectory named in the argument itself
        let subdir = dir.path().join("sub");
        std::fs::create_dir(&subdir).unwrap();
        std::fs::write(subdir.join("probe"), b"").unwrap();
        let with_dir = which(&subdir.join("probe").display().to_string(), F_OK, None, None).unwrap();
        assert!(with_dir.ends_with("probe"));
    }

    #[test]
    fn test_which_not_found() {
        let err = which("no_such_command_xyz", F_OK, Some(&nonexisting_path()), None).unwrap_err();
        assert!(err.to_string().contains("not found"), "got {err}");
        // existing file without the executable bit on unix
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("probe"), b"").unwrap();
        let dir_str = dir.path().display().to_string();
        let result: Vec<String> = which_files("probe", X_OK, Some(&dir_str), None).collect();
        if cfg!(unix) {
            assert!(result.is_empty(), "file without +x must not match X_OK");
        } else {
            // os.access on Windows only checks existence
            assert_eq!(result.len(), 1);
        }
    }

    #[test]
    fn test_defpathext_has_empty_first() {
        assert_eq!(DEFPATHEXT.first().map(String::as_str), Some(""));
    }
}
