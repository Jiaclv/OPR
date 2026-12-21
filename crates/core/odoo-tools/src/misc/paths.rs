//! Port of the file-path / subprocess part of `odoo/tools/misc.py`:
//! `Sentinel`, `real_time`, `find_in_path`, `find_pg_tool`, `exec_pg_environ`,
//! `file_path`, `file_open`, `file_open_temporary_directory`.
//!
//! Deviations:
//! - `file_path(file_path, filter_ext, env, *, check_exists)` takes the
//!   transaction's temporary directories as an explicit `temporary_paths`
//!   argument instead of the ORM `env` (`env.transaction._Transaction__file_open_tmp_paths`);
//!   the loaded-module `sys.modules` shortcut searches all addons paths.
//! - `file_open` returns a `std::fs::File` (bytes); text modes of the Python
//!   version force UTF-8 — Rust callers decode with `read_to_string` or an
//!   explicit `BufReader`, and pass a binary mode when the content is not UTF-8.
//! - `config.root_path` is read from the option of the same name
//!   (`config.get("root_path")`, not modelled in the base `Config`), defaulting
//!   to the current directory.
//! - `SKIPPED_ELEMENT_TYPES` and the lxml default-parser configuration are
//!   lxml-specific and dropped (the Rust XML handling uses its own parser).
//!
//! `find_in_path` / `find_pg_tool` use `crate::which` (tools/which.py).

use std::path::{Path, PathBuf};

use indexmap::IndexMap;

use odoo::prelude::*;

/// Class for typing parameters with a sentinel as a default
/// (`Sentinel.SENTINEL`). In Rust, `Option<T>::None` usually plays this role;
/// the type exists for correspondence with Python signatures that take
/// `SENTINEL` as their default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Sentinel {
    Sentinel,
}

/// `SENTINEL = Sentinel.SENTINEL`
pub const SENTINEL: Sentinel = Sentinel::Sentinel;

/// `real_time = time.time.__call__`: real wall-clock seconds since the epoch,
/// usable to measure query times without a patchable clock (freezegun in
/// Python; no equivalent patching in Rust, but the function is kept for
/// correspondence).
pub fn real_time() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

// ----------------------------------------------------------
// Subprocesses
// ----------------------------------------------------------

/// `find_in_path(name)`: search `name` in the PATH and the `bin_path` config
/// option. Python raises `IOError(errno.ENOENT)` when the command is not
/// found; the Rust port returns an internal `OdooError`.
pub fn find_in_path(name: &str) -> OdooResult<PathBuf> {
    // Python: os.environ.get('PATH', os.defpath).split(os.pathsep) — read at
    // call time (`which::DEFPATH` is the import-time snapshot and also gets
    // the current-directory insertion on Windows, which `find_in_path` does
    // not apply).
    let mut path = std::env::var("PATH").unwrap_or_else(|_| crate::which::OS_DEFPATH.to_string());
    // Python: path.append(config['bin_path']) then os.pathsep.join(path)
    let bin_path = odoo::config::config().get("bin_path");
    if bin_path.is_truthy() && bin_path.as_str() != Some("None") {
        path.push(crate::which::PATHSEP);
        path.push_str(bin_path.as_str().unwrap_or_default());
    }
    crate::which::which(name, crate::which::F_OK | crate::which::X_OK, Some(&path), None)
        .map(PathBuf::from)
}

/// `find_pg_tool(name)`: search a PostgreSQL tool (`psql`, `pg_dump`, ...)
/// in the `pg_path` config option, falling back to the PATH. Raises
/// `Exception('Command `%s` not found.')` when missing (the `OSError` of
/// `which` is caught and re-raised as a plain `Exception`).
pub fn find_pg_tool(name: &str) -> OdooResult<PathBuf> {
    let pg_path = odoo::config::config().get("pg_path");
    let path = if pg_path.is_truthy() && pg_path.as_str() != Some("None") {
        pg_path.as_str()
    } else {
        None
    };
    crate::which::which(name, crate::which::F_OK | crate::which::X_OK, path, None)
        .map(PathBuf::from)
        .map_err(|_| OdooError::internal(format!("Command `{name}` not found.")))
}

/// Force the database PostgreSQL environment variables to the database
/// configuration of Odoo.
///
/// Note: On systems where pg_restore/pg_dump require an explicit password
/// (i.e. on Windows where TCP sockets are used), it is necessary to pass the
/// postgres user password in the PGPASSWORD environment variable or in a
/// special .pgpass file.
///
/// See also https://www.postgresql.org/docs/current/libpq-envars.html
///
/// Returns the full environment (`os.environ.copy()` with the overrides).
pub fn exec_pg_environ() -> IndexMap<String, String> {
    let config = odoo::config::config();
    let mut env: IndexMap<String, String> = std::env::vars().collect();
    if config.db_host.as_deref().map_or(false, |v| !v.is_empty()) {
        env.insert("PGHOST".to_string(), config.db_host.clone().unwrap());
    }
    if let Some(db_port) = config.db_port {
        if db_port != 0 {
            env.insert("PGPORT".to_string(), db_port.to_string());
        }
    }
    if config.db_user.as_deref().map_or(false, |v| !v.is_empty()) {
        env.insert("PGUSER".to_string(), config.db_user.clone().unwrap());
    }
    if config.db_password.as_deref().map_or(false, |v| !v.is_empty()) {
        env.insert("PGPASSWORD".to_string(), config.db_password.clone().unwrap());
    }
    if !config.db_app_name.is_empty() {
        let app_name = config
            .db_app_name
            .replace("{pid}", &format!("env{}", std::process::id()))
            .chars()
            .take(63)
            .collect::<String>();
        env.insert("PGAPPNAME".to_string(), app_name);
    }
    if !config.db_sslmode.is_empty() {
        env.insert("PGSSLMODE".to_string(), config.db_sslmode.clone());
    }
    env
}

// ----------------------------------------------------------
// File paths
// ----------------------------------------------------------

/// `os.path.normpath`: lexical normalisation (`.` dropped, `..` resolved,
/// separators normalized, no filesystem access).
pub(crate) fn normpath(input: &str) -> String {
    let p = Path::new(input);
    let is_abs = p.is_absolute();
    // Windows prefix such as `C:`
    let mut prefix = String::new();
    let mut parts: Vec<String> = Vec::new();
    for comp in p.components() {
        match comp {
            std::path::Component::Prefix(c) => prefix.push_str(&c.as_os_str().to_string_lossy()),
            std::path::Component::RootDir => {}
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !parts.is_empty() && parts.last().map(|last| last != "..").unwrap_or(false) {
                    parts.pop();
                } else if !is_abs {
                    parts.push("..".to_string());
                }
            }
            std::path::Component::Normal(s) => parts.push(s.to_string_lossy().to_string()),
        }
    }
    let sep = std::path::MAIN_SEPARATOR.to_string();
    let joined = parts.join(&sep);
    if is_abs || !prefix.is_empty() {
        format!("{prefix}{sep}{joined}")
    } else {
        joined
    }
}

/// `os.path.normcase`: on Windows, lowercase the path (separators are
/// normalized by [`normpath`] as well); identity elsewhere.
fn normcase(input: &str) -> String {
    let normalized = normpath(input);
    if cfg!(windows) {
        normalized.to_lowercase()
    } else {
        normalized
    }
}

/// `os.path.abspath`.
fn abspath(input: &str) -> String {
    if Path::new(input).is_absolute() {
        normpath(input)
    } else {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        normpath(&format!("{}{}{}", cwd.to_string_lossy(), std::path::MAIN_SEPARATOR, input))
    }
}

/// Verify that a file exists under a known `addons_path` directory and return
/// its full path.
///
/// ```text
/// file_path("hr", &[], &[], true);
/// file_path("hr/static/description/icon.png", &[], &[], true);
/// file_path("hr/static/description/icon.png", &[".png", ".jpg"], &[], true);
/// ```
///
/// * `file_path`: absolute file path, or relative path within any
///   `addons_path` directory.
/// * `filter_ext`: optional list of supported extensions (lowercase, with
///   leading dot).
/// * `temporary_paths`: the directories registered by
///   [`file_open_temporary_directory`] for the current transaction (the
///   `env` argument of the Python version).
/// * `check_exists`: check that the file exists (default: true).
///
/// Returns the absolute path to the file. Errors:
/// `ValueError` (unsupported extension) and `FileNotFoundError` (not found
/// under the known `addons_path` directories) become `OdooError`.
pub fn file_path(
    file_path: &str,
    filter_ext: &[&str],
    temporary_paths: &[&Path],
    check_exists: bool,
) -> OdooResult<PathBuf> {
    let config = odoo::config::config();
    let is_abs = Path::new(file_path).is_absolute();
    let mut normalized_path = normcase(file_path);

    if !filter_ext.is_empty() && !filter_ext.iter().any(|ext| normalized_path.ends_with(&ext.to_lowercase())) {
        return Err(OdooError::internal(format!("Unsupported file: {file_path}")));
    }

    // ignore leading 'addons/' if present, it's the final component of
    // root_path, but may sometimes be included in relative paths
    let addons_prefix = format!("addons{}", std::path::MAIN_SEPARATOR);
    if let Some(stripped) = normalized_path.strip_prefix(&addons_prefix) {
        normalized_path = stripped.to_string();
    }

    // Python: if the path is relative and represents a loaded module, accept
    // only the `__path__` of that module (a `sys.modules` lookup). Rust has no
    // module registry, so relative paths are searched in all accepted paths.
    let root_path = match config.get("root_path").as_str() {
        Some(s) if !s.is_empty() => s.to_string(),
        _ => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).to_string_lossy().to_string(),
    };
    let mut addons_paths: Vec<String> = config.addons_path.iter().map(|dir| normcase(dir)).collect();
    addons_paths.push(normcase(&abspath(&root_path)));
    addons_paths.extend(temporary_paths.iter().map(|p| normcase(&p.to_string_lossy())));

    for addons_dir in &addons_paths {
        // final path sep required to avoid partial match
        let parent_path = format!("{}{}", normcase(addons_dir), std::path::MAIN_SEPARATOR);
        let fpath = if is_abs {
            normalized_path.clone()
        } else {
            normpath(&format!("{parent_path}{normalized_path}"))
        };
        if fpath.starts_with(&parent_path)
            && (
                // we check existence when asked or we have multiple paths to
                // check (there is one possibility for absolute paths)
                (!check_exists && (is_abs || addons_paths.len() == 1))
                || Path::new(&fpath).exists()
            )
        {
            return Ok(PathBuf::from(fpath));
        }
    }
    Err(OdooError::internal(format!("File not found: {file_path}")))
}

/// Open a file from within the addons_path directories, as an absolute or
/// relative path.
///
/// ```text
/// file_open("hr/static/description/icon.png", "rb", &[".png", ".jpg"], &[]);
/// ```
///
/// * `name`: absolute or relative path to a file located inside an addon.
/// * `mode`: file open mode, as for Python `open()` (`r`, `rb`, `w`, `wb`,
///   `x`, `a`, ...). Text modes return the raw bytes; Python forces UTF-8 for
///   them — Rust callers decode explicitly (e.g. `String::from_utf8`).
/// * `filter_ext`: optional list of supported extensions (lowercase, with
///   leading dot).
/// * `temporary_paths`: see [`file_path`].
///
/// Returns the file object (`std::fs::File`); wrap it in a `BufReader` /
/// `BufWriter` as needed. Errors: `FileNotFoundError` (not found under the
/// known `addons_path` directories, or creating a file outside an existing
/// file in write modes) and `ValueError` (unsupported extension) become
/// `OdooError`.
pub fn file_open(name: &str, mode: &str, filter_ext: &[&str], temporary_paths: &[&Path]) -> OdooResult<std::fs::File> {
    let path = file_path(name, filter_ext, temporary_paths, false)?;
    let wants_write = mode.contains(['w', 'x', 'a']);
    if wants_write && !Path::new(&path).is_file() {
        // Don't let create new files
        return Err(OdooError::internal(format!("Not a file: {}", path.display())));
    }
    let mut options = std::fs::OpenOptions::new();
    options.read(mode.contains('r'));
    options.write(wants_write);
    options.append(mode.contains('a'));
    options.truncate(mode.contains('w') && !mode.contains('x'));
    options.create_new(mode.contains('x'));
    options.create(wants_write && !mode.contains('x'));
    options.open(&path).map_err(|e| OdooError::internal(format!("cannot open {}: {e}", path.display())))
}

/// Create and return a temporary directory to be used by [`file_open`].
///
/// `file_open` will be allowed to open files within the temporary directory
/// only for environments of the same transaction than `env` — in Rust, the
/// caller passes `dir.path()` into `file_path` / `file_open` for the duration
/// of the closure (the transaction bookkeeping of
/// `env.transaction._Transaction__file_open_tmp_paths` belongs to the ORM
/// unit). The directory is removed when the closure returns, like Python's
/// `TemporaryDirectory`.
///
/// Examples::
///
/// ```text
/// >>> with odoo.tools.file_open_temporary_directory(self.env) as module_dir:
/// ...    with zipfile.ZipFile('foo.zip', 'r') as z:
/// ...        z.extract('foo/__manifest__.py', module_dir)
/// ...    with odoo.tools.file_open('foo/__manifest__.py', env=self.env) as f:
/// ...        manifest = f.read()
/// ```
pub fn file_open_temporary_directory<R>(body: impl FnOnce(&Path) -> OdooResult<R>) -> OdooResult<R> {
    let module_dir = tempfile::TempDir::new()
        .map_err(|e| OdooError::internal(format!("cannot create temporary directory: {e}")))?;
    body(module_dir.path())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // the global `odoo::config` is shared by every test of the process:
    // serialize the tests that mutate it
    static CONFIG_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn test_normpath() {
        let sep = std::path::MAIN_SEPARATOR;
        let s = format!("a{sep}b{sep}c");
        assert_eq!(normpath(&format!("a{sep}.{sep}b{sep}..{sep}b{sep}c")), s);
        assert_eq!(normpath(".."), "..");
        assert_eq!(normpath("../a"), format!("..{sep}a"));
        if cfg!(windows) {
            assert_eq!(normpath("C:/x/./y"), format!("C:{sep}x{sep}y"));
            assert_eq!(normpath("C:\\x\\y"), format!("C:{sep}x{sep}y"));
        } else {
            assert_eq!(normpath("/x/./y"), format!("{sep}x{sep}y"));
        }
    }

    #[test]
    fn test_real_time() {
        assert!(real_time() > 1_500_000_000.0);
    }

    #[test]
    fn test_sentinel() {
        assert_eq!(SENTINEL, Sentinel::Sentinel);
    }

    #[test]
    fn test_exec_pg_environ() {
        let _guard = CONFIG_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        odoo::config::update_config(|c| {
            c.db_host = Some("localhost".to_string());
            c.db_port = Some(5432);
            c.db_user = Some("odoo".to_string());
            c.db_password = Some("pw".to_string());
            c.db_app_name = "odoo-{pid}".to_string();
            c.db_sslmode = "prefer".to_string();
        });
        let env = exec_pg_environ();
        assert_eq!(env.get("PGHOST").map(String::as_str), Some("localhost"));
        assert_eq!(env.get("PGPORT").map(String::as_str), Some("5432"));
        assert_eq!(env.get("PGUSER").map(String::as_str), Some("odoo"));
        assert_eq!(env.get("PGPASSWORD").map(String::as_str), Some("pw"));
        assert_eq!(env.get("PGSSLMODE").map(String::as_str), Some("prefer"));
        let app = env.get("PGAPPNAME").unwrap();
        assert!(app.starts_with("odoo-env") && app.len() <= 63);
        // port 0 is falsy like Python
        odoo::config::update_config(|c| c.db_port = Some(0));
        assert!(!exec_pg_environ().contains_key("PGPORT"));
        odoo::config::update_config(|c| {
            c.db_host = None;
            c.db_port = None;
            c.db_user = None;
            c.db_password = None;
            c.db_app_name = String::new();
        });
    }

    #[test]
    fn test_find_pg_tool() {
        let _guard = CONFIG_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        // missing command -> Exception('Command `%s` not found.')
        let err = find_pg_tool("no_such_pg_tool_xyz").unwrap_err();
        assert!(
            err.to_string().contains("Command `no_such_pg_tool_xyz` not found."),
            "got {err}"
        );
        // found in the `pg_path` config option
        let tmp = tempfile::TempDir::new().unwrap();
        let tool = tmp.path().join("psql");
        std::fs::write(&tool, b"").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        odoo::config::update_config(|c| c.pg_path = Some(tmp.path().to_string_lossy().to_string()));
        let found = find_pg_tool("psql").unwrap();
        assert!(found.to_string_lossy().ends_with("psql"), "got {found:?}");
        // the 'None' sentinel is treated as unset, like Python
        odoo::config::update_config(|c| c.pg_path = Some("None".to_string()));
        assert!(find_pg_tool("psql").is_err());
        odoo::config::update_config(|c| c.pg_path = None);
    }

    #[test]
    fn test_find_in_path() {
        let _guard = CONFIG_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        // missing command -> the IOError of `which`
        assert!(find_in_path("no_such_command_xyz").is_err());
        // the `bin_path` config option is searched after the PATH
        let tmp = tempfile::TempDir::new().unwrap();
        let tool = tmp.path().join("odoo_fake_tool");
        std::fs::write(&tool, b"").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        odoo::config::update_config(|c| {
            c.bin_path = tmp.path().to_string_lossy().to_string()
        });
        let found = find_in_path("odoo_fake_tool").unwrap();
        assert!(found.to_string_lossy().ends_with("odoo_fake_tool"), "got {found:?}");
        odoo::config::update_config(|c| c.bin_path = String::new());
    }

    #[test]
    fn test_file_path_and_file_open() {
        let _guard = CONFIG_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let tmp = tempfile::TempDir::new().unwrap();
        let icon_dir = tmp.path().join("hr").join("static").join("description");
        std::fs::create_dir_all(&icon_dir).unwrap();
        let icon = icon_dir.join("icon.png");
        std::fs::write(&icon, b"png-data").unwrap();

        odoo::config::update_config(|c| {
            c.addons_path = vec![tmp.path().to_string_lossy().to_string()];
        });

        // relative path inside the addons path
        let found = file_path("hr/static/description/icon.png", &[], &[], true).unwrap();
        assert!(found.to_string_lossy().ends_with(&format!("hr{}static{}description{}icon.png",
            std::path::MAIN_SEPARATOR, std::path::MAIN_SEPARATOR, std::path::MAIN_SEPARATOR)));
        // unsupported extension → ValueError
        let err = file_path("hr/static/description/icon.png", &[".jpg"], &[], true).unwrap_err();
        assert!(err.to_string().starts_with("Unsupported file: "));
        // missing file → FileNotFoundError
        let err = file_path("hr/missing.png", &[], &[], true).unwrap_err();
        assert!(err.to_string().starts_with("File not found: "));
        // check_exists=false returns the candidate path without an existence
        // check — the candidate must still be under a known addons directory
        // (an absolute path under the addons dir works even if missing)
        let missing = tmp.path().join("hr").join("missing2.png");
        let candidate = file_path(&missing.to_string_lossy(), &[], &[], false).unwrap();
        assert!(candidate.to_string_lossy().ends_with("missing2.png"));
        let err = file_path("hr/missing.png", &[], &[], false).unwrap_err();
        assert!(err.to_string().starts_with("File not found: "));
        // leading 'addons/' is ignored
        file_path("addons/hr/static/description/icon.png", &[], &[], true).unwrap();
        // absolute path (normalized case-insensitively on Windows)
        file_path(&icon.to_string_lossy(), &[".png"], &[], true).unwrap();

        // file_open in binary mode
        let mut f = file_open("hr/static/description/icon.png", "rb", &[".png"], &[]).unwrap();
        use std::io::Read;
        let mut contents = Vec::new();
        f.read_to_end(&mut contents).unwrap();
        assert_eq!(contents, b"png-data");

        // write modes refuse to open anything but an existing regular file
        // (a directory resolves fine but is not a file)
        let err = file_open("hr/static", "w", &[], &[]).unwrap_err();
        assert!(err.to_string().starts_with("Not a file: "));
        // ...but can open an existing file
        let mut f = file_open("hr/static/description/icon.png", "wb", &[".png"], &[]).unwrap();
        use std::io::Write;
        f.write_all(b"x").unwrap();
        drop(f);
        assert_eq!(std::fs::read(&icon).unwrap(), b"x");
        odoo::config::update_config(|c| c.addons_path = Vec::new());
    }

    #[test]
    fn test_file_open_temporary_directory() {
        let mut seen: Option<std::path::PathBuf> = None;
        file_open_temporary_directory(|dir| {
            assert!(dir.is_dir());
            seen = Some(dir.to_path_buf());
            std::fs::write(dir.join("hello.txt"), b"hello").unwrap();
            Ok(())
        })
        .unwrap();
        let seen = seen.unwrap();
        assert!(seen.file_name().is_some());
        assert!(!seen.exists(), "temporary directory is removed after the closure");
    }
}
