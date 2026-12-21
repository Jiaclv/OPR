//! Port of `odoo/modules/migration.py` (unit: modules-loading): the migration
//! scripts of the modules.
//!
//! Migrations files must be python files containing a ``migrate(cr,
//! installed_version)`` function. These files must respect a directory tree
//! structure: A 'migrations' folder which contains a folder by version.
//! Version can be 'module' version or 'server.module' version (in this case,
//! the files will only be processed by this version of the server). Python
//! file names must start by ``pre-`` or ``post-`` and will be executed,
//! respectively, before and after the module initialisation. ``end-`` scripts
//! are run after all modules have been updated.
//!
//! A special folder named ``0.0.0`` can contain scripts that will be run on
//! any version change. In `pre` stage, ``0.0.0`` scripts are run first, while
//! in ``post`` and ``end``, they are run last.
//!
//! Deviations from the Python source (also in the unit status file):
//! - `_get_files` and `migrate_module` read
//!   `Registry(self.cr.dbname)._force_upgrade_scripts` in the Python source;
//!   the `Registry` of unit orm-registry does not expose that set, so
//!   [`MigrationManager::new`] takes it as an explicit argument (the loading
//!   threads the set of the registry being loaded, which is the same registry
//!   during a load).
//! - the Python manager keeps `self.graph`; the port reads it once in
//!   [`MigrationManager::new`] (`_get_files`), the manager does not need it
//!   afterwards.
//! - `exec_script` imports and runs a Python module (`load_script`); there is
//!   no Python interpreter in the Rust port, so it keeps its signature and
//!   the file-type check only (see the status file).

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::time::Instant;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::config::options::glob_path;
use odoo::parse_version::parse_version;
use odoo::prelude::*;
use odoo::release;
use odoo::sql_db::Cursor;
use odoo_tools::misc;

use crate::module::odoo_upgrade_path;
use crate::module_graph::{ModuleGraph, ModuleNode};

/// `_logger = logging.getLogger(__name__)`
const LOGGER: &str = "odoo.modules.migration";

/// `VERSION_RE` (migration.py:32): a migration version is an optional Odoo
/// version prefix followed by 2 or 3 parts (`0.0.0` included).
static VERSION_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r"^",
        // Optional prefix with Odoo version
        r"(",
        // 6.1
        r"(6\.1|",
        // "x.0" version, with x >= 6
        r"[6-9]\.0|",
        // multi digits "x.0" versions
        r"[1-9][0-9]+\.0|",
        // x.saas~y, where x >= 7 and x <= 10
        r"(7|8|9|10)\.saas~[1-9][0-9]*|",
        // saas~x.y, where x >= 11 and y between 1 and 9
        r"saas~(1[1-9]|[2-9][0-9]+)\.[1-9]",
        r")\.)?",
        // After Odoo version we allow precisely 2 or 3 parts
        // note this will also allow 0.0.0 which has a special meaning
        r"[0-9]+\.[0-9]+(\.[0-9]+)?",
        r"$",
    ))
    .expect("VERSION_RE must compile")
});

/// `stage: typing.Literal['pre', 'post', 'end']` — the enum makes the
/// `assert stage in ('pre', 'post', 'end')` of `migrate_module`
/// unrepresentable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// scripts run before the module initialisation (`pre-*.py`)
    Pre,
    /// scripts run after the module initialisation (`post-*.py`)
    Post,
    /// scripts run after all modules have been updated (`end-*.py`)
    End,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Pre => "pre",
            Stage::Post => "post",
            Stage::End => "end",
        }
    }
}

/// `self.migrations[pkg.name]`: the migration scripts of one module — the
/// `migrations/` folder (`module`), the `upgrades/` folder
/// (`module_upgrades`) and the `odoo.upgrade` directories (`upgrade`), each
/// a `{version: [files]}` mapping.
#[derive(Clone, Debug, Default)]
pub struct ModuleScripts {
    /// `<module>/migrations/<version>/*.py`
    module: IndexMap<String, Vec<String>>,
    /// `<module>/upgrades/<version>/*.py`
    module_upgrades: IndexMap<String, Vec<String>>,
    /// `<upgrade path>/<module>/<version>/*.py` (a `defaultdict(list)` in
    /// Python: several upgrade paths merge into the same version)
    upgrade: IndexMap<String, Vec<String>>,
}

impl ModuleScripts {
    /// The three script mappings, in the insertion order of the Python dict
    /// (`module`, `module_upgrades`, `upgrade`).
    fn script_versions(&self) -> impl Iterator<Item = (&String, &Vec<String>)> {
        self.module.iter().chain(self.module_upgrades.iter()).chain(self.upgrade.iter())
    }
}

/// Manages the migration of modules (`MigrationManager`).
pub struct MigrationManager {
    /// Python `self.cr`.
    cr: Cursor,
    /// Python `self.migrations` (`defaultdict(dict)` keyed by module name).
    migrations: HashMap<String, ModuleScripts>,
    /// Python reads `Registry(self.cr.dbname)._force_upgrade_scripts` in
    /// `_get_files` and `migrate_module`; the port takes the set from the
    /// loading registry's bookkeeping (see [`crate::loading::LoadingState`]).
    force_upgrade_scripts: BTreeSet<String>,
}

impl MigrationManager {
    /// `MigrationManager(cr, graph)` (migration.py:92). Python keeps the
    /// graph for `_get_files`; the port reads it once here. The
    /// `_force_upgrade_scripts` set is threaded instead of looked up on the
    /// registry (see the module comment).
    pub fn new(
        cr: Cursor,
        graph: &ModuleGraph,
        force_upgrade_scripts: &BTreeSet<String>,
    ) -> OdooResult<MigrationManager> {
        let mut manager = MigrationManager {
            cr,
            migrations: HashMap::new(),
            force_upgrade_scripts: force_upgrade_scripts.clone(),
        };
        manager._get_files(graph)?;
        Ok(manager)
    }

    /// `_get_files` (migration.py:98): collect the migration scripts of every
    /// module of the graph that is upgraded or forced.
    fn _get_files(&mut self, graph: &ModuleGraph) -> OdooResult<()> {
        for pkg in graph.iter()? {
            // if pkg.load_state != 'to upgrade' and pkg.name not in
            // Registry(self.cr.dbname)._force_upgrade_scripts: continue
            if pkg.load_state != "to upgrade" && !self.force_upgrade_scripts.contains(&pkg.name) {
                continue;
            }

            let module_name = pkg.name.as_str();
            let module = get_scripts(&check_path(&format!("{module_name}/migrations"))?)?;
            let module_upgrades = get_scripts(&check_path(&format!("{module_name}/upgrades"))?)?;

            let mut upgrade: IndexMap<String, Vec<String>> = IndexMap::new();
            for path in upgrade_paths(module_name) {
                for (version, scripts) in get_scripts(&path)? {
                    upgrade.entry(version).or_default().extend(scripts);
                }
            }
            self.migrations
                .insert(module_name.to_string(), ModuleScripts { module, module_upgrades, upgrade });
        }
        Ok(())
    }

    /// `migrate_module(pkg, stage)` (migration.py:150): run the migration
    /// scripts of ``pkg`` for ``stage``.
    pub fn migrate_module(&self, pkg: &ModuleNode, stage: Stage) -> OdooResult<()> {
        // assert stage in ('pre', 'post', 'end') — the Stage enum makes it
        // unrepresentable.
        if pkg.load_state != "to upgrade" && !self.force_upgrade_scripts.contains(&pkg.name) {
            return Ok(());
        }

        // `self.migrations[pkg.name]` — a `defaultdict(dict)` in Python: a
        // module without scripts migrates nothing.
        let scripts = self.migrations.get(&pkg.name).cloned().unwrap_or_default();
        let installed_version = pkg.load_version.clone().unwrap_or_default();
        let current_version = convert_version(&manifest_version(pkg)?);

        let t0 = Instant::now();
        let mut maxversion: Option<String> = None;
        for version in migration_versions(&scripts, stage) {
            if version_in_range(&version, &installed_version, &current_version) {
                for pyfile in migration_files(&scripts, &version, stage) {
                    exec_script(&self.cr, &installed_version, &pyfile, &pkg.name, stage, Some(&version))?;
                    maxversion = Some(version.clone());
                }
            }
        }
        if let Some(maxversion) = maxversion {
            let elapsed = t0.elapsed().as_secs_f64();
            let mark = format!("{}.{}", pkg.name, stage.as_str());
            // `_logger.getChild(mark).log(RUNBOT if elapsed > 20 else INFO,
            // ...)` — the port maps the RUNBOT level to INFO (odoo::netsvc).
            log::info!(target: LOGGER, "{mark} from {installed_version} to {maxversion} in {elapsed:.3} seconds");
        }
        Ok(())
    }
}

/// `pkg.manifest['version']` (a `KeyError` when the module has no manifest).
fn manifest_version(pkg: &ModuleNode) -> OdooResult<String> {
    pkg.manifest
        .as_ref()
        .map(|addon| addon.manifest.version.clone())
        .ok_or_else(|| OdooError::internal(format!("KeyError: 'version' (module {} has no manifest)", pkg.name)))
}

/// `_get_upgrade_path(pkg)`: the `odoo.upgrade.__path__` entries holding a
/// folder for the module.
fn upgrade_paths(module_name: &str) -> Vec<String> {
    odoo_upgrade_path()
        .iter()
        .map(|path| Path::new(path).join(module_name))
        .filter(|upgrade_path| upgrade_path.exists())
        .map(|upgrade_path| upgrade_path.to_string_lossy().into_owned())
        .collect()
}

/// `check_path(path)` (migration.py:128): `tools.file_path(path)`, or `''`
/// when the file does not exist (Python catches `FileNotFoundError`; the
/// Rust `file_path` reports it with a "File not found" message).
fn check_path(path: &str) -> OdooResult<String> {
    match misc::file_path(path, &[], &[], true) {
        Ok(found) => Ok(found.to_string_lossy().into_owned()),
        // except FileNotFoundError: return ''
        Err(OdooError::Internal(message)) if message.starts_with("File not found") => Ok(String::new()),
        Err(error) => Err(error),
    }
}

/// `_verify_upgrade_version(path, version)` (migration.py:105).
fn verify_upgrade_version(path: &str, version: &str) -> bool {
    let full_path = Path::new(path).join(version);
    if !full_path.is_dir() {
        return false;
    }

    if version == "tests" {
        return false;
    }

    if !VERSION_RE.is_match(version) {
        log::warn!(target: LOGGER, "Invalid version for upgrade script {:?}", full_path.to_string_lossy());
        return false;
    }

    true
}

/// `get_scripts(path)` (migration.py:119): the `*.py` scripts per version
/// folder of ``path``. Python iterates `os.listdir(path)`, whose order is
/// arbitrary; the versions are ordered again by [`migration_versions`].
fn get_scripts(path: &str) -> OdooResult<IndexMap<String, Vec<String>>> {
    if path.is_empty() {
        return Ok(IndexMap::new());
    }
    let mut versions: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(path)? {
        versions.push(entry?.file_name().to_string_lossy().into_owned());
    }
    let mut scripts = IndexMap::new();
    for version in versions {
        if verify_upgrade_version(path, &version) {
            // glob.glob(opj(path, version, '*.py')) — glob patterns use '/',
            // not the Windows separator
            let pattern = Path::new(path)
                .join(&version)
                .join("*.py")
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            let files: Vec<String> = glob_path(&pattern).map(|file| file.to_string_lossy().into_owned()).collect();
            scripts.insert(version, files);
        }
    }
    Ok(scripts)
}

/// `convert_version` (migration.py:155): a version with more than two dots
/// already contains the server version (see `VERSION_RE`); the others are
/// prefixed with the server serie.
fn convert_version(version: &str) -> String {
    if version == "0.0.0" {
        return version.to_string();
    }
    if version.matches('.').count() > 2 {
        return version.to_string();
    }
    format!("{}.{}", release::major_version(), version)
}

/// `_get_migration_versions(pkg, stage)` (migration.py:162): the versions
/// holding scripts, sorted by `parse_version(convert_version(k))`; `0.0.0`
/// runs first in `pre`, last otherwise.
fn migration_versions(scripts: &ModuleScripts, stage: Stage) -> Vec<String> {
    // sorted({ver: None for lv in self.migrations[pkg.name].values()
    //         for ver, lf in lv.items() if lf}, key=...) — the dict keeps the
    // first occurrence of every version and skips the empty file lists
    let mut versions: Vec<String> = Vec::new();
    for (version, files) in scripts.script_versions() {
        if !files.is_empty() && !versions.contains(version) {
            versions.push(version.clone());
        }
    }
    versions.sort_by_key(|version| parse_version(&convert_version(version)));
    if let Some(position) = versions.iter().position(|version| version == "0.0.0") {
        // reorder versions
        versions.remove(position);
        if stage == Stage::Pre {
            versions.insert(0, "0.0.0".to_string());
        } else {
            versions.push("0.0.0".to_string());
        }
    }
    versions
}

/// `_get_migration_files(pkg, version, stage)` (migration.py:178): the
/// migration script files of ``version`` whose basename starts with
/// ``{stage}-``, sorted by basename.
fn migration_files(scripts: &ModuleScripts, version: &str, stage: Stage) -> Vec<String> {
    let prefix = format!("{}-", stage.as_str());
    let mut files: Vec<String> = Vec::new();
    for by_version in [&scripts.module, &scripts.module_upgrades, &scripts.upgrade] {
        for file in by_version.get(version).into_iter().flatten() {
            let is_stage_file = Path::new(file)
                .file_name()
                .and_then(|name| name.to_str())
                .map_or(false, |name| name.starts_with(&prefix));
            if is_stage_file {
                files.push(file.clone());
            }
        }
    }
    // sorted(..., key=os.path.basename)
    files.sort_by_key(|file| {
        Path::new(file).file_name().and_then(|name| name.to_str()).unwrap_or_default().to_string()
    });
    files
}

/// The `compare(version)` closure of `migrate_module` (migration.py:197):
/// whether the scripts of ``version`` must run for a module moving from
/// ``installed_version`` to ``current_version`` (already converted).
fn version_in_range(version: &str, installed_version: &str, current_version: &str) -> bool {
    let parsed_installed_version = parse_version(installed_version);
    let current_version_parsed = parse_version(current_version);
    if version == "0.0.0" && parsed_installed_version < current_version_parsed {
        return true;
    }

    let full_version = convert_version(version);
    let majorless_version = version != full_version;

    if majorless_version {
        // We should not re-execute major-less scripts when upgrading to a new
        // Odoo version: a module in `9.0.2.0` should not re-execute a `2.0`
        // script when upgrading to `10.0.2.0`. In which case we must compare
        // just the module version: `parsed[2:] < parse(full)[2:] <= current[2:]`.
        let installed_tail = version_tail(&parsed_installed_version);
        let full_tail = version_tail(&parse_version(&full_version));
        let current_tail = version_tail(&current_version_parsed);
        return installed_tail < full_tail && full_tail <= current_tail;
    }

    parsed_installed_version < parse_version(&full_version) && parse_version(&full_version) <= current_version_parsed
}

/// `parsed[2:]`: everything from the third part on (an empty list when the
/// version has fewer parts, like the Python slice).
fn version_tail(parsed: &[String]) -> Vec<String> {
    let mut tail = parsed.to_vec();
    if tail.len() >= 2 {
        tail.drain(..2);
    } else {
        tail.clear();
    }
    tail
}

/// The parameter names a migration script's `migrate` function may use
/// (`VALID_MIGRATE_PARAMS = list(itertools.product(['cr', '_cr'],
/// ['version', '_version']))`, migration.py:233). The validation runs on the
/// imported Python module, which the port cannot load; kept for reference.
pub const VALID_MIGRATE_PARAMS: [(&str, &str); 4] =
    [("cr", "version"), ("cr", "_version"), ("_cr", "version"), ("_cr", "_version")];

/// `exec_script(cr, installed_version, pyfile, addon, stage, version=None)`
/// (migration.py:238): run one migration script. The file-type check is
/// ported; loading and running the script is a `todo!` (Python file).
pub fn exec_script(
    cr: &Cursor,
    installed_version: &str,
    pyfile: &str,
    addon: &str,
    stage: Stage,
    version: Option<&str>,
) -> OdooResult<()> {
    let version = version.unwrap_or(installed_version);
    let fmt_version = match stage {
        Stage::Pre => format!("[>{version}]"),
        Stage::Post => format!("[{version}>]"),
        Stage::End => format!("[${version}]"),
    };
    let path = Path::new(pyfile);
    // name, ext = os.path.splitext(os.path.basename(pyfile))
    let name = path.file_stem().and_then(|name| name.to_str()).unwrap_or_default().to_string();
    let ext = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| format!(".{ext}"))
        .unwrap_or_default();
    if !ext.eq_ignore_ascii_case(".py") {
        return Ok(());
    }
    // Python then loads the script with
    // `load_script(pyfile, f"odoo.upgrade.{addon}.{version}.{name}")`,
    // checks that it has a `migrate(cr, installed_version)` function whose
    // signature is one of `VALID_MIGRATE_PARAMS` (raising ImportError /
    // AttributeError / TypeError otherwise), logs
    // `'module {addon}: Running upgrade {fmt_version} {name}'` and runs
    // `mod.migrate(cr, installed_version)`. Migration scripts are Python
    // modules and the Rust port has no interpreter.
    let _ = (cr, addon, fmt_version, name);
    todo!("TODO(port): migration.py:249 uses odoo.modules.module.load_script — migration scripts are Python files (no Rust interpreter)");
}

// ---------------------------------------------------------------------------
// Tests (no database)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_re_accepts_odoo_and_module_versions() {
        // plain module versions (2 or 3 parts)
        for valid in ["1.0", "2.0", "0.0.0", "9.0.1.1", "1.2.3", "10.1"] {
            assert!(VERSION_RE.is_match(valid), "{valid}");
        }
        // with an Odoo version prefix
        for valid in
            ["6.1.0", "9.0.1.1", "20.0.1.0", "20.0.1", "9.saas~3.1.0", "10.saas~12.2.1", "saas~11.1.2.0", "saas~12.3.1.9"]
        {
            assert!(VERSION_RE.is_match(valid), "{valid}");
        }
        // a saas~ version needs at least `saas~x.y.a.b`: the prefix already
        // consumes `saas~x.y.`
        for invalid in
            ["tests", "1", "1.0.0.0", "saas~10.1.0", "5.saas~2.1.0", "saas~11.1.0", "saas~12.3.1", "x.1.0", ""]
        {
            assert!(!VERSION_RE.is_match(invalid), "{invalid}");
        }
    }

    #[test]
    fn convert_version_prefixes_the_serie() {
        // 0.0.0 is kept as is
        assert_eq!(convert_version("0.0.0"), "0.0.0");
        // a version with more than two dots already has the server version
        assert_eq!(convert_version("20.0.1.0.1"), "20.0.1.0.1");
        assert_eq!(convert_version("9.0.1.1"), "9.0.1.1");
        // major-less versions are prefixed with the serie
        assert_eq!(convert_version("1.0"), format!("{}.1.0", release::major_version()));
        assert_eq!(convert_version("2.0.1"), format!("{}.2.0.1", release::major_version()));
    }

    fn scripts(module: IndexMap<String, Vec<String>>, upgrade: IndexMap<String, Vec<String>>) -> ModuleScripts {
        ModuleScripts { module, module_upgrades: IndexMap::new(), upgrade }
    }

    #[test]
    fn migration_versions_are_sorted_and_zero_is_reordered() {
        let module = IndexMap::from([
            ("2.0".to_string(), vec!["pre-a.py".to_string()]),
            ("1.0".to_string(), vec!["pre-b.py".to_string()]),
        ]);
        let upgrade = IndexMap::from([
            ("0.0.0".to_string(), vec!["end-invariants.py".to_string()]),
            ("30.0.1.0".to_string(), vec!["pre-x.py".to_string()]),
            ("empty".to_string(), Vec::new()), // no file: not a version
        ]);
        let scripts = scripts(module, upgrade);

        // sorted by convert_version: 0.0.0 < 1.0 (serie.1.0) < 2.0 < 30.0.1.0
        // in `post` and `end`, 0.0.0 runs last
        let end = migration_versions(&scripts, Stage::End);
        assert_eq!(end, vec!["1.0", "2.0", "30.0.1.0", "0.0.0"]);
        assert_eq!(migration_versions(&scripts, Stage::Post), vec!["1.0", "2.0", "30.0.1.0", "0.0.0"]);
        // in `pre`, 0.0.0 runs first
        assert_eq!(migration_versions(&scripts, Stage::Pre), vec!["0.0.0", "1.0", "2.0", "30.0.1.0"]);
        // a module without scripts has no versions
        assert!(migration_versions(&ModuleScripts::default(), Stage::Pre).is_empty());
    }

    #[test]
    fn migration_files_filter_by_stage_and_sort_by_basename() {
        let module = IndexMap::from([(
            "1.0".to_string(),
            vec![
                "pre-update_table_y.py".to_string(),
                "pre-update_table_x.py".to_string(),
                "post-create_plop_records.py".to_string(),
                "README.txt".to_string(),
            ],
        )]);
        let upgrade = IndexMap::from([(
            "1.0".to_string(),
            vec!["pre-upgrade_path_script.py".to_string(), "end-cleanup.py".to_string()],
        )]);
        let scripts = scripts(module, upgrade);

        // sorted by basename, both sources merged
        assert_eq!(
            migration_files(&scripts, "1.0", Stage::Pre),
            vec![
                "pre-update_table_x.py".to_string(),
                "pre-update_table_y.py".to_string(),
                "pre-upgrade_path_script.py".to_string(),
            ]
        );
        assert_eq!(migration_files(&scripts, "1.0", Stage::Post), vec!["post-create_plop_records.py".to_string()]);
        assert_eq!(migration_files(&scripts, "1.0", Stage::End), vec!["end-cleanup.py".to_string()]);
        // a version without scripts
        assert!(migration_files(&scripts, "2.0", Stage::Pre).is_empty());
    }

    #[test]
    fn versions_in_range_match_the_python_compare() {
        let serie = release::major_version();
        let current = format!("{serie}.2.0");

        // 0.0.0 runs on any version change, but not when the module is
        // already at the current version
        assert!(version_in_range("0.0.0", "20.0.1.0", &current));
        assert!(!version_in_range("0.0.0", &current, &current));

        // a major-less version strictly between the module versions runs;
        // one that is already installed does not run again
        assert!(version_in_range("1.5", "20.0.1.0", &current));
        assert!(version_in_range("2.0", "20.0.1.0", &current));
        assert!(!version_in_range("2.0", "20.0.2.0", &current)); // installed: already run
        assert!(!version_in_range("3.0", "20.0.1.0", &current)); // never released here

        // upgrading the module to the next Odoo version does not re-run its
        // major-less scripts (`9.0.2.0` -> `10.0.2.0` keeps `2.0` silent)
        let next_serie = format!("21.0.2.0");
        assert!(!version_in_range("2.0", "20.0.2.0", &next_serie));
        assert!(version_in_range("2.0", "20.0.1.0", &next_serie));
    }

    #[test]
    fn version_tail_slices_from_the_third_part() {
        // the module-version tail of a `server.module` version
        let parsed = parse_version("9.0.2.0");
        assert_eq!(version_tail(&parsed), version_tail(&parse_version("20.0.2.0")));
        // fewer than three parts: an empty tail, like the Python slice
        let short = parse_version("1.0");
        assert!(version_tail(&short).is_empty());
    }

    #[test]
    fn valid_migrate_params_is_the_parameter_product() {
        // VALID_MIGRATE_PARAMS = list(itertools.product(['cr', '_cr'],
        //                                               ['version', '_version']))
        let mut expected: Vec<(&str, &str)> = Vec::new();
        for cr in ["cr", "_cr"] {
            for version in ["version", "_version"] {
                expected.push((cr, version));
            }
        }
        assert_eq!(VALID_MIGRATE_PARAMS.to_vec(), expected);
    }

    #[test]
    fn exec_script_skips_non_python_files() {
        // the extension check happens before the script is loaded
        let cr = Cursor::detached("migration_test");
        exec_script(&cr, "1.0", "README.txt", "base", Stage::Pre, None).unwrap();
        exec_script(&cr, "1.0", "post-data.json", "base", Stage::Post, None).unwrap();
        // a file without extension
        exec_script(&cr, "1.0", "migrations/1.0/noext", "base", Stage::End, None).unwrap();
    }

    #[test]
    fn get_scripts_collects_valid_version_folders() {
        let dir = tempfile::tempdir().unwrap();
        let migrations = dir.path().join("migrations");
        for version in ["1.0", "20.0.1.0", "tests", "bogus"] {
            std::fs::create_dir_all(migrations.join(version)).unwrap();
        }
        std::fs::write(migrations.join("1.0").join("pre-a.py"), b"# a").unwrap();
        std::fs::write(migrations.join("1.0").join("post-b.py"), b"# b").unwrap();
        std::fs::write(migrations.join("1.0").join("README.txt"), b"# readme").unwrap();
        std::fs::write(migrations.join("20.0.1.0").join("end-c.py"), b"# c").unwrap();
        // the "tests" folder is skipped even with scripts
        std::fs::write(migrations.join("tests").join("pre-t.py"), b"# t").unwrap();
        // an invalid version folder is skipped with a warning
        std::fs::write(migrations.join("bogus").join("pre-b.py"), b"# b").unwrap();

        let path = migrations.to_string_lossy().into_owned();
        let scripts = get_scripts(&path).unwrap();
        assert_eq!(scripts.len(), 2, "{scripts:?}");
        let one = scripts.get("1.0").unwrap();
        // the glob matches only *.py files
        assert_eq!(one.len(), 2, "{one:?}");
        assert!(scripts.contains_key("20.0.1.0"));
        assert!(!scripts.contains_key("tests"));
        assert!(!scripts.contains_key("bogus"));
        // an empty path yields no scripts
        assert!(get_scripts("").unwrap().is_empty());
    }

    #[test]
    fn check_path_resolves_through_the_addons_paths() {
        use crate::module::tests::{AddonsPathGuard, FS_TESTS_LOCK};
        let _lock = FS_TESTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let addons_dir = tempfile::tempdir().unwrap();
        let _guard = AddonsPathGuard::push(addons_dir.path());
        let migrations = addons_dir.path().join("zz_cp_fs_test").join("migrations");
        std::fs::create_dir_all(&migrations).unwrap();

        // a module path resolves through the addons paths, like the Python
        // `tools.file_path` (existing paths come back absolute)
        let found = check_path("zz_cp_fs_test/migrations").unwrap();
        assert!(Path::new(&found).is_absolute(), "{found}");
        assert!(Path::new(&found).exists(), "{found}");
        // a missing path yields the empty string, like the Python except
        assert_eq!(check_path("zz_cp_fs_test/nowhere").unwrap(), "");
    }
}
