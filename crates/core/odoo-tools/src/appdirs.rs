//! Port of `odoo/tools/appdirs.py` (unit: tools-b).
//!
//! Utilities for determining application-specific dirs, the vendored
//! ActiveState `appdirs` module. The platform choice is made at run time like
//! Python's `sys.platform` checks (`cfg!()`), so every branch is compiled.
//!
//! The Windows folder lookup (`_get_win_folder*`) needs `SHGetFolderPathW`
//! (pywin32/ctypes in Python) or the registry (`winreg`); no crate of the
//! dependency list provides those, so all three helpers are `todo!()` and the
//! Windows users of them panic if called — see the status file.
//!
//! The `*_unix` helpers below are split out of the public functions so the
//! XDG rules can be unit-tested on any platform; they implement the Unix
//! (XDG) branch with Unix conventions (`/`, `:`).

use std::env;
use std::path::PathBuf;

/// `__version__ = (1, 3, 0)` / `'.'.join(...)`.
pub const APPDIRS_VERSION: &str = "1.3.0";

/// `os.path.expanduser`: replace a leading `~` with the home directory.
fn _expanduser(path: &str) -> String {
    let Some(rest) = path.strip_prefix('~') else {
        return path.to_string();
    };
    let home = env::var("HOME")
        .or_else(|_| env::var("USERPROFILE"))
        .unwrap_or_default();
    if home.is_empty() {
        return path.to_string();
    }
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    if rest.is_empty() {
        home
    } else {
        format!("{home}/{rest}")
    }
}

/// `os.path.normpath` on Windows: `/` -> `\`, collapse repeated separators,
/// resolve `.` and `..` segments textually.
fn _normpath_windows(path: &str) -> String {
    let path = path.replace('/', "\\");
    let absolute = path.starts_with('\\');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('\\').filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." {
            if !parts.is_empty() && parts[parts.len() - 1] != ".." {
                parts.pop();
            } else if !absolute {
                parts.push("..");
            }
        } else {
            parts.push(part);
        }
    }
    let joined = parts.join("\\");
    if absolute {
        format!("\\{joined}")
    } else {
        joined
    }
}

/// `_get_win_folder_from_registry(csidl_name)` — needs the Windows registry
/// (`winreg` crate); not in the dependency list.
#[allow(dead_code)]
fn _get_win_folder_from_registry(csidl_name: &str) -> String {
    let _ = csidl_name;
    todo!(
        "TODO(port): appdirs.py:387 reads the Windows registry ('Shell Folders' key); \
         needs the winreg crate"
    )
}

/// `_get_win_folder_with_pywin32(csidl_name)` — needs `SHGetFolderPath`
/// (win32 SHFolder API).
#[allow(dead_code)]
fn _get_win_folder_with_pywin32(csidl_name: &str) -> String {
    let _ = csidl_name;
    todo!(
        "TODO(port): appdirs.py:405 calls shell.SHGetFolderPath; needs windows-sys \
         (Win32_UI_Shell SHGetFolderPathW)"
    )
}

/// `_get_win_folder_with_ctypes(csidl_name)` — needs `SHGetFolderPathW`
/// (win32 SHFolder API).
fn _get_win_folder_with_ctypes(csidl_name: &str) -> String {
    let _ = csidl_name;
    todo!(
        "TODO(port): appdirs.py:431 calls shell32.SHGetFolderPathW; needs windows-sys \
         (Win32_UI_Shell SHGetFolderPathW)"
    )
}

/// `_get_win_folder`: Python tries pywin32, then ctypes, then the registry;
/// none of them exist here, so the (todo) ctypes flavour is used.
fn _get_win_folder(csidl_name: &str) -> String {
    _get_win_folder_with_ctypes(csidl_name)
}

/// The XDG (Unix) branch of `user_data_dir` — Unix conventions (`/`, `:`).
/// String joins on purpose: the separators must stay `/` whatever the host OS.
fn user_data_dir_unix(appname: Option<&str>, version: Option<&str>) -> String {
    let mut path = _expanduser(
        &env::var("XDG_DATA_HOME").unwrap_or_else(|_| "~/.local/share".to_string()),
    );
    if let Some(appname) = appname {
        path = format!("{path}/{appname}");
        if let Some(version) = version {
            path = format!("{path}/{version}");
        }
    }
    path
}

/// The XDG (Unix) branch of `site_data_dir`.
fn site_data_dir_unix(appname: Option<&str>, version: Option<&str>, multipath: bool) -> String {
    // XDG default for $XDG_DATA_DIRS; only first, if multipath is False
    let raw = env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
    let mut pathlist: Vec<String> = raw
        .split(':')
        .map(|x| _expanduser(x.trim_end_matches('/')))
        .collect();
    if let Some(appname) = appname {
        let appname = match version {
            Some(version) => format!("{appname}/{version}"),
            None => appname.to_string(),
        };
        pathlist = pathlist.iter().map(|x| format!("{x}/{appname}")).collect();
    }
    if multipath {
        pathlist.join(":")
    } else {
        pathlist[0].clone()
    }
}

/// The XDG (Unix) branch of `user_config_dir`.
fn user_config_dir_unix(appname: Option<&str>, version: Option<&str>) -> String {
    let mut path = _expanduser(
        &env::var("XDG_CONFIG_HOME").unwrap_or_else(|_| "~/.config".to_string()),
    );
    if let Some(appname) = appname {
        path = format!("{path}/{appname}");
        if let Some(version) = version {
            path = format!("{path}/{version}");
        }
    }
    path
}

/// The XDG (Unix) branch of `site_config_dir`.
fn site_config_dir_unix(appname: Option<&str>, version: Option<&str>, multipath: bool) -> String {
    // XDG default for $XDG_CONFIG_DIRS; only first, if multipath is False
    let raw = env::var("XDG_CONFIG_DIRS").unwrap_or_else(|_| "/etc/xdg".to_string());
    let mut pathlist: Vec<String> = raw
        .split(':')
        .map(|x| _expanduser(x.trim_end_matches('/')))
        .collect();
    if let Some(appname) = appname {
        let appname = match version {
            Some(version) => format!("{appname}/{version}"),
            None => appname.to_string(),
        };
        pathlist = pathlist.iter().map(|x| format!("{x}/{appname}")).collect();
    }
    if multipath {
        pathlist.join(":")
    } else {
        pathlist[0].clone()
    }
}

/// The XDG (Unix) branch of `user_cache_dir`.
fn user_cache_dir_unix(appname: Option<&str>, version: Option<&str>) -> String {
    let mut path = _expanduser(
        &env::var("XDG_CACHE_HOME").unwrap_or_else(|_| "~/.cache".to_string()),
    );
    if let Some(appname) = appname {
        path = format!("{path}/{appname}");
        if let Some(version) = version {
            path = format!("{path}/{version}");
        }
    }
    path
}

/// Return full path to the user-specific data dir for this application.
///
/// Typical user data directories are:
/// - Mac OS X: `~/Library/Application Support/<AppName>`
/// - Unix: `~/.local/share/<AppName>` (or `$XDG_DATA_HOME`)
/// - Win 7 (not roaming): `C:\Users\<username>\AppData\Local\<AppAuthor>\<AppName>`
/// - Win 7 (roaming): `C:\Users\<username>\AppData\Roaming\<AppAuthor>\<AppName>`
///
/// `appname`: name of application (if `None`, just the system directory is
/// returned). `appauthor` (only required and used on Windows) is the name of
/// the appauthor or distributing body; falls back to `appname`. `version` is
/// an optional version path element to append to the path. `roaming` (Windows
/// only) uses the roaming appdata directory.
pub fn user_data_dir(
    appname: Option<&str>,
    appauthor: Option<&str>,
    version: Option<&str>,
    roaming: bool,
) -> String {
    let mut path: PathBuf = if cfg!(windows) {
        let appauthor = appauthor.or(appname);
        let const_ = if roaming { "CSIDL_APPDATA" } else { "CSIDL_LOCAL_APPDATA" };
        let base = PathBuf::from(_normpath_windows(&_get_win_folder(const_)));
        match (appname, appauthor) {
            (Some(appname), Some(appauthor)) => base.join(appauthor).join(appname),
            (Some(appname), None) => base.join(appname),
            _ => base,
        }
    } else if cfg!(target_os = "macos") {
        let base = PathBuf::from(_expanduser("~/Library/Application Support/"));
        match appname {
            Some(appname) => base.join(appname),
            None => base,
        }
    } else {
        PathBuf::from(user_data_dir_unix(appname, None))
    };
    if let (Some(_), Some(version)) = (appname, version) {
        path = path.join(version);
    }
    path.display().to_string()
}

/// Return full path to the user-shared data dir for this application.
///
/// Typical user data directories are:
/// - Mac OS X: `/Library/Application Support/<AppName>`
/// - Unix: `/usr/local/share/<AppName>` or `/usr/share/<AppName>`
/// - Win 7: `C:\ProgramData\<AppAuthor>\<AppName>`
///
/// `multipath` (\*nix only) returns the whole `XDG_DATA_DIRS` list, joined by
/// the path separator, instead of only the first item.
pub fn site_data_dir(
    appname: Option<&str>,
    appauthor: Option<&str>,
    version: Option<&str>,
    multipath: bool,
) -> String {
    let mut path: PathBuf = if cfg!(windows) {
        let appauthor = appauthor.or(appname);
        let base = PathBuf::from(_normpath_windows(&_get_win_folder("CSIDL_COMMON_APPDATA")));
        match (appname, appauthor) {
            (Some(appname), Some(appauthor)) => base.join(appauthor).join(appname),
            (Some(appname), None) => base.join(appname),
            _ => base,
        }
    } else if cfg!(target_os = "macos") {
        let base = PathBuf::from("/Library/Application Support");
        match appname {
            Some(appname) => base.join(appname),
            None => base,
        }
    } else {
        // the Unix branch returns directly (it can be a path *list*)
        return site_data_dir_unix(appname, version, multipath);
    };
    if let (Some(_), Some(version)) = (appname, version) {
        path = path.join(version);
    }
    path.display().to_string()
}

/// Return full path to the user-specific config dir for this application.
///
/// Typical user config directories are:
/// - Mac OS X: same as `user_data_dir`
/// - Unix: `~/.config/<AppName>` (or `$XDG_CONFIG_HOME`)
/// - Win \*: same as `user_data_dir`
pub fn user_config_dir(
    appname: Option<&str>,
    appauthor: Option<&str>,
    version: Option<&str>,
    roaming: bool,
) -> String {
    let mut path: PathBuf = if cfg!(windows) || cfg!(target_os = "macos") {
        PathBuf::from(user_data_dir(appname, appauthor, None, roaming))
    } else {
        PathBuf::from(user_config_dir_unix(appname, None))
    };
    if let (Some(_), Some(version)) = (appname, version) {
        path = path.join(version);
    }
    path.display().to_string()
}

/// Return full path to the user-shared data dir for this application.
///
/// Typical user config directories are:
/// - Mac OS X: same as `site_data_dir`
/// - Unix: `/etc/xdg/<AppName>` or `$XDG_CONFIG_DIRS[i]/<AppName>`
/// - Win \*: same as `site_data_dir`
pub fn site_config_dir(
    appname: Option<&str>,
    appauthor: Option<&str>,
    version: Option<&str>,
    multipath: bool,
) -> String {
    if cfg!(windows) || cfg!(target_os = "macos") {
        let mut path = PathBuf::from(site_data_dir(appname, appauthor, None, multipath));
        if let (Some(_), Some(version)) = (appname, version) {
            path = path.join(version);
        }
        path.display().to_string()
    } else {
        site_config_dir_unix(appname, version, multipath)
    }
}

/// Return full path to the user-specific cache dir for this application.
///
/// Typical user cache directories are:
/// - Mac OS X: `~/Library/Caches/<AppName>`
/// - Unix: `~/.cache/<AppName>` (XDG default)
/// - Win XP/Vista: `...\Local\<AppAuthor>\<AppName>\Cache`
///
/// `opinion=False` disables the appending of `"Cache"` on Windows.
pub fn user_cache_dir(
    appname: Option<&str>,
    appauthor: Option<&str>,
    version: Option<&str>,
    opinion: bool,
) -> String {
    let mut path: PathBuf = if cfg!(windows) {
        let appauthor = appauthor.or(appname);
        let base = PathBuf::from(_normpath_windows(&_get_win_folder("CSIDL_LOCAL_APPDATA")));
        let with_app = match (appname, appauthor) {
            (Some(appname), Some(appauthor)) => Some(base.join(appauthor).join(appname)),
            (Some(appname), None) => Some(base.join(appname)),
            _ => None,
        };
        match (with_app, opinion) {
            (Some(p), true) => p.join("Cache"),
            (Some(p), false) => p,
            (None, _) => base,
        }
    } else if cfg!(target_os = "macos") {
        let base = PathBuf::from(_expanduser("~/Library/Caches"));
        match appname {
            Some(appname) => base.join(appname),
            None => base,
        }
    } else {
        PathBuf::from(user_cache_dir_unix(appname, None))
    };
    if let (Some(_), Some(version)) = (appname, version) {
        path = path.join(version);
    }
    path.display().to_string()
}

/// Return full path to the user-specific log dir for this application.
///
/// Typical user log directories are:
/// - Mac OS X: `~/Library/Logs/<AppName>`
/// - Unix: `~/.cache/<AppName>/log` (or under `$XDG_CACHE_HOME`)
/// - Win XP/Vista: `...\Local\<AppAuthor>\<AppName>\Logs`
///
/// `opinion=False` disables the appending of `"Logs"` on Windows and `"log"`
/// on Unix.
pub fn user_log_dir(
    appname: Option<&str>,
    appauthor: Option<&str>,
    version: Option<&str>,
    opinion: bool,
) -> String {
    let mut path: PathBuf;
    let mut append_version = false;
    if cfg!(target_os = "macos") {
        let base = PathBuf::from(_expanduser("~/Library/Logs"));
        // os.path.join(dir, appname): appname is required in this branch
        path = base.join(appname.unwrap_or_default());
        append_version = true;
    } else if cfg!(windows) {
        path = PathBuf::from(user_data_dir(appname, appauthor, version, false));
        if opinion {
            path = path.join("Logs");
        }
    } else {
        path = PathBuf::from(user_cache_dir(appname, appauthor, version, true));
        if opinion {
            path = path.join("log");
        }
    }
    if append_version {
        if let (Some(_), Some(version)) = (appname, version) {
            path = path.join(version);
        }
    }
    path.display().to_string()
}

/// Convenience wrapper for getting application dirs (`AppDirs`).
#[derive(Debug, Clone, PartialEq)]
pub struct AppDirs {
    pub appname: String,
    pub appauthor: Option<String>,
    pub version: Option<String>,
    pub roaming: bool,
    pub multipath: bool,
}

impl AppDirs {
    /// `AppDirs(appname, appauthor=None, version=None, roaming=False, multipath=False)`.
    pub fn new(
        appname: &str,
        appauthor: Option<&str>,
        version: Option<&str>,
        roaming: bool,
        multipath: bool,
    ) -> Self {
        AppDirs {
            appname: appname.to_string(),
            appauthor: appauthor.map(str::to_string),
            version: version.map(str::to_string),
            roaming,
            multipath,
        }
    }

    /// The `user_data_dir` property.
    pub fn user_data_dir(&self) -> String {
        user_data_dir(
            Some(&self.appname),
            self.appauthor.as_deref(),
            self.version.as_deref(),
            self.roaming,
        )
    }

    /// The `site_data_dir` property.
    pub fn site_data_dir(&self) -> String {
        site_data_dir(
            Some(&self.appname),
            self.appauthor.as_deref(),
            self.version.as_deref(),
            self.multipath,
        )
    }

    /// The `user_config_dir` property.
    pub fn user_config_dir(&self) -> String {
        user_config_dir(
            Some(&self.appname),
            self.appauthor.as_deref(),
            self.version.as_deref(),
            self.roaming,
        )
    }

    /// The `site_config_dir` property (note: Python calls `site_data_dir`
    /// with the appauthor, like the original module does).
    pub fn site_config_dir(&self) -> String {
        site_data_dir(
            Some(&self.appname),
            self.appauthor.as_deref(),
            self.version.as_deref(),
            self.multipath,
        )
    }

    /// The `user_cache_dir` property.
    pub fn user_cache_dir(&self) -> String {
        user_cache_dir(Some(&self.appname), self.appauthor.as_deref(), self.version.as_deref(), true)
    }

    /// The `user_log_dir` property.
    pub fn user_log_dir(&self) -> String {
        user_log_dir(Some(&self.appname), self.appauthor.as_deref(), self.version.as_deref(), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The XDG helpers read environment variables; run all of them in one
    /// test so the manipulations stay sequential.
    #[test]
    fn test_unix_dirs() {
        // --- user_data_dir
        env::set_var("HOME", "/home/tester");
        env::remove_var("XDG_DATA_HOME");
        env::remove_var("XDG_DATA_DIRS");
        env::remove_var("XDG_CONFIG_HOME");
        env::remove_var("XDG_CONFIG_DIRS");
        env::remove_var("XDG_CACHE_HOME");
        assert_eq!(user_data_dir_unix(Some("MyApp"), None), "/home/tester/.local/share/MyApp");
        assert_eq!(user_data_dir_unix(Some("MyApp"), Some("1.0")), "/home/tester/.local/share/MyApp/1.0");
        assert_eq!(user_data_dir_unix(None, None), "/home/tester/.local/share");
        env::set_var("XDG_DATA_HOME", "/xdg");
        assert_eq!(user_data_dir_unix(Some("MyApp"), None), "/xdg/MyApp");
        env::remove_var("XDG_DATA_HOME");

        // --- site_data_dir
        assert_eq!(site_data_dir_unix(Some("MyApp"), None, false), "/usr/local/share/MyApp");
        assert_eq!(
            site_data_dir_unix(Some("MyApp"), None, true),
            "/usr/local/share/MyApp:/usr/share/MyApp"
        );
        assert_eq!(site_data_dir_unix(Some("MyApp"), Some("1.0"), false), "/usr/local/share/MyApp/1.0");
        env::set_var("XDG_DATA_DIRS", "/opt/share:/usr/share");
        assert_eq!(site_data_dir_unix(Some("MyApp"), None, true), "/opt/share/MyApp:/usr/share/MyApp");
        assert_eq!(site_data_dir_unix(Some("MyApp"), None, false), "/opt/share/MyApp");
        env::remove_var("XDG_DATA_DIRS");

        // --- user_config_dir
        assert_eq!(user_config_dir_unix(Some("MyApp"), None), "/home/tester/.config/MyApp");
        env::set_var("XDG_CONFIG_HOME", "/conf");
        assert_eq!(user_config_dir_unix(Some("MyApp"), None), "/conf/MyApp");
        env::remove_var("XDG_CONFIG_HOME");

        // --- site_config_dir
        assert_eq!(site_config_dir_unix(Some("MyApp"), None, false), "/etc/xdg/MyApp");
        env::set_var("XDG_CONFIG_DIRS", "/etc/xdg:/etc/conf");
        assert_eq!(
            site_config_dir_unix(Some("MyApp"), None, true),
            "/etc/xdg/MyApp:/etc/conf/MyApp"
        );
        env::remove_var("XDG_CONFIG_DIRS");

        // --- user_cache_dir
        assert_eq!(user_cache_dir_unix(Some("MyApp"), None), "/home/tester/.cache/MyApp");
        env::set_var("XDG_CACHE_HOME", "/cache");
        assert_eq!(user_cache_dir_unix(Some("MyApp"), None), "/cache/MyApp");
        env::remove_var("XDG_CACHE_HOME");
    }

    #[test]
    fn test_expanduser() {
        env::set_var("HOME", "/home/tester");
        assert_eq!(_expanduser("~"), "/home/tester");
        assert_eq!(_expanduser("~/Library/Caches"), "/home/tester/Library/Caches");
        assert_eq!(_expanduser("/no/tilde"), "/no/tilde");
    }

    #[test]
    fn test_normpath_windows() {
        assert_eq!(_normpath_windows("C:\\Users\\\\test\\."), "C:\\Users\\test");
        assert_eq!(_normpath_windows("C:/Users/test/../other"), "C:\\Users\\other");
        assert_eq!(_normpath_windows("a\\b\\..\\c"), "a\\c");
    }
}
