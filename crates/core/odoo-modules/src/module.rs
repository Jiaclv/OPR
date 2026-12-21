//! Port of `odoo/modules/module.py` (unit: modules-graph): utility functions
//! to manage module manifest files and discovery.
//!
//! The Python `Manifest` class (module.py:178-382) maps onto two pieces:
//! - the normalized manifest data is `odoo_orm::addon::Manifest` — its
//!   `from_manifest_dict` is the normalization part of `_load_manifest`, and
//!   it already lives in the ORM crate (unit orm-core);
//! - the file-system / configuration lookups are the free functions of this
//!   module (`manifest_from_path`, `manifest_for_addon`,
//!   `manifest_get_from_addons`, `all_addon_manifests`, `manifest_addons_path`,
//!   `manifest_description`, `manifest_version`, `manifest_icon`,
//!   `manifest_static_path`, `manifest_get_translations`,
//!   `manifest_check_dependencies`), carried by [`AddonManifest`], which adds
//!   the module path the ORM struct does not keep. The unit status file lists
//!   which `Manifest` method each one should be attached to at integration.
//!
//! Python-specific machinery with no Rust counterpart (`UpgradeHook`, the
//! `sys.modules` aliases and the meta-path hook of `initialize_sys_path`,
//! `load_script`'s Python module import, the `packaging`/`importlib.metadata`
//! lookup of `check_python_external_dependency`) is listed in the unit status
//! file.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io::Read as _;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use indexmap::IndexMap;
use once_cell::sync::Lazy;

use odoo::config;
use odoo::prelude::*;
use odoo::release;
use odoo_tools::cloc::{py_literal_eval, PyLiteral};
use odoo_tools::misc;

use odoo_orm::addon::{AddonDef, Manifest};

// The Python source re-exports these from odoo.modules.module; they live in
// the ORM crate (do not redefine them here).
pub use odoo_orm::addon::{adapt_version, default_manifest};

/// `MODULE_NAME_RE.match(name)` with `MODULE_NAME_RE = re.compile(r'^\w{1,256}$')`:
/// 1 to 256 unicode word characters (letters, digits, underscore). The regex
/// crate refuses to compile the 256-fold repetition of the unicode `\w`
/// class (`CompiledTooBig`), so the match is spelled out.
pub fn is_module_name(name: &str) -> bool {
    let count = name.chars().count();
    (1..=256).contains(&count) && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// `MANIFEST_NAMES = ['__manifest__.py']`
pub const MANIFEST_NAMES: [&str; 1] = ["__manifest__.py"];

/// `README = ['README.rst', 'README.md', 'README.txt', 'README']`
pub const README: [&str; 4] = ["README.rst", "README.md", "README.txt", "README"];

// `TYPED_FIELD_DEFINITION_RE` (module.py:103) is only used by
// `load_openerp_module` to explain a circular-import `AttributeError` of the
// Python import system; it comes back with that function's port (see the
// status file).

// ---------------------------------------------------------------------------
// The addons paths (`odoo.addons.__path__` / `odoo.upgrade.__path__`)
// ---------------------------------------------------------------------------

/// Python `odoo.addons.__path__`: the addons directories searched by
/// [`manifest_get_from_addons`] and [`all_addon_manifests`], seeded with
/// `config.addons_base_dir()` (the odoo package's own addons directory, which
/// the Python namespace package carries from the start) and extended by
/// [`initialize_sys_path`].
pub fn odoo_addons_path() -> std::sync::MutexGuard<'static, Vec<String>> {
    static ADDONS_PATHS: Lazy<Mutex<Vec<String>>> = Lazy::new(|| {
        Mutex::new(vec![config::config().addons_base_dir().to_string_lossy().into_owned()])
    });
    // a panicked holder leaves the list consistent enough to recover from
    ADDONS_PATHS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Python `odoo.upgrade.__path__`: the upgrade script directories, seeded
/// with the `odoo/upgrade` package directory and extended by
/// [`initialize_sys_path`].
pub fn odoo_upgrade_path() -> std::sync::MutexGuard<'static, Vec<String>> {
    static UPGRADE_PATHS: Lazy<Mutex<Vec<String>>> = Lazy::new(|| {
        Mutex::new(vec![config::config().root_path().join("upgrade").to_string_lossy().into_owned()])
    });
    // a panicked holder leaves the list consistent enough to recover from
    UPGRADE_PATHS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `os.access(path, os.R_OK)`: the path exists and is statable. On Windows
/// there is no read-permission bit to query; this is the practical
/// equivalent of Python's check there.
fn is_readable(path: &str) -> bool {
    std::fs::metadata(path).is_ok()
}

/// Setup the addons path ``odoo.addons.__path__`` with various defaults
/// and explicit directories.
///
/// The parts of the Python function that exist only for the import system
/// (the `odoo.addons.base.maintenance` alias modules, the `UpgradeHook`
/// meta-path finder and the `_path_finder` freeze, module.py:163-175) have no
/// Rust counterpart and are not ported; see the unit status file.
pub fn initialize_sys_path() {
    let cfg = config::config();
    {
        let mut paths = odoo_addons_path();
        let candidates = [
            vec![cfg.addons_data_dir().to_string_lossy().into_owned()],
            cfg.addons_path.clone(),
            vec![cfg.addons_community_dir().to_string_lossy().into_owned()],
        ]
        .concat();
        for path in candidates {
            if is_readable(&path) && !paths.contains(&path) {
                paths.push(path);
            }
        }
    }

    // hook odoo.upgrade on upgrade-path
    let legacy_upgrade_path = cfg.addons_base_dir().join("base/maintenance/migrations");
    let upgrade_candidates: Vec<String> = if cfg.upgrade_path.is_empty() {
        vec![legacy_upgrade_path.to_string_lossy().into_owned()]
    } else {
        cfg.upgrade_path.clone()
    };
    let mut upgrade_paths = odoo_upgrade_path();
    for up in upgrade_candidates {
        if !upgrade_paths.contains(&up) {
            upgrade_paths.push(up);
        }
    }

    // Python guards the import-system setup with
    // `if not getattr(initialize_sys_path, 'called', False)`; there is nothing
    // left to guard here.
}

// ---------------------------------------------------------------------------
// The manifest of a module
// ---------------------------------------------------------------------------

/// Python `Manifest` (module.py:178): the manifest data of a module as this
/// port carries it — the absolute module directory path plus the normalized
/// manifest data ([`Manifest`], the counterpart of `_load_manifest`'s result
/// dict). The derived keys of the Python mapping (`description`, `icon`,
/// `addons_path`, `version`, `static_path`) are the free functions taking an
/// `&AddonManifest`.
#[derive(Clone, Debug)]
pub struct AddonManifest {
    /// Python: `self.path` — the absolute path of the module directory.
    pub path: String,
    /// Python: `self.__manifest_cached` — the parsed and validated manifest
    /// data from the file.
    pub manifest: Manifest,
    /// The manifest's own `name` key — the module display name (Python
    /// `info['name']`): the normalized [`Manifest`] carries the *technical*
    /// name in its `name` field and drops the key from `extra`, so the port
    /// keeps it here (`db.initialize` writes it as the `shortdesc`).
    pub display_name: Option<Value>,
}

impl AddonManifest {
    /// `Manifest.__init__(path=..., manifest_content=...)` (module.py:182)
    /// followed by the `__manifest_cached` normalization. The Python class
    /// normalizes lazily, on the first key access; the port normalizes right
    /// away, so an invalid manifest surfaces when the module is found instead
    /// of when a key is first read (`ModuleNode.__init__` and every other
    /// consumer read the content immediately anyway; see the status file).
    fn new(path: &str, manifest_content: &Object) -> OdooResult<AddonManifest> {
        // assert os.path.isabs(path), "path of module must be absolute"
        if !Path::new(path).is_absolute() {
            return Err(OdooError::internal("path of module must be absolute"));
        }
        // _, self.name = os.path.split(path)
        let name = match Path::new(path).file_name().and_then(|name| name.to_str()) {
            Some(name) => name.to_string(),
            None => return Err(OdooError::internal(format!("Invalid module name: {path}"))),
        };
        if !is_module_name(&name) {
            // Python raises FileNotFoundError
            return Err(OdooError::internal(format!("Invalid module name: {name}")));
        }
        let manifest = load_manifest(&name, manifest_content)?;
        Ok(AddonManifest {
            path: path.to_string(),
            manifest,
            display_name: manifest_content.get("name").cloned(),
        })
    }

    /// Python `self.name`: the technical name of the addon.
    pub fn name(&self) -> &str {
        &self.manifest.name
    }

    /// Python `__getitem__(key)` (module.py:282): the derived keys come from
    /// the properties, the other keys from the parsed manifest. A missing key
    /// raises, like Python's `KeyError`.
    pub fn get(&self, key: &str) -> OdooResult<Value> {
        match key {
            "description" => Ok(Value::from(manifest_description(self)?)),
            "icon" => Ok(Value::from(manifest_icon(self)?)),
            "addons_path" => Ok(Value::from(manifest_addons_path(self))),
            "version" => Ok(Value::from(self.manifest.version.clone())),
            "static_path" => Ok(manifest_static_path(self).map(Value::from).unwrap_or(null)),
            _ => self
                .manifest
                .raw_value(key)
                .cloned()
                .ok_or_else(|| OdooError::internal(format!("KeyError: {}", Value::from(key).py_repr()))),
        }
    }

    /// Python `raw_value(key)` (module.py:287): the parsed value of the
    /// manifest, or `None` when the key is missing.
    pub fn raw_value(&self, key: &str) -> Option<Value> {
        self.manifest.raw_value(key).cloned()
    }
}

impl fmt::Display for AddonManifest {
    /// Python `__repr__`: `Manifest(name)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Manifest({})", self.name())
    }
}

/// Open and read a manifest / README file (`tools.file_open(...)` + `f.read()`).
fn read_manifest_file(name: &str) -> OdooResult<String> {
    let mut file = misc::file_open(name, "r", &[], &[])?;
    let mut content = String::new();
    file.read_to_string(&mut content)?;
    Ok(content)
}

/// Convert the `PyLiteral` of a parsed `__manifest__.py` into an [`Object`]
/// (Python: the dict `ast.literal_eval` returns). Manifest keys are strings
/// in every real manifest; anything else is an error.
fn py_literal_to_object(literal: &PyLiteral) -> OdooResult<Object> {
    let PyLiteral::Dict(pairs) = literal else {
        return Err(OdooError::internal(format!("a manifest must be a dict, got {literal:?}")));
    };
    let mut object = Object::new();
    for (key, value) in pairs {
        let Some(key) = key.as_str() else {
            return Err(OdooError::internal(format!("manifest keys must be strings, got {key:?}")));
        };
        object.insert(key.to_string(), py_literal_to_value(value));
    }
    Ok(object)
}

/// `PyLiteral` → `Value` (all of `ast.literal_eval`'s shapes).
fn py_literal_to_value(literal: &PyLiteral) -> Value {
    match literal {
        PyLiteral::Str(s) => Value::from(s.clone()),
        PyLiteral::Bytes(b) => Value::binary(b.clone()),
        PyLiteral::Int(i) => Value::from(*i),
        PyLiteral::Float(f) => Value::from(*f),
        PyLiteral::Bool(b) => Value::from(*b),
        PyLiteral::None => null,
        PyLiteral::List(items) => Value::from(items.iter().map(py_literal_to_value).collect::<Vec<_>>()),
        PyLiteral::Tuple(items) => Value::Tuple(items.iter().map(py_literal_to_value).collect()),
        PyLiteral::Set(items) => Value::from(items.iter().map(py_literal_to_value).collect::<Vec<_>>()),
        PyLiteral::Dict(pairs) => {
            // string keys only (see py_literal_to_object)
            let mut object = Object::new();
            for (key, value) in pairs {
                if let Some(key) = key.as_str() {
                    object.insert(key.to_string(), py_literal_to_value(value));
                }
            }
            Value::from(object)
        }
    }
}

/// `Manifest._from_path(path, env=None)` (module.py:353): given a path, read
/// the manifest file.
pub fn manifest_from_path(path: &str) -> OdooResult<Option<AddonManifest>> {
    for manifest_name in MANIFEST_NAMES {
        let full_path = Path::new(path).join(manifest_name);
        let content = match read_manifest_file(&full_path.to_string_lossy()) {
            Ok(content) => content,
            // except OSError: pass
            Err(_) => continue,
        };
        let literal = match py_literal_eval(&content) {
            Ok(literal) => literal,
            // except Exception: not a parseable manifest, try the next name
            Err(_) => {
                log::debug!("Failed to parse the manifest file at {path:?}");
                continue;
            }
        };
        let manifest_content = py_literal_to_object(&literal)?;
        return AddonManifest::new(path, &manifest_content).map(Some);
    }
    Ok(None)
}

/// The `lru_cache(10_000)` of `_get_manifest_from_addons`: a bounded map that
/// is cleared wholesale when it grows past the bound (the Python LRU evicts
/// single entries; only the bound is reproduced).
static MANIFEST_CACHE: Lazy<Mutex<HashMap<String, Option<AddonManifest>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
const MANIFEST_CACHE_SIZE: usize = 10_000;

/// `Manifest._get_manifest_from_addons(module)` (module.py:329): get the
/// module's manifest from a name. Searching only in addons paths.
fn manifest_get_from_addons(module: &str) -> OdooResult<Option<AddonManifest>> {
    if let Some(cached) = MANIFEST_CACHE.lock().unwrap().get(module) {
        return Ok(cached.clone());
    }
    let mut found: Option<AddonManifest> = None;
    for adp in odoo_addons_path().iter() {
        let candidate = manifest_from_path(&Path::new(adp).join(module).to_string_lossy())?;
        if candidate.is_some() {
            found = candidate;
            break;
        }
    }
    let mut cache = MANIFEST_CACHE.lock().unwrap();
    if cache.len() >= MANIFEST_CACHE_SIZE {
        cache.clear();
    }
    cache.insert(module.to_string(), found.clone());
    Ok(found)
}

/// `Manifest.for_addon(module_name, display_warning=True)` (module.py:337):
/// get the module's manifest from a name.
///
/// `display_warning`: log a warning if the module is not found.
pub fn manifest_for_addon(module_name: &str, display_warning: bool) -> OdooResult<Option<AddonManifest>> {
    if !is_module_name(module_name) {
        // invalid module name
        return Ok(None);
    }
    if let Some(manifest) = manifest_get_from_addons(module_name)? {
        return Ok(Some(manifest));
    }
    if display_warning {
        log::warn!("module {module_name}: manifest not found");
    }
    Ok(None)
}

/// `Manifest.all_addon_manifests()` (module.py:368): read all manifests in
/// the addons paths, sorted by module name.
pub fn all_addon_manifests() -> OdooResult<Vec<AddonManifest>> {
    let mut modules: IndexMap<String, AddonManifest> = IndexMap::new();
    for adp in odoo_addons_path().iter() {
        let entries = match std::fs::read_dir(adp) {
            Ok(entries) => entries,
            Err(_) => {
                log::warn!("addons path is not a directory: {adp}");
                continue;
            }
        };
        for entry in entries {
            let entry = entry?;
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if modules.contains_key(&file_name) {
                continue;
            }
            if let Some(manifest) = manifest_from_path(&Path::new(adp).join(&file_name).to_string_lossy())? {
                // assert file_name == mod.name
                debug_assert_eq!(file_name, manifest.name(), "manifest directory and name differ");
                modules.insert(file_name, manifest);
            }
        }
    }
    let mut manifests: Vec<AddonManifest> = modules.into_values().collect();
    manifests.sort_by(|a, b| a.name().cmp(b.name()));
    Ok(manifests)
}

/// `Manifest.addons_path` (module.py:193): the directory the module lives in.
pub fn manifest_addons_path(addon: &AddonManifest) -> String {
    // parent_path, name = os.path.split(self.path)
    Path::new(&addon.path)
        .parent()
        .map(|parent| parent.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `Manifest.description` (module.py:204): the description of the module,
/// defaulting to the README file.
pub fn manifest_description(addon: &AddonManifest) -> OdooResult<String> {
    if let Some(desc) = addon.manifest.raw_value("description").filter(|desc| desc.is_truthy()) {
        return Ok(desc.to_string());
    }
    for file_name in README {
        let full_path = Path::new(&addon.path).join(file_name);
        match read_manifest_file(&full_path.to_string_lossy()) {
            Ok(content) => return Ok(content),
            // except OSError: pass
            Err(_) => {}
        }
    }
    Ok(String::new())
}

/// `Manifest.version` (module.py:217): the adapted version of the module.
/// Python falls back on `adapt_version('1.0')` when the manifest has no
/// usable version; the normalization ([`load_manifest`]) already adapted it,
/// or kept the raw one for a not-installable module.
pub fn manifest_version(addon: &AddonManifest) -> String {
    addon.manifest.version.clone()
}

/// `Manifest.icon` (module.py:224).
pub fn manifest_icon(addon: &AddonManifest) -> OdooResult<String> {
    get_module_icon(addon.name())
}

/// `Manifest.static_path` (module.py:228): `<module path>/static` when the
/// module is installable or ships assets and the directory exists.
pub fn manifest_static_path(addon: &AddonManifest) -> Option<String> {
    let static_path = Path::new(&addon.path).join("static");
    let has_assets = addon.manifest.raw_value("assets").map_or(false, Value::is_truthy);
    if (addon.manifest.installable || has_assets) && static_path.is_dir() {
        return Some(static_path.to_string_lossy().into_owned());
    }
    None
}

/// `Manifest.get_translations(langs)` (module.py:236): get manifest
/// translations for multiple languages.
///
/// Returns a dictionary mapping field names to dictionaries of language codes
/// to translated strings (e.g. `description` -> `fr_FR` -> `Description en
/// français`). Parsing is cached per PO path to reuse work across related
/// locales, e.g. `fr_BE` and `fr_FR` can share `fr.po`.
///
/// Python caches per `Manifest` instance (`self.__manifest_translations`);
/// the port caches per process ([`MANIFEST_TRANSLATIONS`]) because the
/// `AddonManifest` values are rebuilt on every lookup (see the status file).
pub fn manifest_get_translations(
    addon: &AddonManifest,
    langs: &[String],
) -> OdooResult<IndexMap<String, IndexMap<String, String>>> {
    let name = addon.name();
    let reference_to_field: IndexMap<String, &str> = IndexMap::from([
        (format!("model:ir.module.module,description:base.module_{name}"), "description"),
        (format!("model:ir.module.module,shortdesc:base.module_{name}"), "shortdesc"),
        (format!("model:ir.module.module,summary:base.module_{name}"), "summary"),
    ]);
    let mut translations_by_field: IndexMap<String, IndexMap<String, String>> = IndexMap::new();

    // for lang in dict.fromkeys(langs): deduplicate, keep the order
    let mut seen: HashSet<&String> = HashSet::new();
    for lang in langs {
        if !seen.insert(lang) {
            continue;
        }
        for po_path in crate::translate_io::get_po_paths(name, lang) {
            let po_translations = {
                let mut cache = manifest_translations_cache();
                match cache.get(&po_path) {
                    Some(cached) => cached.clone(),
                    None => {
                        let references: Vec<String> = reference_to_field.keys().cloned().collect();
                        let refs = crate::translate_io::code::get_translations_for_references(
                            &po_path,
                            &references,
                        )?;
                        let mut po_translations: IndexMap<String, String> = IndexMap::new();
                        for (reference, ref_translations) in refs {
                            let field_name = reference_to_field.get(&reference).ok_or_else(|| {
                                OdooError::internal(format!(
                                    "KeyError: {reference:?} in the manifest references"
                                ))
                            })?;
                            // po_translations[field_name] = list(ref_translations.values())[-1]
                            let msgstr = ref_translations.values().next_back().cloned().ok_or_else(
                                || OdooError::internal("an empty translation entry"),
                            )?;
                            po_translations.insert(field_name.to_string(), msgstr);
                        }
                        cache.insert(po_path.clone(), po_translations.clone());
                        po_translations
                    }
                }
            };
            if po_translations.is_empty() {
                continue;
            }
            for (field_name, msgstr) in po_translations {
                translations_by_field.entry(field_name).or_default().insert(lang.clone(), msgstr);
            }
        }
    }

    Ok(translations_by_field)
}

/// The per-PO-path cache of `Manifest.__manifest_translations` (see
/// [`manifest_get_translations`]).
fn manifest_translations_cache()
-> MutexGuard<'static, IndexMap<String, IndexMap<String, String>>> {
    static MANIFEST_TRANSLATIONS: Lazy<Mutex<IndexMap<String, IndexMap<String, String>>>> =
        Lazy::new(|| Mutex::new(IndexMap::new()));
    MANIFEST_TRANSLATIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `Manifest.check_manifest_dependencies()` (module.py:297): check that the
/// dependencies of the manifest are available.
///
/// - Checking for external python dependencies
/// - Checking binaries are available in PATH
///
/// On missing dependencies, raise an error.
pub fn manifest_check_dependencies(addon: &AddonManifest) -> OdooResult<()> {
    let Some(depends) = addon.manifest.raw_value("external_dependencies").filter(|v| v.is_truthy()) else {
        return Ok(());
    };
    let empty: Vec<Value> = Vec::new();
    for pydep in depends.get("python").and_then(Value::as_array).unwrap_or(&empty) {
        check_python_external_dependency(&pydep.to_string())?;
    }

    for binary in depends.get("bin").and_then(Value::as_array).unwrap_or(&empty) {
        // try: tools.find_in_path(binary) except OSError
        if misc::find_in_path(&binary.to_string()).is_err() {
            return Err(missing_dependency("Unable to find {dependency!r} in path", &binary.to_string()));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Module discovery helpers
// ---------------------------------------------------------------------------

/// `get_module_path(module, display_warning=True)` (module.py:385): return
/// the path of the given module.
///
/// Search the addons paths and return the first path where the given
/// module is found. If downloaded is True, return the default addons
/// path if nothing else is found.
pub fn get_module_path(module: &str, display_warning: bool) -> OdooResult<Option<String>> {
    let manifest = manifest_for_addon(module, display_warning)?;
    Ok(manifest.map(|manifest| manifest.path))
}

/// `get_resource_from_path(path)` (module.py:398): tries to extract the
/// module name and the resource's relative path out of an absolute resource
/// path.
///
/// If operation is successful, returns a tuple containing the module name,
/// the relative path to the resource using '/' as filesystem separator[1] and
/// the same relative path using os.path.sep separators.
///
/// [1] same convention as the resource path declaration in manifests
pub fn get_resource_from_path(path: &str) -> Option<(String, String, String)> {
    // sorted(odoo.addons.__path__, key=len, reverse=True)
    let mut sorted_paths = odoo_addons_path().clone();
    sorted_paths.sort_by_key(|adpath| std::cmp::Reverse(adpath.len()));
    let sep = std::path::MAIN_SEPARATOR;
    let mut resource: Option<String> = None;
    for adpath in sorted_paths {
        // force trailing separator (os.path.join(adpath, ""))
        let adpath = format!("{}{}", adpath.trim_end_matches(sep), sep);
        // os.path.commonprefix([adpath, path]) == adpath
        if path.starts_with(&adpath) {
            // resource = path.replace(adpath, "", 1)
            resource = Some(path[adpath.len()..].to_string());
            break;
        }
    }

    let resource = resource?;
    let mut relative: Vec<&str> = resource.split(sep).collect();
    // `if not relative[0]: relative.pop(0)`
    if relative.first().map_or(false, |part| part.is_empty()) {
        relative.remove(0);
    }
    let module = relative.remove(0);
    Some((module.to_string(), relative.join("/"), relative.join(&sep.to_string())))
}

/// `get_module_icon(module)` (module.py:431): get the path to the module's
/// icon. Invalid module names are accepted.
pub fn get_module_icon(module: &str) -> OdooResult<String> {
    let manifest = manifest_for_addon(module, false)?;
    // Python: `if manifest and 'icon' in manifest.__dict__` — the cached
    // property value; the property recomputes the same value here.
    let mut fpath = String::new();
    if let Some(manifest) = &manifest {
        // fpath = manifest.raw_value('icon') or ''; fpath = fpath.lstrip('/')
        fpath = manifest
            .raw_value("icon")
            .filter(|icon| icon.is_truthy())
            .map(|icon| icon.to_string())
            .unwrap_or_default()
            .trim_start_matches('/')
            .to_string();
    }
    if fpath.is_empty() {
        fpath = format!("{module}/static/description/icon.png");
    }
    // try: tools.file_path(fpath); return "/" + fpath
    // except FileNotFoundError
    match misc::file_path(&fpath, &[], &[], true) {
        Ok(_) => Ok(format!("/{fpath}")),
        Err(_) => Ok("/base/static/description/icon.png".to_string()),
    }
}

/// `_load_manifest(module, manifest_content)` (module.py:450): load and
/// validate the module manifest.
///
/// Return a new dictionary with cleaned and validated keys. The key/value
/// normalization itself is `Manifest::from_manifest_dict` in the ORM crate;
/// this function adds the version-compatibility part of `_load_manifest`
/// that the ORM struct does not do (an invalid version raises when the
/// manifest is installable, and an incompatible version downgrades
/// `installable`).
pub fn load_manifest(module: &str, manifest_content: &Object) -> OdooResult<Manifest> {
    let raw_version = manifest_content
        .get("version")
        .map(|version| version.to_string())
        .unwrap_or_else(|| "1.0".to_string());
    let installable = manifest_content.get("installable").map(Value::is_truthy).unwrap_or(true);
    let mut manifest = match adapt_version(&raw_version) {
        Ok(_) => Manifest::from_manifest_dict(module, manifest_content)?,
        Err(_) if installable => {
            // Python: raise ValueError(f"Module {module}: invalid manifest") from e
            return Err(OdooError::internal(format!("Module {module}: invalid manifest")));
        }
        Err(_) => {
            // not installable: Python keeps the raw version and continues;
            // neutralize the version for the normalization and restore it
            let mut neutralized = manifest_content.clone();
            neutralized.insert("version".into(), Value::from("1.0"));
            let mut manifest = Manifest::from_manifest_dict(module, &neutralized)?;
            manifest.version = raw_version;
            manifest
        }
    };
    if manifest.installable && !check_version(&manifest.version, false)? {
        log::warn!("The module {module} has an incompatible version, setting installable=False");
        manifest.installable = false;
    }
    Ok(manifest)
}

/// `get_manifest(module, mod_path=None)` (module.py:507): get the module
/// manifest.
///
/// `mod_path`: the optional path to the module on the file-system. If not
/// set, it is determined by scanning the addons-paths. `None` stands for the
/// empty dict the Python version returns when the manifest was not found.
pub fn get_manifest(module: &str, mod_path: Option<&str>) -> OdooResult<Option<AddonManifest>> {
    let manifest = match mod_path {
        Some(mod_path) => {
            let manifest = manifest_from_path(mod_path)?;
            if let Some(manifest) = &manifest {
                if manifest.name() != module {
                    return Err(OdooError::internal(format!(
                        "Invalid path for module {module}: {mod_path}"
                    )));
                }
            }
            manifest
        }
        None => manifest_for_addon(module, false)?,
    };
    Ok(manifest)
}

/// The linked addon crates, discovered by name. Python imports
/// `odoo.addons.<module>` through the import system; the Rust server links
/// the addon crates and hands out their `AddonDef`s through this hook, set
/// once at server start. `odoo-modules` cannot depend on the addons registry
/// crate (it depends on every addon crate, which in turn depends on the
/// modules machinery), so the server installs it with
/// [`set_addon_registry`] — the same cut as the module loader hook of the
/// ORM (`odoo_orm::addon::set_module_loader`).
pub type AddonRegistry = fn() -> Vec<AddonDef>;

/// The installed addon registry hook ([`set_addon_registry`]). A plain lock
/// instead of a `OnceLock` so the tests can install a hook and restore the
/// previous state afterwards (see the module loader hook for the `OnceLock`
/// variant used at server start).
static ADDON_REGISTRY: Lazy<Mutex<Option<AddonRegistry>>> = Lazy::new(|| Mutex::new(None));

/// `set_addon_registry(f)`: install the addon registry hook, once at server
/// start. Re-installing replaces the previous hook (the tests restore the
/// state they found).
pub fn set_addon_registry(f: AddonRegistry) {
    *ADDON_REGISTRY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(f);
}

/// Remove the installed addon registry (the tests restore the state they
/// found); returns the removed one.
pub fn take_addon_registry() -> Option<AddonRegistry> {
    ADDON_REGISTRY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

/// `addon_registry()`: the addons of the installed registry hook; an error
/// when the server did not install one.
pub fn addon_registry() -> OdooResult<Vec<AddonDef>> {
    let hook = ADDON_REGISTRY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .copied();
    let hook =
        hook.ok_or_else(|| OdooError::internal("no addon registry installed (set_addon_registry)"))?;
    Ok(hook())
}

/// The modules [`load_openerp_module`] already loaded (Python: the
/// `odoo.addons.<name>` entries of `sys.modules`).
static LOADED_OPENERP_MODULES: Lazy<Mutex<HashSet<String>>> = Lazy::new(|| Mutex::new(HashSet::new()));

fn loaded_openerp_modules() -> MutexGuard<'static, HashSet<String>> {
    LOADED_OPENERP_MODULES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// `load_openerp_module(module_name)` (module.py:527): load an OpenERP
/// module, if not already loaded.
///
/// This loads the module and registers all of its models. In Python this
/// imports `odoo.addons.<module_name>` and runs its manifest's `post_load`
/// hook; in the Rust port an addon is a linked crate exporting
/// `addon() -> AddonDef`, found through [`addon_registry`].
pub fn load_openerp_module(module_name: &str) -> OdooResult<()> {
    let qualname = format!("odoo.addons.{module_name}");
    if loaded_openerp_modules().contains(&qualname) {
        return Ok(());
    }

    // __import__(qualname): find the linked addon; a missing one fails like
    // the Python ImportError (critical log, then raise)
    let addons = addon_registry()?;
    let Some(addon) = addons.iter().find(|addon| addon.name == module_name) else {
        log::error!("Couldn't load module {module_name}");
        return Err(OdooError::internal(format!("No module named {qualname:?}")));
    };
    // the import succeeded: register the module (Python sys.modules)
    loaded_openerp_modules().insert(qualname);

    // Call the module's post-load hook. This can be done before any model or
    // data has been initialized. This is ok as the post-load hook is for
    // server-wide (instead of registry-specific) functionalities.
    // manifest = Manifest.for_addon(module_name)
    // if post_load := manifest.get('post_load'):
    //     getattr(sys.modules[qualname], post_load)()
    if let Some(post_load) = addon.manifest.raw_value("post_load").filter(|hook| hook.is_truthy()) {
        let post_load = post_load.as_str().unwrap_or_default().to_string();
        // `AddonHooks` carries pre_init/post_init/uninstall but no post_load
        // field yet (unit odoo-orm)
        todo!(
            "TODO(port): module.py:548 runs the post_load function {post_load:?} of \
             addon {module_name} (needs a post_load field on odoo_orm::addon::AddonHooks)"
        );
    }
    Ok(())
}

/// `get_modules()` (module.py:573): get the list of module names that can be
/// loaded.
pub fn get_modules() -> OdooResult<Vec<String>> {
    Ok(all_addon_manifests()?.iter().map(|manifest| manifest.name().to_string()).collect())
}

/// `check_version(version, should_raise=True)` (module.py:598): check that
/// the version is in a valid format for the current release.
pub fn check_version(version: &str, should_raise: bool) -> OdooResult<bool> {
    let version = adapt_version(version)?;
    let serie = release::major_version();
    if version.starts_with(&format!("{serie}.")) {
        return Ok(true);
    }
    if should_raise {
        return Err(OdooError::internal(format!(
            "Invalid version {version:?}. Modules should have a version in format \
             `x.y`, `x.y.z`, `{serie}.x.y` or `{serie}.x.y.z`."
        )));
    }
    Ok(false)
}

/// Python `MissingDependency(msg_template, dependency)` (module.py:611): the
/// message template is formatted with the dependency (`{dependency}` plain,
/// `{dependency!r}` with Python's repr). `OdooError` has one variant per
/// exception family; a plain `Exception` becomes an internal error carrying
/// the dependency in its message.
pub fn missing_dependency(msg_template: &str, dependency: &str) -> OdooError {
    let repr = Value::from(dependency).py_repr();
    let message = msg_template
        .replace("{dependency!r}", &repr)
        .replace("{dependency}", dependency);
    OdooError::internal(message)
}

/// `check_python_external_dependency(pydep)` (module.py:617).
pub fn check_python_external_dependency(pydep: &str) -> OdooResult<()> {
    // Python parses the requirement with packaging.Requirement and looks the
    // installed version up with importlib.metadata; the Rust server has no
    // Python runtime to query.
    let _ = pydep;
    todo!("TODO(port): module.py:617 needs packaging.Requirement + importlib.metadata (no Rust equivalent)")
}

// Python's `load_script(path, module_name)` (module.py:646) imports and
// executes a Python script through importlib; there is no Python runtime in
// the Rust port — see the status file ("Dropped").

// ---------------------------------------------------------------------------
// Tests (no database)
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::path::PathBuf;

    /// The file-system tests of this unit mutate the global configuration
    /// (`config.addons_path`) and the addons-path global; they are serialized
    /// with this lock (also taken by the neutralize.rs tests).
    pub(crate) static FS_TESTS_LOCK: Mutex<()> = Mutex::new(());

    /// Add `dir` to `odoo.addons.__path__` (as Python tests do) and to
    /// `config.addons_path` (which `tools.file_path` searches in the Rust
    /// port), and restore both afterwards.
    pub(crate) struct AddonsPathGuard(String);

    impl AddonsPathGuard {
        pub(crate) fn push(dir: &Path) -> AddonsPathGuard {
            let dir_string = dir.to_string_lossy().into_owned();
            odoo_addons_path().push(dir_string.clone());
            let dir_clone = dir_string.clone();
            config::update_config(move |cfg| cfg.addons_path.push(dir_clone));
            AddonsPathGuard(dir_string)
        }
    }

    impl Drop for AddonsPathGuard {
        fn drop(&mut self) {
            let dir = self.0.clone();
            let mut paths = odoo_addons_path();
            paths.retain(|path| path != &dir);
            drop(paths);
            config::update_config(move |cfg| cfg.addons_path.retain(|path| path != &dir));
        }
    }

    /// Write a manifest file into `dir/<module>/__manifest__.py` and return
    /// the module directory.
    fn make_module(dir: &Path, module: &str, manifest: &str) -> PathBuf {
        let module_dir = dir.join(module);
        std::fs::create_dir_all(&module_dir).unwrap();
        std::fs::write(module_dir.join("__manifest__.py"), manifest).unwrap();
        module_dir
    }

    #[test]
    fn module_name_re() {
        // ^\w{1,256}$
        for valid in ["a", "sale", "test_sale_1", "sale_management", "_private"] {
            assert!(is_module_name(valid), "{valid}");
        }
        let max_name = "a".repeat(256);
        assert!(is_module_name(&max_name));
        let too_long = "a".repeat(257);
        for invalid in ["", "sale-mod", "sale mod", "sale.mod", "/sale", &too_long] {
            assert!(!is_module_name(invalid), "{invalid}");
        }
    }

    #[test]
    fn check_version_formats() {
        // valid formats for the current release
        assert!(check_version("20.0.1.0", true).unwrap());
        assert!(check_version("20.0.1", true).unwrap());
        assert!(check_version("1.0", true).unwrap()); // adapted to the serie
        assert!(check_version("1.2.3", true).unwrap());
        // an older serie fails
        assert!(!check_version("19.0.1.0", false).unwrap());
        assert!(check_version("19.0.1.0", true).is_err());
        // a malformed version raises in adapt_version either way
        assert!(check_version("1", false).is_err());
        let message = check_version("19.0.1.0", true).unwrap_err().to_string();
        assert!(message.contains("Invalid version"), "{message}");
        assert!(message.contains("20.0.x.y"), "{message}");
    }

    #[test]
    fn load_manifest_normalization() {
        // a minimal manifest: missing author/license default with a warning,
        // empty depends become ['base'], version adapted to the serie
        let manifest = load_manifest("sale_test", &Object::new()).unwrap();
        assert_eq!(manifest.name, "sale_test");
        assert_eq!(manifest.depends, vec!["base".to_string()]);
        assert_eq!(manifest.license.as_deref(), Some("LGPL-3"));
        assert!(manifest.version.starts_with(&format!("{}.", release::major_version())));
        assert!(manifest.installable);

        // 'depends': [] is the hack prevented except for base
        let mut content = Object::new();
        content.insert("depends".into(), v!([]));
        let manifest = load_manifest("sale_test", &content).unwrap();
        assert_eq!(manifest.depends, vec!["base".to_string()]);

        // base itself depends on nothing
        let manifest = load_manifest("base", &Object::new()).unwrap();
        assert_eq!(manifest.depends, Vec::<String>::new());
    }

    #[test]
    fn load_manifest_invalid_version() {
        let mut content = Object::new();
        content.insert("version".into(), v!("1"));
        // installable (the default): the invalid manifest raises
        let error = load_manifest("sale_test", &content).unwrap_err();
        assert_eq!(error.to_string(), "Module sale_test: invalid manifest");

        // not installable: the raw version is kept, no error
        content.insert("installable".into(), v!(false));
        let manifest = load_manifest("sale_test", &content).unwrap();
        assert!(!manifest.installable);
        assert_eq!(manifest.version, "1");

        // an incompatible version downgrades installable=False
        let mut content = Object::new();
        content.insert("version".into(), v!("19.0.1.0"));
        let manifest = load_manifest("sale_test", &content).unwrap();
        assert!(!manifest.installable);
        assert_eq!(manifest.version, "19.0.1.0");
    }

    #[test]
    fn missing_dependency_message() {
        let error = missing_dependency("Unable to find {dependency!r} in path", "pv");
        assert_eq!(error.to_string(), "Unable to find 'pv' in path");
        let error = missing_dependency("External dependency {dependency!r} not installed", "cffi");
        assert_eq!(error.to_string(), "External dependency 'cffi' not installed");
        let error = missing_dependency(
            "External dependency version mismatch: {dependency} (installed: 3.0.0)",
            "werkzeug",
        );
        assert_eq!(
            error.to_string(),
            "External dependency version mismatch: werkzeug (installed: 3.0.0)"
        );
    }

    /// The file-system scenario of `test_ir_module.py` (manifest reading,
    /// icons, resources), against a temporary addons directory.
    #[test]
    fn manifest_from_filesystem() {
        let _lock = FS_TESTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let addons_dir = tempfile::tempdir().unwrap();
        let _guard = AddonsPathGuard::push(addons_dir.path());

        // a module with a full manifest, its README and its icon
        let module_dir = make_module(
            addons_dir.path(),
            "zz_sale_fs_test",
            r"{
    'name': 'Sale',
    'version': '1.0',
    'depends': ['base'],
    'license': 'OEEL-1',
    'summary': 'Sell stuff',
    'icon': '/zz_sale_fs_test/static/description/icon.png',
}",
        );
        std::fs::create_dir_all(module_dir.join("static").join("description")).unwrap();
        std::fs::write(module_dir.join("static").join("description").join("icon.png"), b"png").unwrap();
        std::fs::create_dir_all(module_dir.join("models")).unwrap();
        std::fs::write(module_dir.join("models").join("sale_order.py"), b"# model").unwrap();
        std::fs::write(module_dir.join("README.md"), b"# The Sale module").unwrap();

        // manifest_from_path: read + validate
        let manifest = manifest_from_path(module_dir.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(manifest.name(), "zz_sale_fs_test");
        assert_eq!(manifest.manifest.depends, vec!["base".to_string()]);
        assert_eq!(manifest.manifest.license.as_deref(), Some("OEEL-1"));
        // the display name of the manifest (the `name` key, Python info['name'])
        assert_eq!(manifest.display_name, Some(v!("Sale")));

        // the derived keys
        assert_eq!(manifest_addons_path(&manifest), addons_dir.path().to_string_lossy());
        assert_eq!(manifest_description(&manifest).unwrap(), "# The Sale module");
        assert_eq!(manifest_version(&manifest), adapt_version("1.0").unwrap());
        assert_eq!(
            manifest_static_path(&manifest).as_deref(),
            Some(module_dir.join("static").to_str().unwrap())
        );
        // __getitem__ shapes
        assert_eq!(manifest.get("summary").unwrap(), v!("Sell stuff"));
        assert_eq!(manifest.get("version").unwrap().to_string(), manifest_version(&manifest));
        assert_eq!(manifest.get("icon").unwrap().to_string(), get_module_icon("zz_sale_fs_test").unwrap());
        assert!(manifest.get("missing_key").is_err());
        assert_eq!(manifest.raw_value("missing_key"), None);
        assert_eq!(manifest.to_string(), "Manifest(zz_sale_fs_test)");

        // a module whose 'description' key wins over the README
        let module_dir = make_module(
            addons_dir.path(),
            "zz_desc_fs_test",
            r"{'name': 'Desc', 'description': 'From the manifest', 'license': 'LGPL-3'}",
        );
        let manifest = manifest_from_path(module_dir.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(manifest_description(&manifest).unwrap(), "From the manifest");

        // a module with no icon and no static dir: the default icon
        let module_dir = make_module(addons_dir.path(), "zz_plain_fs_test", r"{'name': 'Plain', 'license': 'LGPL-3'}");
        let manifest = manifest_from_path(module_dir.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(manifest_static_path(&manifest), None);
        assert_eq!(get_module_icon("zz_plain_fs_test").unwrap(), "/base/static/description/icon.png");
        // a bad icon path falls back on the default (test_module_wrong_icon)
        let module_dir = make_module(
            addons_dir.path(),
            "zz_badicon_fs_test",
            r"{'name': 'BadIcon', 'icon': '/not/valid.png', 'license': 'LGPL-3'}",
        );
        let manifest = manifest_from_path(module_dir.to_str().unwrap()).unwrap().unwrap();
        assert_eq!(manifest.manifest.raw_value("icon"), Some(&v!("/not/valid.png")));
        assert_eq!(get_module_icon("zz_badicon_fs_test").unwrap(), "/base/static/description/icon.png");

        // a module with a static dir but not installable: no static path
        let module_dir = make_module(
            addons_dir.path(),
            "zz_uninst_fs_test",
            r"{'name': 'Uninst', 'installable': False, 'license': 'LGPL-3'}",
        );
        std::fs::create_dir_all(module_dir.join("static")).unwrap();
        let manifest = manifest_from_path(module_dir.to_str().unwrap()).unwrap().unwrap();
        assert!(!manifest.manifest.installable);
        assert_eq!(manifest_static_path(&manifest), None);

        // for_addon / get_module_path / get_manifest / get_modules
        let manifest = manifest_for_addon("zz_sale_fs_test", true).unwrap().unwrap();
        assert_eq!(get_module_path("zz_sale_fs_test", false).unwrap().as_deref(), Some(manifest.path.as_str()));
        let manifest = get_manifest("zz_sale_fs_test", None).unwrap().unwrap();
        assert_eq!(manifest.name(), "zz_sale_fs_test");
        // get_manifest with an explicit path
        let module_dir = Path::new(addons_dir.path()).join("zz_sale_fs_test");
        let manifest = get_manifest("zz_sale_fs_test", Some(module_dir.to_str().unwrap())).unwrap().unwrap();
        assert_eq!(manifest.name(), "zz_sale_fs_test");
        // a path naming another module is an error
        assert!(get_manifest("zz_plain_fs_test", Some(module_dir.to_str().unwrap())).is_err());
        // unknown module: None, and no path
        assert!(manifest_for_addon("zz_unknown_fs_test", false).unwrap().is_none());
        assert!(get_manifest("zz_unknown_fs_test", None).unwrap().is_none());
        assert_eq!(get_module_path("zz_unknown_fs_test", false).unwrap(), None);
        // an invalid module name is rejected without a lookup
        assert!(manifest_for_addon("not-a-name", true).unwrap().is_none());

        let mut modules = get_modules().unwrap();
        modules.retain(|name| name.starts_with("zz_"));
        assert_eq!(
            modules,
            vec![
                "zz_badicon_fs_test".to_string(),
                "zz_desc_fs_test".to_string(),
                "zz_plain_fs_test".to_string(),
                "zz_sale_fs_test".to_string(),
                "zz_uninst_fs_test".to_string(),
            ]
        );

        // all_addon_manifests, sorted by name
        let manifests = all_addon_manifests().unwrap();
        let names: Vec<&str> = manifests
            .iter()
            .map(|m| m.name())
            .filter(|name| name.starts_with("zz_"))
            .collect();
        assert_eq!(
            names,
            vec![
                "zz_badicon_fs_test",
                "zz_desc_fs_test",
                "zz_plain_fs_test",
                "zz_sale_fs_test",
                "zz_uninst_fs_test",
            ]
        );

        // get_resource_from_path (module_dir is the zz_sale_fs_test module,
        // which ships models/sale_order.py)
        let resource_path = module_dir.join("models").join("sale_order.py");
        let (module, relative, os_relative) =
            get_resource_from_path(resource_path.to_str().unwrap()).expect("resource under the addons path");
        assert_eq!(module, "zz_sale_fs_test");
        assert_eq!(relative, "models/sale_order.py");
        assert_eq!(os_relative, format!("models{}sale_order.py", std::path::MAIN_SEPARATOR));
        // a path outside of every addons path gives None
        assert!(get_resource_from_path("E:\\somewhere\\else.py").is_none());
    }

    #[test]
    fn manifest_from_path_errors() {
        let _lock = FS_TESTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let addons_dir = tempfile::tempdir().unwrap();
        let _guard = AddonsPathGuard::push(addons_dir.path());

        // an unparseable manifest: no manifest, only a debug log
        let module_dir = make_module(addons_dir.path(), "zz_broken_fs_test", r"{'name': 'Broken'");
        assert!(manifest_from_path(module_dir.to_str().unwrap()).unwrap().is_none());

        // a directory with a manifest but an invalid name: FileNotFoundError
        let module_dir = make_module(addons_dir.path(), "zz-bad-name_fs_test", r"{'name': 'Bad'}");
        let error = manifest_from_path(module_dir.to_str().unwrap()).unwrap_err();
        assert!(error.to_string().contains("Invalid module name"), "{error}");

        // a relative path to an existing manifest fails the isabs assert
        // (file_path resolves it through config.addons_path)
        make_module(addons_dir.path(), "zz_rel_fs_test", r"{'name': 'Rel', 'license': 'LGPL-3'}");
        let error = manifest_from_path("zz_rel_fs_test").unwrap_err();
        assert!(error.to_string().contains("path of module must be absolute"), "{error}");
        // a relative path naming a manifest-less module: just not found
        assert!(manifest_from_path("zz_nowhere_fs_test").unwrap().is_none());

        // a directory without a manifest: None
        let empty_dir = addons_dir.path().join("zz_empty_fs_test");
        std::fs::create_dir_all(&empty_dir).unwrap();
        assert!(manifest_from_path(empty_dir.to_str().unwrap()).unwrap().is_none());
    }

    #[test]
    fn initialize_sys_path_adds_directories() {
        let _lock = FS_TESTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // a readable directory is appended once; the candidates come from
        // config['addons_path'] plus the data dir and the community dir
        let addons_dir = tempfile::tempdir().unwrap();
        let dir = addons_dir.path().to_string_lossy().into_owned();
        let data_dir = config::config().addons_data_dir().to_string_lossy().into_owned();
        let before = odoo_addons_path().len();
        config::update_config(|cfg| cfg.addons_path = vec![dir.clone()]);
        initialize_sys_path();
        let paths = odoo_addons_path();
        assert_eq!(paths.iter().filter(|path| **path == dir).count(), 1, "{paths:?}");
        // the data dir is created by config.addons_data_dir() itself on first
        // access, so it is readable and appended, like in Python
        assert_eq!(paths.iter().filter(|path| **path == data_dir).count(), 1, "{paths:?}");
        // the base dir of the odoo package is always there (it seeds __path__)
        assert!(paths.contains(&config::config().addons_base_dir().to_string_lossy().into_owned()));
        assert_eq!(paths.len(), before + 2, "{paths:?}");
        drop(paths);
        // cleanup: drop the config addition
        config::update_config(|cfg| cfg.addons_path.clear());
    }

    /// The manifest cache must serve the same manifest twice (`lru_cache`).
    #[test]
    fn manifest_cache_serves_twice() {
        let _lock = FS_TESTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let addons_dir = tempfile::tempdir().unwrap();
        let _guard = AddonsPathGuard::push(addons_dir.path());
        make_module(addons_dir.path(), "zz_cached_fs_test", r"{'name': 'Cached', 'license': 'LGPL-3'}");
        let first = manifest_for_addon("zz_cached_fs_test", false).unwrap().unwrap();
        let second = manifest_for_addon("zz_cached_fs_test", false).unwrap().unwrap();
        assert_eq!(first.path, second.path);
        assert_eq!(first.manifest, second.manifest);
    }

    /// `Manifest.get_translations` (module.py:236) against a temporary module
    /// shipping an `i18n/fr.po` with the three manifest references.
    #[test]
    fn manifest_get_translations_reads_po_references() {
        let _lock = FS_TESTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let addons_dir = tempfile::tempdir().unwrap();
        let _guard = AddonsPathGuard::push(addons_dir.path());
        let module_dir = make_module(
            addons_dir.path(),
            "zz_trans_fs_test",
            r"{'name': 'Trans', 'license': 'LGPL-3'}",
        );
        std::fs::create_dir_all(module_dir.join("i18n")).unwrap();
        std::fs::write(
            module_dir.join("i18n").join("fr.po"),
            r#"msgid ""
msgstr ""
"Content-Type: text/plain; charset=UTF-8\n"

#. module: zz_trans_fs_test
#: model:ir.module.module,description:base.module_zz_trans_fs_test
msgid "The module"
msgstr "Le module"

#. module: zz_trans_fs_test
#: model:ir.module.module,summary:base.module_zz_trans_fs_test
msgid "Sell stuff"
msgstr "Vendre"
"#,
        )
        .unwrap();

        let addon = get_manifest("zz_trans_fs_test", None).unwrap().unwrap();
        let translations =
            manifest_get_translations(&addon, &["fr_FR".to_string(), "fr_FR".to_string()]).unwrap();
        // the duplicated lang is consumed once (dict.fromkeys); missing fields
        // (shortdesc) are absent
        assert_eq!(
            translations,
            IndexMap::from([
                (
                    "description".to_string(),
                    IndexMap::from([("fr_FR".to_string(), "Le module".to_string())])
                ),
                (
                    "summary".to_string(),
                    IndexMap::from([("fr_FR".to_string(), "Vendre".to_string())])
                ),
            ])
        );

        // a second call serves the per-PO-path cache and gives the same result
        let translations = manifest_get_translations(&addon, &["fr_FR".to_string()]).unwrap();
        assert_eq!(
            translations.get("description").and_then(|langs| langs.get("fr_FR").map(String::as_str)),
            Some("Le module")
        );
    }

    /// `load_openerp_module` (module.py:527) resolves the addon through the
    /// registry hook; the hook is restored afterwards (see the module loader
    /// hook for the OnceLock pattern of the real server).
    #[test]
    fn load_openerp_module_uses_the_addon_registry() {
        let previous = take_addon_registry();
        // no registry installed: the import fails like the Python ImportError
        assert!(load_openerp_module("zz_hook_fs_test").is_err());
        // a missing addon fails too (critical log + raise)
        fn registry() -> Vec<AddonDef> {
            vec![AddonDef {
                name: "zz_hook_fs_test",
                manifest: Manifest::from_manifest_dict("zz_hook_fs_test", &Object::new()).unwrap(),
                models: Vec::new,
                hooks: odoo_orm::addon::AddonHooks::default(),
            }]
        }
        set_addon_registry(registry);
        // no post_load in the manifest: the load succeeds and the module
        // counts as loaded (Python sys.modules)
        assert!(load_openerp_module("zz_hook_fs_test").is_ok());
        // already loaded: early return, even without the registry installed
        assert!(take_addon_registry().is_some());
        assert!(load_openerp_module("zz_hook_fs_test").is_ok());
        // an unknown addon still fails
        assert!(load_openerp_module("zz_unknown_fs_test").is_err());
        // restore the state found at the start
        if let Some(previous) = previous {
            set_addon_registry(previous);
        }
    }
}
