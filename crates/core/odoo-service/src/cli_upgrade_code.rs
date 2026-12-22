//! Port of `odoo/cli/upgrade_code.py` (unit: cli-dev).
//!
//! Rewrites the entire source code using the scripts found at
//! `/odoo/upgrade_code`. Each script is named `{version}-{name}.py` and
//! exposes an `upgrade(file_manager)` function; the file manager acts as a
//! list of files (`path`, `addon`, lazy `content`) with `print_progress` and
//! `print_summary` helpers.
//!
//! The port translates the command line, the script discovery, the file
//! traversal and the report faithfully; running a script itself needs a
//! Python interpreter, which the port does not have — [`run_script`] is a
//! `todo!()` (see the status file of the unit).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use odoo::prelude::*;

use crate::cli_command::{ArgSpec, Namespace, parse_args};

/// `AVAILABLE_EXT`: the extensions of the files the scripts may rewrite.
pub const AVAILABLE_EXT: [&str; 8] = [".py", ".js", ".css", ".scss", ".xml", ".csv", ".po", ".pot"];

// ---------------------------------------------------------------------------
// FileAccessor
// ---------------------------------------------------------------------------

/// `class FileAccessor`: one file of the file manager.
#[derive(Debug)]
pub struct FileAccessor {
    /// `path`: where the file is on the file system.
    pub path: PathBuf,
    /// `addon`: the odoo addon in which the file is.
    pub addon: PathBuf,
    dirty: bool,
    /// The lazy `content`: the outer `None` is "not read yet", the inner
    /// `None` is the missing file (`content is None` in Python).
    content: Option<Option<String>>,
}

impl FileAccessor {
    /// `FileAccessor(path, addon_path)`.
    pub fn new(path: PathBuf, addon_path: &Path) -> FileAccessor {
        // self.addon = addon_path / path.relative_to(addon_path).parts[0]
        let addon = match path.strip_prefix(addon_path).ok().and_then(|rel| rel.components().next()) {
            Some(first) => addon_path.join(first.as_os_str()),
            None => addon_path.to_path_buf(),
        };
        FileAccessor { path, addon, dirty: false, content: None }
    }

    /// `FileAccessor.content` (property): the file content, read lazily; a
    /// missing file gives `None` like the Python `FileNotFoundError` catch.
    pub fn content(&mut self) -> OdooResult<Option<String>> {
        if self.content.is_none() {
            let read = match std::fs::read_to_string(&self.path) {
                Ok(text) => Some(text),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => None,
                Err(err) => {
                    // e.add_note(f"File: {self.path}")
                    return Err(OdooError::internal(format!("{err} (File: {})", self.path.display())));
                }
            };
            self.content = Some(read);
        }
        Ok(self.content.clone().unwrap())
    }

    /// The `content` setter (`file.content = value`): `None` deletes the
    /// file. Setting the current value is a no-op, like in Python.
    pub fn set_content(&mut self, value: Option<String>) -> OdooResult<()> {
        let current = self.content()?;
        if current != value {
            self.content = Some(value);
            self.dirty = true;
        }
        Ok(())
    }

    /// `FileAccessor._save()`: write the changed content back (or delete the
    /// file when the content was set to `None`).
    pub fn save(&mut self) -> OdooResult<()> {
        if !self.dirty {
            return Ok(());
        }
        match self.content()? {
            Some(text) => std::fs::write(&self.path, text)?,
            None => std::fs::remove_file(&self.path)?,
        }
        Ok(())
    }

    /// The per-file part of [`FileManager::reset`]: forget the cached content
    /// and the dirty flag (the next `content` re-reads the file).
    fn reset(&mut self) {
        if self.dirty {
            self.content = None;
            self.dirty = false;
        }
    }
}

// ---------------------------------------------------------------------------
// The glob machinery of FileManager._files (Path.glob on the addons paths)
// ---------------------------------------------------------------------------

/// One segment of a glob pattern: `**` (any number of directories) or one
/// path segment with `*` / `?` / `[seq]` wildcards.
#[derive(Debug, Clone, PartialEq)]
enum GlobSegment {
    AnyDepth,
    Pattern(String),
}

/// `Path.glob(pattern)`: the paths below `root` (files and directories; the
/// callers filter) matching the pattern. The pathlib subset this command uses
/// is implemented: `*`, `?` and `[seq]` within a segment, `**` segments
/// matching any number of directories.
fn glob_paths(root: &Path, pattern: &str) -> OdooResult<Vec<PathBuf>> {
    let segments: Vec<GlobSegment> = pattern
        .split('/')
        .filter(|segment| !segment.is_empty() && *segment != ".")
        .map(|segment| {
            if segment == "**" {
                GlobSegment::AnyDepth
            } else {
                GlobSegment::Pattern(segment.to_string())
            }
        })
        .collect();
    // Walk the whole tree once and match each relative path against the
    // pattern (pathlib walks directory-wise; the resulting set is the same).
    let mut all = Vec::new();
    collect_tree(root, &mut all)?;
    let mut matches = Vec::new();
    for path in all {
        let Ok(rel) = path.strip_prefix(root) else { continue };
        let parts: Vec<String> = rel
            .components()
            .map(|component| component.as_os_str().to_string_lossy().to_string())
            .collect();
        if glob_match(&segments, &parts) {
            matches.push(path);
        }
    }
    Ok(matches)
}

/// Every path below `root`, depth-first in `read_dir` order.
fn collect_tree(dir: &Path, out: &mut Vec<PathBuf>) -> OdooResult<()> {
    let entries = std::fs::read_dir(dir).map_err(|err| OdooError::internal(format!("{err} (File: {})", dir.display())))?;
    for entry in entries {
        let path = entry?.path();
        if path.is_dir() {
            collect_tree(&path, out)?;
        }
        out.push(path);
    }
    Ok(())
}

/// Whether the path components match the pattern segments (`**` matches any
/// number of components, including none).
fn glob_match(segments: &[GlobSegment], path: &[String]) -> bool {
    match segments.split_first() {
        None => path.is_empty(),
        Some((GlobSegment::AnyDepth, rest)) => {
            (0..=path.len()).any(|skip| glob_match(rest, &path[skip..]))
        }
        Some((GlobSegment::Pattern(pattern), rest)) => match path.split_first() {
            Some((part, tail)) if wildcard_match(pattern, part) => glob_match(rest, tail),
            _ => false,
        },
    }
}

/// `fnmatch` restricted to `*`, `?` and `[seq]` / `[!seq]` (the wildcards
/// pathlib translates to a regex).
fn wildcard_match(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    wildcard_match_inner(&pattern, &name)
}

fn wildcard_match_inner(pattern: &[char], name: &[char]) -> bool {
    match pattern.split_first() {
        None => name.is_empty(),
        Some(('*', rest)) => (0..=name.len()).any(|skip| wildcard_match_inner(rest, &name[skip..])),
        Some(('?', rest)) => match name.split_first() {
            Some((_, tail)) => wildcard_match_inner(rest, tail),
            None => false,
        },
        Some(('[', rest)) => {
            // The character class, closed by the first ']'; an unterminated
            // class is a literal '[', like in fnmatch.
            let Some(close) = rest.iter().position(|c| *c == ']') else {
                return match name.split_first() {
                    Some((c, tail)) if *c == '[' => wildcard_match_inner(rest, tail),
                    _ => false,
                };
            };
            let (class, after) = rest.split_at(close);
            let negated = class.first() == Some(&'!');
            let class = if negated { &class[1..] } else { class };
            let Some((c, tail)) = name.split_first() else { return false };
            let mut in_class = false;
            let mut index = 0;
            while index < class.len() {
                if index + 2 < class.len() && class[index + 1] == '-' {
                    if *c >= class[index] && *c <= class[index + 2] {
                        in_class = true;
                    }
                    index += 3;
                } else {
                    if *c == class[index] {
                        in_class = true;
                    }
                    index += 1;
                }
            }
            if in_class != negated {
                wildcard_match_inner(&after[1..], tail)
            } else {
                false
            }
        }
        Some((expected, rest)) => match name.split_first() {
            Some((c, tail)) if c == expected => wildcard_match_inner(rest, tail),
            _ => false,
        },
    }
}

// ---------------------------------------------------------------------------
// FileManager
// ---------------------------------------------------------------------------

/// `class FileManager`: the file list the upgrade scripts iterate on.
pub struct FileManager {
    /// `addons_path`.
    pub addons_path: Vec<String>,
    /// `glob`.
    pub glob: String,
    modules: IndexMap<String, PathBuf>,
    files: IndexMap<String, FileAccessor>,
    added_files: BTreeSet<String>,
    summary: Vec<String>,
}

impl FileManager {
    /// `FileManager(addons_path, glob='**/*')`.
    pub fn new(addons_path: &[String], glob: &str) -> OdooResult<FileManager> {
        // self._modules = {addon.name: addon
        //                  for addon_path in addons_path
        //                  for addon in Path(addon_path).iterdir()
        //                  if addon.is_dir() and (addon / '__manifest__.py').exists()}
        let mut modules = IndexMap::new();
        for addon_path in addons_path {
            let Ok(entries) = std::fs::read_dir(addon_path) else { continue };
            // iterdir() has no defined order; sort for determinism.
            let mut addons: Vec<PathBuf> = entries.filter_map(Result::ok).map(|entry| entry.path()).collect();
            addons.sort();
            for addon in addons {
                if addon.is_dir() && addon.join("__manifest__.py").is_file() {
                    if let Some(name) = addon.file_name().and_then(|name| name.to_str()) {
                        modules.insert(name.to_string(), addon);
                    }
                }
            }
        }
        // self._files = {str(path): FileAccessor(path, addon_path) ...}
        let mut files = IndexMap::new();
        for addon_path in addons_path {
            for path in glob_paths(Path::new(addon_path), glob)? {
                if !is_available_file(&path) {
                    continue;
                }
                let key = path.to_string_lossy().to_string();
                files.insert(key, FileAccessor::new(path, Path::new(addon_path)));
            }
        }
        Ok(FileManager {
            addons_path: addons_path.to_vec(),
            glob: glob.to_string(),
            modules,
            files,
            added_files: BTreeSet::new(),
            summary: Vec::new(),
        })
    }

    /// `iter(file_manager)`: the files, in insertion order (the save loop of
    /// [`migrate`] sorts them by path again).
    pub fn iter(&self) -> impl Iterator<Item = &FileAccessor> {
        self.files.values()
    }

    /// `len(file_manager)`.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// `bool(file_manager)`.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// `get_modules()`: the list of all modules in the addons-path.
    pub fn get_modules(&self) -> Vec<String> {
        self.modules.keys().cloned().collect()
    }

    /// `get_file(module, file_name)`: the given file, created on demand when
    /// it was not part of the walk. Python raises `ValueError("You may not
    /// access file {module}/{file_name}")` for an unknown module.
    pub fn get_file(&mut self, module: &str, file_name: &str) -> OdooResult<&mut FileAccessor> {
        let Some(addon) = self.modules.get(module) else {
            return Err(OdooError::internal(format!("You may not access file {module}/{file_name}")));
        };
        let path = addon.join(file_name);
        let key = path.to_string_lossy().to_string();
        if !self.files.contains_key(&key) {
            let addon_parent = addon.parent().map(Path::to_path_buf).unwrap_or_default();
            self.files.insert(key.clone(), FileAccessor::new(path, &addon_parent));
            self.added_files.insert(key.clone());
        }
        Ok(self.files.get_mut(&key).expect("inserted or found above"))
    }

    /// `reset()`: reset the changes in the file manager (drop the files added
    /// through `get_file`, forget the cached contents and dirty flags).
    pub fn reset(&mut self) {
        for key in &self.added_files {
            self.files.shift_remove(key);
        }
        self.added_files.clear();
        for file in self.files.values_mut() {
            file.reset();
        }
    }

    /// `add_to_summary(message)`.
    pub fn add_to_summary(&mut self, message: &str) {
        if !message.is_empty() {
            self.summary.push(message.to_string());
        }
    }

    /// `print_progress(current, total=None, file_name="")`: the percentage on
    /// stderr, overwritten on the same line. A no-op when stdout is not a
    /// terminal (the `sys.stdout.isatty()` check the Python class does at
    /// definition time).
    pub fn print_progress(&self, current: usize, total: Option<usize>, file_name: &str) {
        use std::io::IsTerminal;
        if !std::io::stdout().is_terminal() {
            return;
        }
        // total = total or len(self) or 1
        let total = match total {
            Some(total) if total > 0 => total,
            _ => {
                let len = self.len();
                if len == 0 {
                    1
                } else {
                    len
                }
            }
        };
        eprint!("{}\r", format_progress(current, total, file_name));
    }

    /// `print_summary()`.
    pub fn print_summary(&self) {
        if !self.summary.is_empty() {
            println!("\n{}", self.summary.join("\n"));
        }
    }
}

/// The line `print_progress` writes: `\033[K{current / total:>4.0%} \033[37m{file_name}\033[0m`.
fn format_progress(current: usize, total: usize, file_name: &str) -> String {
    let percent = format!("{:.0}%", current as f64 / total as f64 * 100.0);
    format!("\x1b[K{percent:>4} \x1b[37m{file_name}\x1b[0m")
}

/// The `if` chain of `FileManager._files`: a known extension, no
/// `__pycache__` / `.git` in the path parts, and an actual file.
fn is_available_file(path: &Path) -> bool {
    let Some(extension) = path.extension() else { return false };
    let suffix = format!(".{}", extension.to_string_lossy());
    if !AVAILABLE_EXT.contains(&suffix.as_str()) {
        return false;
    }
    let parts: Vec<String> =
        path.components().map(|component| component.as_os_str().to_string_lossy().to_string()).collect();
    if parts.iter().any(|part| part == "__pycache__" || part == ".git") {
        return false;
    }
    path.is_file()
}

// ---------------------------------------------------------------------------
// The scripts
// ---------------------------------------------------------------------------

/// One script selected by [`migrate`]: its name and path. Python pairs the
/// name with the imported module object; the port has no Python interpreter
/// to import it.
pub struct UpgradeScript {
    pub name: String,
    pub path: PathBuf,
}

/// `ROOT / 'upgrade_code'` — `ROOT` is the odoo package directory
/// (`Path(__file__).parent.parent`), which the port reads from
/// `config.root_path()`.
pub fn upgrade_dir() -> PathBuf {
    odoo::config::config().root_path().join("upgrade_code")
}

/// `get_upgrade_code_scripts(from_version, to_version)`: the scripts of the
/// upgrade_code directory whose version is in the range, sorted by name
/// (upgrade_code.py:193-202). The scripts themselves are Python modules
/// (Python imports them with `importlib`); the port can only discover them.
pub fn get_upgrade_code_scripts(
    upgrade: &Path,
    from_version: Option<&[String]>,
    to_version: Option<&[String]>,
) -> OdooResult<Vec<UpgradeScript>> {
    let mut scripts = Vec::new();
    let mut paths = glob_paths(upgrade, "*.py")?;
    paths.sort();
    for script_path in paths {
        // version = parse_version(script_path.name.partition('-')[0])
        let name = script_path.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_string();
        let version = odoo::parse_version::parse_version(name.split('-').next().unwrap_or_default());
        if let (Some(from), Some(to)) = (from_version, to_version) {
            // if from_version <= version <= to_version
            if !(from <= version.as_slice() && version.as_slice() <= to) {
                continue;
            }
        }
        scripts.push(UpgradeScript { name, path: script_path });
    }
    Ok(scripts)
}

/// The `--script` resolution of `migrate` (upgrade_code.py:214-221): an
/// existing path, or the unique `*<name>*.py` match of the upgrade directory —
/// which must stay inside it (`script_path.relative_to(UPGRADE)`, the
/// safeguard against going up).
pub fn resolve_script(upgrade: &Path, script: &str) -> OdooResult<PathBuf> {
    // script_path = Path(script).absolute()
    let mut script_path = if Path::new(script).is_absolute() {
        PathBuf::from(script)
    } else {
        std::env::current_dir()?.join(script)
    };
    if !script_path.is_file() {
        // candidate_paths = list(UPGRADE.glob(f'*{script.removesuffix(".py")}*.py'))
        let stem = script.strip_suffix(".py").unwrap_or(script);
        let candidates = glob_paths(upgrade, &format!("*{stem}*.py"))?;
        if candidates.len() == 1 {
            script_path = candidates.into_iter().next().expect("one candidate");
        } else {
            // raise FileNotFoundError(script)
            return Err(OdooError::internal(format!("[Errno 2] No such file or directory: '{script}'")));
        }
    }
    if !script_path.starts_with(upgrade) {
        return Err(OdooError::internal(format!(
            "'{}' is not in the subpath of '{}'",
            script_path.display(),
            upgrade.display()
        )));
    }
    Ok(script_path)
}

/// `module.upgrade(file_manager)` (upgrade_code.py:236): run one script over
/// the file manager. The upgrade_code scripts are Python code — they rewrite
/// Python/JS sources between Odoo versions — and the Rust port has no Python
/// interpreter to run them.
fn run_script(_script: &UpgradeScript, _file_manager: &mut FileManager) -> OdooResult<()> {
    todo!("TODO(port): odoo/cli/upgrade_code.py:236 runs a Python script (no interpreter in the port)")
}

/// `migrate(addons_path, glob, from_version=None, to_version=None,
/// script=None, dry_run=False)`: run the scripts over the files of the addons
/// paths and save the changed ones. Returns whether anything changed (the
/// `sys.exit(int(is_dirty))` code).
pub fn migrate(
    addons_path: Vec<String>,
    glob: String,
    from_version: Option<Vec<String>>,
    to_version: Option<Vec<String>>,
    script: Option<String>,
    dry_run: bool,
) -> OdooResult<bool> {
    migrate_in(
        &upgrade_dir(),
        addons_path,
        glob,
        from_version.as_deref(),
        to_version.as_deref(),
        script.as_deref(),
        dry_run,
    )
}

/// [`migrate`] with an injectable upgrade directory (the tests run against a
/// temporary one).
pub fn migrate_in(
    upgrade: &Path,
    addons_path: Vec<String>,
    glob: String,
    from_version: Option<&[String]>,
    to_version: Option<&[String]>,
    script: Option<&str>,
    dry_run: bool,
) -> OdooResult<bool> {
    // The scripts to run: the single --script, or the version range.
    let modules: Vec<UpgradeScript> = match script {
        Some(script) => {
            let script_path = resolve_script(upgrade, script)?;
            let name = script_path.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_string();
            vec![UpgradeScript { name, path: script_path }]
        }
        None => get_upgrade_code_scripts(upgrade, from_version, to_version)?,
    };

    let mut file_manager = FileManager::new(&addons_path, &glob)?;
    for script in &modules {
        file_manager.print_progress(0, None, ""); // 0%
        run_script(script, &mut file_manager)?;
        file_manager.print_progress(file_manager.len(), None, ""); // 100%
    }

    // for file in sorted(file_manager, key=lambda file: str(file.path)):
    let mut paths: Vec<String> = file_manager.files.keys().cloned().collect();
    paths.sort();
    let mut is_dirty = false;
    for path in paths {
        let Some(file) = file_manager.files.get_mut(&path) else { continue };
        if file.dirty {
            is_dirty = true;
            // status = 'deleted' if file.content is None else 'updated'
            let status = if file.content()?.is_none() { "deleted" } else { "updated" };
            println!("{status}: {}", file.path.display());
            if !dry_run {
                file.save()?;
            }
        }
    }
    file_manager.print_summary();
    Ok(is_dirty)
}

// ---------------------------------------------------------------------------
// The command
// ---------------------------------------------------------------------------

/// The options of the `UpgradeCode` parser: the mutually exclusive required
/// `--script` / `--from` group, then `--to`, `--glob`, `--dry-run` and
/// `--addons-path`.
fn upgrade_code_arg_specs() -> Vec<ArgSpec> {
    vec![
        ArgSpec::opt("script", None, "--script", "run this single script"),
        ArgSpec::opt("from_version", None, "--from", "run all scripts starting from this version, inclusive"),
        // The default is parse_version(release.version), i.e. the version of
        // the ported source tree.
        ArgSpec::opt(
            "to_version",
            None,
            "--to",
            "run all scripts until this version, inclusive (default: 20.0+e-20261219)",
        ),
        ArgSpec::opt("glob", None, "--glob", "select the files to rewrite (default: **/*)").with_default("**/*"),
        ArgSpec::flag("dry_run", None, "--dry-run", "list the files that would be re-written, but rewrite none"),
        ArgSpec::opt("addons_path", None, "--addons-path", "specify additional addons paths (separated by commas)"),
    ]
}

/// The `add_mutually_exclusive_group(required=True)` check: exactly one of
/// `--script` / `--from`.
fn check_script_from_group(ns: &Namespace) -> Result<(), String> {
    let script = ns.is_present("script");
    let from = ns.is_present("from_version");
    if script && from {
        return Err("argument --script: not allowed with argument --from".to_string());
    }
    if !script && !from {
        return Err("one of the arguments --script --from is required".to_string());
    }
    Ok(())
}

/// The standalone `--addons-path` type of the Python parser: a comma
/// separated list with the empties dropped (the `lambda` the module installs
/// when `odoo.tools.config` is not available — `config.parse` resolves the
/// same list once the configuration is loaded).
fn parse_addons_path(value: &str) -> Vec<String> {
    value.split(',').filter(|path| !path.is_empty()).map(str::to_string).collect()
}

/// `UpgradeCode.run(cmdargs)`.
pub async fn run(args: Vec<String>) -> i32 {
    match run_upgrade_code(args).await {
        Ok(code) => code,
        // An error the Python source does not catch: an uncaught traceback,
        // the interpreter exits with 1.
        Err(err) => {
            eprintln!("{err}");
            1
        }
    }
}

async fn run_upgrade_code(args: Vec<String>) -> OdooResult<i32> {
    // options = self.parser.parse_args(cmdargs)
    let specs = upgrade_code_arg_specs();
    let options = match parse_args(&specs, &args) {
        Ok(options) => options,
        Err(err) => {
            eprintln!("{err}");
            return Ok(2);
        }
    };
    // the required, mutually exclusive group
    if let Err(message) = check_script_from_group(&options) {
        eprintln!("{message}");
        return Ok(2);
    }

    // --from / --to have `type=parse_version`
    let from_version = options.str("from_version").map(odoo::parse_version::parse_version);
    let to_version = options
        .str("to_version")
        .map(odoo::parse_version::parse_version)
        .unwrap_or_else(|| odoo::parse_version::parse_version(odoo::release::VERSION));
    let glob = options.str("glob").unwrap_or("**/*").to_string();
    let dry_run = options.flag("dry_run");
    let script = options.str("script").map(str::to_string);
    let addons_path = match options.str("addons_path") {
        Some(addons_path) => parse_addons_path(addons_path),
        None => odoo::config::config().addons_path.clone(),
    };

    // The `if initialize_sys_path:` branch — always taken, the port runs
    // inside odoo:
    // config['addons_path'] = options.addons_path
    odoo::config::update_config(|config| config.addons_path = addons_path);
    // initialize_sys_path(); options.addons_path = odoo.addons.__path__
    let addons_path = initialize_sys_path()?;
    if addons_path.is_empty() {
        // self.parser.error("--addons-path is required when used standalone")
        eprintln!("--addons-path is required when used standalone");
        return Ok(2);
    }

    // is_dirty = migrate(**vars(options)); sys.exit(int(is_dirty))
    let is_dirty = migrate(addons_path, glob, from_version, Some(to_version), script, dry_run)?;
    Ok(i32::from(is_dirty))
}

/// `initialize_sys_path()` + `options.addons_path = odoo.addons.__path__`
/// (upgrade_code.py:299-300): the addons discovery of `odoo.modules`, which
/// extends the configured addons path with the default directories and hands
/// the resolved list back.
fn initialize_sys_path() -> OdooResult<Vec<String>> {
    odoo_modules::module::initialize_sys_path();
    // odoo.tools.config['addons_path'] = list(odoo.addons.__path__)
    let addons_path = odoo_modules::module::odoo_addons_path().clone();
    odoo::config::update_config(|config| config.addons_path = addons_path);
    Ok(odoo::config::config().addons_path.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir_unique(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("odoo_cli_upgrade_code_test_{name}_{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, content: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn wildcards_match_within_a_segment() {
        assert!(wildcard_match("*.py", "a.py"));
        assert!(wildcard_match("*", "anything"));
        assert!(!wildcard_match("*.py", "a.js"));
        assert!(wildcard_match("?at", "cat"));
        assert!(!wildcard_match("?at", "at"));
        assert!(wildcard_match("[ab]1", "b1"));
        assert!(!wildcard_match("[!a]1", "a1"));
        assert!(wildcard_match("[!a]1", "b1"));
        assert!(wildcard_match("[a-c]x", "bx"));
        assert!(!wildcard_match("[a-c]x", "dx"));
        assert!(wildcard_match("data*", "database"));
        assert!(wildcard_match("*-00-*.py", "17.5-00-example.py"));
    }

    #[test]
    fn glob_patterns_match_whole_paths() {
        let star_star = vec![GlobSegment::AnyDepth, GlobSegment::Pattern("*".to_string())];
        assert!(glob_match(&star_star, &["a".to_string()]));
        assert!(glob_match(&star_star, &["a".to_string(), "b".to_string(), "c.py".to_string()]));
        assert!(!glob_match(&star_star, &[])); // '**/*' needs at least one part

        let star_py = vec![GlobSegment::Pattern("*.py".to_string())];
        assert!(glob_match(&star_py, &["a.py".to_string()]));
        assert!(!glob_match(&star_py, &["sub".to_string(), "a.py".to_string()]));

        // '**' alone matches everything, at any depth
        let any = vec![GlobSegment::AnyDepth];
        assert!(glob_match(&any, &["deep".to_string(), "x".to_string()]));

        let nested = vec![
            GlobSegment::Pattern("base".to_string()),
            GlobSegment::Pattern("models".to_string()),
            GlobSegment::Pattern("*.py".to_string()),
        ];
        assert!(glob_match(&nested, &["base".to_string(), "models".to_string(), "x.py".to_string()]));
        assert!(!glob_match(&nested, &["base".to_string(), "x.py".to_string()]));
    }

    #[test]
    fn file_walk_respects_extensions_and_exclusions() {
        let root = temp_dir_unique("walk");
        write(&root.join("addon/__manifest__.py"), "{}");
        write(&root.join("addon/models/x.py"), "# code");
        write(&root.join("addon/__pycache__/y.py"), "bytecode");
        write(&root.join("addon/.git/z.js"), "js");
        write(&root.join("addon/static/src/a.js"), "js");
        write(&root.join("addon/i18n/fr.po"), "msgid");
        write(&root.join("addon/notes.txt"), "not rewritten");

        let addons_path = vec![root.to_string_lossy().to_string()];
        let manager = FileManager::new(&addons_path, "**/*").unwrap();
        // __manifest__.py, models/x.py, static/src/a.js, i18n/fr.po — the
        // __pycache__/.git paths and the .txt file are left out
        assert_eq!(manager.len(), 4);
        assert_eq!(manager.get_modules(), vec!["addon".to_string()]);

        // a narrower glob
        let manager = FileManager::new(&addons_path, "**/*.py").unwrap();
        assert_eq!(manager.len(), 2); // __manifest__.py and models/x.py

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn file_accessor_reads_and_tracks_changes() {
        let root = temp_dir_unique("accessor");
        let path = root.join("addon/file.py");
        write(&path, "original");

        let mut file = FileAccessor::new(path.clone(), &root);
        // addon = addon_path / path.relative_to(addon_path).parts[0] — the
        // first component below the addons path (like Python)
        assert_eq!(file.addon, root.join("addon"));
        assert_eq!(file.content().unwrap().as_deref(), Some("original"));
        assert!(!file.dirty);

        // setting the same value changes nothing
        file.set_content(Some("original".to_string())).unwrap();
        assert!(!file.dirty);

        file.set_content(Some("rewritten".to_string())).unwrap();
        assert!(file.dirty);
        assert_eq!(file.content().unwrap().as_deref(), Some("rewritten"));

        // reset() forgets the change: the file is re-read from disk
        file.reset();
        assert!(!file.dirty);
        assert_eq!(file.content().unwrap().as_deref(), Some("original"));

        // save() writes the dirty content back to disk
        file.set_content(Some("rewritten".to_string())).unwrap();
        file.save().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "rewritten");

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn file_accessor_can_delete_files() {
        let root = temp_dir_unique("delete");
        let path = root.join("addon/old.py");
        write(&path, "to remove");

        let mut file = FileAccessor::new(path.clone(), &root.join("addon"));
        file.set_content(None).unwrap();
        assert!(file.dirty);
        // status = 'deleted' if file.content is None
        assert!(file.content().unwrap().is_none());
        file.save().unwrap();
        assert!(!path.exists());

        // a missing file simply reads as None
        let mut missing = FileAccessor::new(root.join("addon/gone.py"), &root.join("addon"));
        assert!(missing.content().unwrap().is_none());

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn get_file_creates_and_reset_removes() {
        let root = temp_dir_unique("get_file");
        write(&root.join("base/__manifest__.py"), "{}");
        write(&root.join("base/models/a.py"), "a");

        let addons_path = vec![root.to_string_lossy().to_string()];
        let mut manager = FileManager::new(&addons_path, "**/*.py").unwrap();

        // an unknown module
        let err = manager.get_file("nope", "x.py").unwrap_err().to_string();
        assert_eq!(err, "You may not access file nope/x.py");

        // a new file inside a known module: created on demand
        let file = manager.get_file("base", "models/new.py").unwrap();
        assert!(file.content().unwrap().is_none());
        assert_eq!(manager.len(), 3);

        // reset() drops the added files and forgets the changes
        manager.reset();
        assert_eq!(manager.len(), 2);
        let file = manager.get_file("base", "models/a.py").unwrap();
        assert_eq!(file.content().unwrap().as_deref(), Some("a"));

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn scripts_are_discovered_and_filtered_by_version() {
        let upgrade = temp_dir_unique("scripts");
        write(&upgrade.join("17.5-00-example.py"), "def upgrade(fm): pass");
        write(&upgrade.join("18.1-00-sql-constraint.py"), "def upgrade(fm): pass");
        write(&upgrade.join("20.0-00-search-date-filters.py"), "def upgrade(fm): pass");
        write(&upgrade.join("owl3-migration.py"), "def upgrade(fm): pass");
        write(&upgrade.join("tools_etree.py"), "import lxml"); // no '-' in the name
        write(&upgrade.join("readme.txt"), "not a script");

        let from = odoo::parse_version::parse_version("17.0");
        let to = odoo::parse_version::parse_version("19.0");
        let scripts = get_upgrade_code_scripts(&upgrade, Some(&from), Some(&to)).unwrap();
        // sorted, in range; the unversioned names sort below every 17.x
        assert_eq!(
            scripts.iter().map(|script| &script.name).collect::<Vec<_>>(),
            vec!["17.5-00-example.py", "18.1-00-sql-constraint.py"]
        );

        // a wider range picks the 20.0 script
        let to = odoo::parse_version::parse_version("20.0");
        let scripts = get_upgrade_code_scripts(&upgrade, Some(&from), Some(&to)).unwrap();
        assert_eq!(scripts.len(), 3);

        // without a range everything .py is listed
        assert_eq!(get_upgrade_code_scripts(&upgrade, None, None).unwrap().len(), 5);

        std::fs::remove_dir_all(&upgrade).unwrap();
    }

    #[test]
    fn script_arguments_are_resolved() {
        let upgrade = temp_dir_unique("resolve");
        write(&upgrade.join("17.5-00-example.py"), "def upgrade(fm): pass");
        write(&upgrade.join("17.5-01-tree-to-list.py"), "def upgrade(fm): pass");

        // a partial name matching exactly one script
        let resolved = resolve_script(&upgrade, "tree").unwrap();
        assert_eq!(resolved, upgrade.join("17.5-01-tree-to-list.py"));

        // an absolute path inside the upgrade directory
        let resolved = resolve_script(&upgrade, &upgrade.join("17.5-00-example.py").to_string_lossy()).unwrap();
        assert_eq!(resolved, upgrade.join("17.5-00-example.py"));

        // an ambiguous partial name
        let err = resolve_script(&upgrade, "17.5").unwrap_err().to_string();
        assert_eq!(err, "[Errno 2] No such file or directory: '17.5'");

        // nothing matches
        let err = resolve_script(&upgrade, "nope").unwrap_err().to_string();
        assert_eq!(err, "[Errno 2] No such file or directory: 'nope'");

        // a file outside the upgrade directory: the relative_to safeguard
        let outside = temp_dir_unique("outside");
        let outside_file = outside.join("evil.py");
        write(&outside_file, "nope");
        let err = resolve_script(&upgrade, &outside_file.to_string_lossy()).unwrap_err().to_string();
        assert!(err.contains("is not in the subpath of"), "{err}");

        std::fs::remove_dir_all(&upgrade).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }

    #[test]
    fn script_and_from_are_mutually_exclusive_and_required() {
        let parse = |items: &[&str]| {
            let argv: Vec<String> = items.iter().map(|s| s.to_string()).collect();
            parse_args(&upgrade_code_arg_specs(), &argv)
        };
        // both given
        let ns = parse(&["--script", "x", "--from", "17.0"]).unwrap();
        assert_eq!(
            check_script_from_group(&ns).unwrap_err(),
            "argument --script: not allowed with argument --from"
        );
        // none given
        let ns = parse(&["--to", "18.0"]).unwrap();
        assert_eq!(check_script_from_group(&ns).unwrap_err(), "one of the arguments --script --from is required");
        // exactly one
        let ns = parse(&["--script", "x"]).unwrap();
        assert!(check_script_from_group(&ns).is_ok());
        let ns = parse(&["--from", "17.0"]).unwrap();
        assert!(check_script_from_group(&ns).is_ok());

        // unknown arguments are errors (parse_args is strict)
        assert!(parse(&["--script", "x", "--nope"]).is_err());
    }

    #[test]
    fn versions_are_parsed_from_the_options() {
        let parse = |items: &[&str]| {
            let argv: Vec<String> = items.iter().map(|s| s.to_string()).collect();
            parse_args(&upgrade_code_arg_specs(), &argv).unwrap()
        };
        // --to defaults to the release version, --from stays absent
        let options = parse(&["--script", "x"]);
        assert_eq!(options.str("from_version"), None);
        assert_eq!(options.str("to_version"), None);
        assert_eq!(options.str("glob"), Some("**/*"));
        assert!(!options.flag("dry_run"));

        let options = parse(&["--from", "17.0", "--to", "19.2", "--glob", "**/*.py", "--dry-run"]);
        assert_eq!(options.str("from_version"), Some("17.0"));
        assert_eq!(options.str("to_version"), Some("19.2"));
        assert_eq!(options.str("glob"), Some("**/*.py"));
        assert!(options.flag("dry_run"));
        // the parsed versions compare like the Python tuples
        assert!(odoo::parse_version::parse_version("17.0") <= odoo::parse_version::parse_version("18.1"));
    }

    #[test]
    fn addons_paths_are_comma_separated() {
        assert_eq!(parse_addons_path("a,b"), vec!["a".to_string(), "b".to_string()]);
        // the empties are dropped, like the Python lambda does
        assert_eq!(parse_addons_path("a,,b,"), vec!["a".to_string(), "b".to_string()]);
        assert!(parse_addons_path("").is_empty());
    }

    #[test]
    fn progress_lines_look_like_the_python_ones() {
        // print(f'\033[K{current / total:>4.0%} \033[37m{file_name}\033[0m', end='\r')
        assert_eq!(
            format_progress(5, 10, "x.py"),
            "\x1b[K 50% \x1b[37mx.py\x1b[0m"
        );
        assert_eq!(format_progress(0, 10, ""), "\x1b[K  0% \x1b[37m\x1b[0m");
        assert_eq!(format_progress(1, 3, "f.py"), "\x1b[K 33% \x1b[37mf.py\x1b[0m");
        assert_eq!(format_progress(10, 10, "f.py"), "\x1b[K100% \x1b[37mf.py\x1b[0m");
    }

    #[test]
    fn migrate_without_scripts_changes_nothing() {
        let upgrade = temp_dir_unique("migrate");
        let addons = temp_dir_unique("migrate_addons");
        write(&addons.join("base/__manifest__.py"), "{}");
        write(&addons.join("base/models/a.py"), "a");

        // a version range selecting no script: no todo, no change
        let from = odoo::parse_version::parse_version("21.0");
        let to = odoo::parse_version::parse_version("22.0");
        let is_dirty = migrate_in(
            &upgrade,
            vec![addons.to_string_lossy().to_string()],
            "**/*".to_string(),
            Some(&from),
            Some(&to),
            None,
            false,
        )
        .unwrap();
        assert!(!is_dirty);

        std::fs::remove_dir_all(&upgrade).unwrap();
        std::fs::remove_dir_all(&addons).unwrap();
    }

    #[test]
    fn summaries_are_collected_and_printed() {
        let mut manager = FileManager {
            addons_path: Vec::new(),
            glob: "**/*".to_string(),
            modules: IndexMap::new(),
            files: IndexMap::new(),
            added_files: BTreeSet::new(),
            summary: Vec::new(),
        };
        manager.add_to_summary("");
        assert!(manager.summary.is_empty());
        manager.add_to_summary("one");
        manager.add_to_summary("two");
        assert_eq!(manager.summary, vec!["one".to_string(), "two".to_string()]);
    }
}
