//! Port of `odoo/tools/osutil.py` (unit: tools-b).
//!
//! Some functions related to the os and os.path module. `zip_dir` uses the
//! `zip` crate (Python: `zipfile.ZipFile` with `ZIP_DEFLATED`,
//! `allowZip64=True`). `memory_info` needs process memory metrics (psutil in
//! Python) and `is_running_as_nt_service` its Windows branch win32service —
//! both stay `todo!()`.

use std::io::Write;
use std::path::Path;

use once_cell::sync::Lazy;
use regex::Regex;
use zip::write::SimpleFileOptions;
use zip::CompressionMethod;

use odoo::prelude::*;

// `odoo::prelude::*` is imported for `OdooError`/`OdooResult` (zip_dir
// signals IO failures like the Python function raises them).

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

/// A seekable writable stream — the object bound of [`zip_dir`]. Python also
/// writes to plain writable streams (emitting data descriptors), which the
/// `zip` crate's writer cannot.
pub trait WriteSeek: Write + std::io::Seek {}
impl<T: Write + std::io::Seek + ?Sized> WriteSeek for T {}

/// `os.path.dirname`: the head part of `split` (`ntpath`/`posixpath`).
fn py_dirname(p: &str) -> String {
    let (drive, rest) = if cfg!(windows) {
        // splitdrive: the `X:` prefix
        let bytes = p.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            (&p[..2], &p[2..])
        } else {
            ("", p)
        }
    } else {
        ("", p)
    };
    let seps: &[char] = if cfg!(windows) { &['/', '\\'] } else { &['/'] };
    let i = rest.rfind(|c| seps.contains(&c)).map_or(0, |idx| idx + 1);
    let mut head = rest[..i].to_string();
    if !head.is_empty() && !head.chars().all(|c| seps.contains(&c)) {
        head = head.trim_end_matches(seps).to_string();
    }
    format!("{drive}{head}")
}

/// `os.path.splitext` on a bare file name (leading dots are not extensions).
fn py_splitext(name: &str) -> (&str, &str) {
    let dots = name.len() - name.trim_start_matches('.').len();
    match name[dots..].rfind('.') {
        None => (name, ""),
        Some(i) => {
            let idx = dots + i;
            (&name[..idx], &name[idx..])
        }
    }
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
/// Deviation: Python also accepts non-seekable streams (it then writes the
/// entries with data descriptors); the Rust port requires a seekable stream
/// (`File`, `Cursor`, ...) because the `zip` crate has no streaming writer.
///
/// # Errors
///
/// Python raises on unreadable files and IO failures; the Rust port returns
/// an `OdooError` instead.
pub fn zip_dir(
    path: &Path,
    stream: &mut dyn WriteSeek,
    include_dir: bool,
    fnct_sort: Option<&dyn Fn(&str, &str) -> std::cmp::Ordering>,
) -> OdooResult<()> {
    // path = os.path.normpath(path)
    let path = crate::misc::paths::normpath(&path.to_string_lossy());
    // len_prefix = len(os.path.dirname(path)) if include_dir else len(path)
    let path_str = path.as_str();
    let mut len_prefix = if include_dir {
        py_dirname(path_str).chars().count()
    } else {
        path_str.chars().count()
    };
    if len_prefix != 0 {
        len_prefix += 1;
    }

    // dir_root_path = os.path.realpath(path): Python's realpath keeps an
    // unresolvable path as-is and `os.walk` then yields nothing, so the
    // archive is simply empty
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .large_file(true); // allowZip64=True
    let mut zipf = zip::ZipWriter::new(stream);
    let dir_root_path = match std::fs::canonicalize(&path) {
        Ok(real) => real,
        Err(_) => {
            return zipf
                .finish()
                .map(|_| ())
                .map_err(|e| OdooError::internal(format!("cannot finalize the zip: {e}")));
        }
    };
    zip_walk(
        &mut zipf,
        &path,
        &dir_root_path,
        len_prefix,
        options,
        fnct_sort,
    )?;
    zipf
        .finish()
        .map_err(|e| OdooError::internal(format!("cannot finalize the zip: {e}")))?;
    Ok(())
}

/// The `os.walk(path)` body of `zip_dir`: sort the files of each directory,
/// skip the noise extensions, resolve the real path and archive what is
/// under `dir_root_path`. Directory symlinks are reported but not descended
/// (Python's `followlinks=False`).
fn zip_walk<W: Write + std::io::Seek>(
    zipf: &mut zip::ZipWriter<W>,
    dirpath: &str,
    dir_root_path: &Path,
    len_prefix: usize,
    options: SimpleFileOptions,
    fnct_sort: Option<&dyn Fn(&str, &str) -> std::cmp::Ordering>,
) -> OdooResult<()> {
    let mut filenames: Vec<String> = Vec::new();
    let mut subdirs: Vec<String> = Vec::new();
    let entries = std::fs::read_dir(dirpath)
        .map_err(|e| OdooError::internal(format!("cannot read directory {dirpath}: {e}")))?;
    for entry in entries {
        let entry =
            entry.map_err(|e| OdooError::internal(format!("cannot list {dirpath}: {e}")))?;
        let file_type = entry
            .file_type()
            .map_err(|e| OdooError::internal(format!("cannot stat {}: {e}", entry.path().display())))?;
        if file_type.is_dir() {
            subdirs.push(entry.path().to_string_lossy().to_string());
        } else {
            // files and symlinks: os.walk reports symlinks in filenames
            filenames.push(entry.file_name().to_string_lossy().to_string());
        }
    }

    // filenames = sorted(filenames, key=fnct_sort)
    filenames.sort_by(|a, b| match fnct_sort {
        Some(fnct_sort) => fnct_sort(a, b),
        None => a.cmp(b),
    });
    for fname in &filenames {
        let (bname, ext) = py_splitext(fname);
        let ext = if ext.is_empty() { bname } else { ext };
        if ext != ".pyc" && ext != ".pyo" && ext != ".swp" && ext != ".DS_Store" {
            let fpath = crate::misc::paths::normpath(&format!(
                "{}{}{}",
                dirpath.trim_end_matches(['/', '\\']),
                std::path::MAIN_SEPARATOR,
                fname
            ));
            let Ok(real_fpath) = std::fs::canonicalize(&fpath) else { continue };
            // os.path.isfile(real_fpath) and commonpath([root, real]) == root
            if real_fpath.is_file() && real_fpath.starts_with(dir_root_path) {
                // zipfile.write replaces os.sep with '/'
                let mut arcname: String = fpath.chars().skip(len_prefix).collect::<String>();
                if cfg!(windows) {
                    arcname = arcname.replace('\\', "/");
                }
                let file = std::fs::File::open(&real_fpath).map_err(|e| {
                    OdooError::internal(format!("cannot open {}: {e}", real_fpath.display()))
                })?;
                zipf.start_file(arcname, options).map_err(|e| {
                    OdooError::internal(format!("cannot add {} to the archive: {e}", fpath))
                })?;
                let mut file = std::io::BufReader::new(file);
                std::io::copy(&mut file, zipf).map_err(|e| {
                    OdooError::internal(format!("cannot read {}: {e}", real_fpath.display()))
                })?;
            }
        }
    }

    // recurse in readdir order (os.walk's unsorted dirnames)
    for subdir in &subdirs {
        zip_walk(zipf, subdir, dir_root_path, len_prefix, options, fnct_sort)?;
    }
    Ok(())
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

    #[test]
    fn test_zip_dir() {
        let tmp = tempfile::TempDir::new().unwrap();
        let module = tmp.path().join("mymodule");
        std::fs::create_dir_all(module.join("models")).unwrap();
        std::fs::write(module.join("__init__.py"), b"# init\n").unwrap();
        std::fs::write(module.join("zz.txt"), b"z").unwrap();
        std::fs::write(module.join("aa.txt"), b"a").unwrap();
        std::fs::write(module.join("models").join("m.py"), b"def f():\n    return 1\n").unwrap();
        // noise extensions are skipped
        std::fs::write(module.join("debug.pyc"), b"noise").unwrap();
        std::fs::write(module.join("notes.swp"), b"noise").unwrap();

        // include_dir=True: entries are relative to the parent of `path`;
        // os.walk lists the files of the root directory first, sorted
        let mut buffer = std::io::Cursor::new(Vec::new());
        zip_dir(&module, &mut buffer, true, None).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(buffer.into_inner())).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        assert_eq!(
            names,
            [
                "mymodule/__init__.py",
                "mymodule/aa.txt",
                "mymodule/zz.txt",
                "mymodule/models/m.py",
            ],
            "entries are sorted per directory and slash-separated"
        );

        // include_dir=False: entries are relative to `path` itself
        let mut buffer = std::io::Cursor::new(Vec::new());
        zip_dir(&module, &mut buffer, false, None).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(buffer.into_inner())).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        assert_eq!(
            names,
            ["__init__.py", "aa.txt", "zz.txt", "models/m.py"]
        );

        // the entries are DEFLATE-compressed
        let mut buffer = std::io::Cursor::new(Vec::new());
        zip_dir(&module, &mut buffer, false, None).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(buffer.into_inner())).unwrap();
        let mut entry = archive.by_name("__init__.py").unwrap();
        assert_eq!(entry.compression(), zip::CompressionMethod::Deflated);
        use std::io::Read as _;
        let mut contents = String::new();
        entry.read_to_string(&mut contents).unwrap();
        assert_eq!(contents, "# init\n");

        // fnct_sort orders the files of each directory (here: reverse)
        let mut buffer = std::io::Cursor::new(Vec::new());
        zip_dir(&module, &mut buffer, false, Some(&|a, b| b.cmp(a))).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(buffer.into_inner())).unwrap();
        let names: Vec<String> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().to_string())
            .collect();
        assert_eq!(
            names,
            ["zz.txt", "aa.txt", "__init__.py", "models/m.py"]
        );

        // a missing directory yields an EMPTY archive: Python's os.walk
        // swallows the scandir error (verified against the Python source)
        let missing = tmp.path().join("no_such_dir_for_zip");
        let mut buffer = std::io::Cursor::new(Vec::new());
        zip_dir(&missing, &mut buffer, true, None).unwrap();
        let archive = zip::ZipArchive::new(std::io::Cursor::new(buffer.into_inner())).unwrap();
        assert_eq!(archive.len(), 0);
    }
}
