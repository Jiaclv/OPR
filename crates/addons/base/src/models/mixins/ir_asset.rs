//! Port of `odoo/addons/base/models/ir_asset.py` (unit base-mixins).

use std::collections::HashSet;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_tools::constants::{ASSET_EXTENSIONS, BINARY_EXTENSIONS};
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

use super::website::split_scheme;

/// `DEFAULT_SEQUENCE` (ir_asset.py:14).
pub const DEFAULT_SEQUENCE: i64 = 16;

// Directives are stored in variables for ease of use and syntax checks.
pub const APPEND_DIRECTIVE: &str = "append";
pub const PREPEND_DIRECTIVE: &str = "prepend";
pub const AFTER_DIRECTIVE: &str = "after";
pub const BEFORE_DIRECTIVE: &str = "before";
pub const REMOVE_DIRECTIVE: &str = "remove";
pub const REPLACE_DIRECTIVE: &str = "replace";
pub const INCLUDE_DIRECTIVE: &str = "include";

/// Those are the directives used with a 'target' argument/field.
pub static DIRECTIVES_WITH_TARGET: [&str; 3] = [AFTER_DIRECTIVE, BEFORE_DIRECTIVE, REPLACE_DIRECTIVE];

/// The Value stand-in for the `EXTERNAL_ASSET` sentinel: a `Value` cannot
/// hold a Python sentinel object, so `AssetFullPath::External` is serialized
/// as this marker string (see the status file; the `assetsbundle` unit
/// compares against it).
pub const EXTERNAL_ASSET_MARKER: &str = "EXTERNAL_ASSET";

/// `fs2web(path)`: converts a file system path to a web path (ir_asset.py:28).
pub fn fs2web(path: &str) -> String {
    if std::path::MAIN_SEPARATOR == '/' {
        return path.to_string();
    }
    path.split(std::path::MAIN_SEPARATOR).collect::<Vec<&str>>().join("/")
}

/// The scheme and netloc of an URL -- the two fields `urls.url_parse` gives
/// `can_aggregate` (a small werkzeug port): both empty without a `//`
/// authority.
fn url_scheme_netloc(url: &str) -> (String, String) {
    let (scheme, rest) = split_scheme(url);
    let netloc = match rest.strip_prefix("//") {
        Some(rest) => match rest.find(['/', '?', '#']) {
            Some(pos) => &rest[..pos],
            None => rest,
        },
        None => "",
    };
    (scheme, netloc.to_string())
}

/// `can_aggregate(url)` (ir_asset.py:35).
pub fn can_aggregate(url: &str) -> bool {
    let (scheme, netloc) = url_scheme_netloc(url);
    scheme.is_empty() && netloc.is_empty() && !url.starts_with("/web/content")
}

/// `is_wildcard_glob(path)`: determine whether a path is a wildcarded glob eg:
/// "/web/file[14].*" or a genuine single file path "/web/myfile.scss"
/// (ir_asset.py:40).
pub fn is_wildcard_glob(path: &str) -> bool {
    path.contains('*') || path.contains('[') || path.contains(']') || path.contains('?')
}

/// `_glob_static_file(pattern)`: the asset files matching a glob, sorted by
/// path, with their mtime (ir_asset.py:46). Needs Python's
/// `glob.glob(pattern, recursive=True)` -- the `glob` crate is not among the
/// base crate's dependencies.
fn glob_static_file(pattern: &str) -> OdooResult<Vec<(String, f64)>> {
    let _ = pattern;
    todo!("TODO(port): ir_asset.py:46 uses glob.glob(recursive=True) -- add the glob crate to the base crate dependencies")
}

/// `os.path.join(*parts)` for slash paths (the port keeps every path unix
/// style; see the status file): an absolute part resets the path, an empty
/// last part adds a trailing separator, like `posixpath.join`.
fn slash_join(parts: &[&str]) -> String {
    let mut path = String::new();
    for part in parts {
        if part.starts_with('/') {
            path = part.to_string();
        } else if !path.is_empty() && !path.ends_with('/') {
            path.push('/');
            path.push_str(part);
        } else {
            path.push_str(part);
        }
    }
    path
}

/// `os.path.normpath(path)` for slash paths: fold `.` and `..` components
/// (a small `posixpath.normpath` port; the port keeps every path unix style).
fn normpath(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut comps: Vec<&str> = Vec::new();
    for comp in path.split('/') {
        match comp {
            "" | "." => {}
            ".." => {
                if !comps.is_empty() && comps.last() != Some(&"..") {
                    comps.pop();
                } else if !absolute {
                    comps.push("..");
                }
            }
            comp => comps.push(comp),
        }
    }
    let mut out = comps.join("/");
    if absolute {
        out = format!("/{out}");
    }
    if out.is_empty() {
        out = ".".to_string();
    }
    out
}

/// One `(path, full_path, last_modified)` tuple `_get_paths` returns
/// (`full_path`: the file on disk, the `EXTERNAL_ASSET` sentinel for an
/// external url, or `None` when the path is not a file).
#[derive(Clone, Debug, PartialEq)]
pub struct GlobPath {
    pub path: String,
    pub full_path: AssetFullPath,
    pub last_modified: Option<f64>,
}

/// One entry of `AssetPaths.list`: `(path, full_path, bundle, last_modified)`.
#[derive(Clone, Debug, PartialEq)]
pub struct AssetPathEntry {
    pub path: String,
    pub full_path: AssetFullPath,
    pub bundle: String,
    pub last_modified: Option<f64>,
}

impl AssetPathEntry {
    /// The Python 4-tuple shape, as a `Value` (for `_get_asset_paths`
    /// consumers; `EXTERNAL_ASSET` becomes [`EXTERNAL_ASSET_MARKER`]).
    pub fn to_value(&self) -> Value {
        Value::Tuple(vec![
            Value::from(self.path.as_str()),
            self.full_path.to_value(),
            Value::from(self.bundle.as_str()),
            match self.last_modified {
                Some(mtime) => Value::from(mtime),
                None => null,
            },
        ])
    }
}

/// The `full_path` of an asset path: `None` (no file), the `EXTERNAL_ASSET`
/// sentinel, or the absolute file path.
#[derive(Clone, Debug, PartialEq)]
pub enum AssetFullPath {
    None,
    External,
    Path(String),
}

impl AssetFullPath {
    pub fn to_value(&self) -> Value {
        match self {
            AssetFullPath::None => null,
            AssetFullPath::External => v!(EXTERNAL_ASSET_MARKER),
            AssetFullPath::Path(path) => Value::from(path.as_str()),
        }
    }
}

/// A list of asset paths with efficient operations (`AssetPaths`,
/// ir_asset.py:381).
#[derive(Default)]
pub struct AssetPaths {
    /// `(path, full_path, bundle, last_modified)` tuples.
    pub list: Vec<AssetPathEntry>,
    /// The set of paths already in the list (`memo`).
    memo: HashSet<String>,
}

impl AssetPaths {
    pub fn new() -> AssetPaths {
        AssetPaths { list: Vec::new(), memo: HashSet::new() }
    }

    /// `index(path, bundle)`: returns the index of the given path in the
    /// current assets list (ir_asset.py:387).
    pub fn index(&self, path: &str, bundle: &str) -> OdooResult<usize> {
        if !self.memo.contains(path) {
            self.raise_not_found_path(path, bundle)?;
        }
        for (index, asset) in self.list.iter().enumerate() {
            if asset.path == path {
                return Ok(index);
            }
        }
        // cannot happen: the path is in memo
        Err(OdooError::internal(format!("path {path:?} in memo but not in the asset list")))
    }

    /// `append(paths, bundle)`: appends the given paths to the current list
    /// (ir_asset.py:395).
    pub fn append(&mut self, paths: &[GlobPath], bundle: &str) {
        for entry in paths {
            if !self.memo.contains(&entry.path) {
                self.list.push(AssetPathEntry {
                    path: entry.path.clone(),
                    full_path: entry.full_path.clone(),
                    bundle: bundle.to_string(),
                    last_modified: entry.last_modified,
                });
                self.memo.insert(entry.path.clone());
            }
        }
    }

    /// `insert(paths, bundle, index)`: inserts the given paths to the current
    /// list at the given position (ir_asset.py:402).
    pub fn insert(&mut self, paths: &[GlobPath], bundle: &str, index: usize) {
        let mut to_insert = Vec::new();
        for entry in paths {
            if !self.memo.contains(&entry.path) {
                to_insert.push(AssetPathEntry {
                    path: entry.path.clone(),
                    full_path: entry.full_path.clone(),
                    bundle: bundle.to_string(),
                    last_modified: entry.last_modified,
                });
                self.memo.insert(entry.path.clone());
            }
        }
        // Python: `self.list[index:index] = to_insert` -- slicing clamps
        let index = index.min(self.list.len());
        self.list.splice(index..index, to_insert);
    }

    /// `remove(paths_to_remove, bundle)`: removes the given paths from the
    /// current list (ir_asset.py:411).
    pub fn remove(&mut self, paths_to_remove: &[GlobPath], bundle: &str) -> OdooResult<()> {
        let paths: HashSet<&str> = paths_to_remove
            .iter()
            .map(|entry| entry.path.as_str())
            .filter(|path| self.memo.contains(*path))
            .collect();
        if !paths.is_empty() {
            self.list.retain(|asset| !paths.contains(asset.path.as_str()));
            for path in &paths {
                self.memo.remove(*path);
            }
            return Ok(());
        }
        if !paths_to_remove.is_empty() {
            let paths: Vec<String> = paths_to_remove.iter().map(|entry| entry.path.clone()).collect();
            self.raise_not_found_paths(&paths, bundle)?;
        }
        Ok(())
    }

    /// `_raise_not_found(path, bundle)` (ir_asset.py:422), the form `index`
    /// uses with a single path (Python formats it as a plain string):
    /// `ValueError` in Python, the equivalent internal error in the port.
    fn raise_not_found_path(&self, path: &str, bundle: &str) -> OdooResult<()> {
        Err(OdooError::internal(format!("File(s) {path} not found in bundle {bundle}")))
    }

    /// `_raise_not_found([paths], bundle)`, the form `remove` uses with a
    /// list of paths (Python formats it like `str(['a', 'b'])`).
    fn raise_not_found_paths(&self, paths: &[String], bundle: &str) -> OdooResult<()> {
        Err(OdooError::internal(format!(
            "File(s) [{}] not found in bundle {}",
            paths.iter().map(|path| format!("'{path}'")).collect::<Vec<_>>().join(", "),
            bundle
        )))
    }
}

/// `ir.asset` (a `models.Model`): this model contributes to two things:
///
/// 1. It provides a function returning a list of all file paths declared in a
///    given list of addons (see `_get_addon_paths`);
///
/// 2. It allows to create 'ir.asset' records to add additional directives to
///    certain bundles.
pub struct IrAsset;

impl ModelDef for IrAsset {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        // `_allow_sudo_commands = False` and `_clear_cache_name = 'assets'`
        // have no slot in `ModelMeta` (see the status file)
        ModelMeta::new("ir.asset").description("Asset").order("sequence, id")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true),
            FieldDef::char("bundle").string("Bundle name").required(true),
            FieldDef::selection(
                "directive",
                SelectionSpec::Static(vec![
                    (APPEND_DIRECTIVE.to_string(), "Append".to_string()),
                    (PREPEND_DIRECTIVE.to_string(), "Prepend".to_string()),
                    (AFTER_DIRECTIVE.to_string(), "After".to_string()),
                    (BEFORE_DIRECTIVE.to_string(), "Before".to_string()),
                    (REMOVE_DIRECTIVE.to_string(), "Remove".to_string()),
                    (REPLACE_DIRECTIVE.to_string(), "Replace".to_string()),
                    (INCLUDE_DIRECTIVE.to_string(), "Include".to_string()),
                ]),
            )
            .string("Directive")
            .default(v!(APPEND_DIRECTIVE)),
            FieldDef::char("path").string("Path (or glob pattern)").required(true),
            FieldDef::char("target").string("Target"),
            FieldDef::boolean("active").string("active").default(v!(true)),
            FieldDef::integer("sequence").string("Sequence").default(v!(DEFAULT_SEQUENCE)).required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_asset_params", _get_asset_params),
            Method::new("_get_asset_bundle_url", _get_asset_bundle_url),
            Method::new("_parse_bundle_name", _parse_bundle_name),
            Method::new("_get_asset_paths", _get_asset_paths)
                // `@tools.conditional('xml' not in tools.config['dev_mode'],
                // api.ormcache('bundle', 'tuple(sorted(assets_params.items()))',
                // cache='assets'))` -- the port always applies the ormcache
                // (see the status file)
                .ormcache("assets", &["bundle", "tuple(sorted(assets_params.items()))"]),
            Method::new("_get_related_assets", _get_related_assets),
            Method::new("_get_related_bundle", _get_related_bundle),
            Method::new("_get_active_addons_list", _get_active_addons_list),
            Method::new("_topological_sort", _topological_sort)
                // @api.model @api.ormcache('addons_tuple')
                .model()
                .ormcache("default", &["addons_tuple"]),
            Method::new("_get_installed_addons_list", _get_installed_addons_list)
                // @api.model @api.ormcache()
                .model()
                .ormcache("default", &[]),
            Method::new("_get_paths", _get_paths),
            Method::new("_process_command", _process_command),
        ]
    }
}

impl IrAsset {
    /// `_fill_asset_paths(bundle, asset_paths, seen, addons, installed,
    /// **assets_params)`: fills the given AssetPaths instance by applying the
    /// operations found in the matching bundle of the given addons manifests
    /// (ir_asset.py:151). The manifest part needs `Manifest.for_addon`
    /// (odoo.modules), unavailable in this unit; the ir.asset records and the
    /// path processing below are the real implementations.
    ///
    /// Python defines this as a method, but its parameters (`AssetPaths`,
    /// `seen`, `addons`) cannot cross `Records::call`, so the port keeps it as
    /// an associated function (see the status file).
    #[allow(clippy::too_many_arguments)]
    async fn fill_asset_paths(
        recs: &Records,
        bundle: &str,
        asset_paths: &mut AssetPaths,
        seen: &[String],
        addons: &[String],
        installed: &[String],
        assets_params: &Object,
    ) -> OdooResult<()> {
        if seen.iter().any(|seen_bundle| seen_bundle == bundle) {
            return Err(OdooError::internal(format!(
                "Circular assets bundle declaration: {}",
                seen.iter()
                    .chain(std::iter::once(&bundle.to_string()))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" > ")
            )));
        }

        // this index is used for prepending: files are inserted at the
        // beginning of the CURRENT bundle.
        let bundle_start_index = asset_paths.list.len();

        let domain = Value::from_vec([Value::from_vec([v!("bundle"), v!("="), Value::from(bundle)])]);
        let Ret::Records(assets) = recs.call("_get_related_assets", &[domain], &Object::new()).await? else {
            return Err(OdooError::internal("_get_related_assets did not return a recordset"));
        };
        let assets = assets.filtered_field("active").await?;

        // 1. Process the first sequence of 'ir.asset' records
        let first = assets
            .filtered(|a| {
                Box::pin(async move { Ok(a.get("sequence").await?.to_i64().unwrap_or(0) < DEFAULT_SEQUENCE) })
            })
            .await?;
        for asset in first.iter() {
            Self::process_path(
                recs,
                bundle,
                asset.get("directive").await?.as_str().unwrap_or_default(),
                asset.get("target").await?.as_str().unwrap_or_default(),
                asset.get("path").await?.as_str().unwrap_or_default(),
                asset_paths,
                seen,
                addons,
                installed,
                bundle_start_index,
                assets_params,
            )
            .await?;
        }

        // 2. Process all addons' manifests.
        for addon in addons {
            for (directive, target, path_def) in manifest_assets(addon, bundle)? {
                Self::process_path(
                    recs,
                    bundle,
                    &directive,
                    target.as_deref().unwrap_or_default(),
                    &path_def,
                    asset_paths,
                    seen,
                    addons,
                    installed,
                    bundle_start_index,
                    assets_params,
                )
                .await?;
            }
        }

        // 3. Process the rest of 'ir.asset' records
        let rest = assets
            .filtered(|a| {
                Box::pin(async move { Ok(a.get("sequence").await?.to_i64().unwrap_or(0) >= DEFAULT_SEQUENCE) })
            })
            .await?;
        for asset in rest.iter() {
            Self::process_path(
                recs,
                bundle,
                asset.get("directive").await?.as_str().unwrap_or_default(),
                asset.get("target").await?.as_str().unwrap_or_default(),
                asset.get("path").await?.as_str().unwrap_or_default(),
                asset_paths,
                seen,
                addons,
                installed,
                bundle_start_index,
                assets_params,
            )
            .await?;
        }
        Ok(())
    }

    /// `_process_path(bundle, directive, target, path_def, asset_paths, seen,
    /// addons, installed, bundle_start_index, **assets_params)`: this sub
    /// function is meant to take a directive and a set of arguments and apply
    /// them to the current asset_paths list accordingly (ir_asset.py:190).
    ///
    /// It is nested inside `_get_asset_paths` in the Python source; like
    /// `_fill_asset_paths` it stays an associated function in the port (its
    /// parameters cannot cross `Records::call`).
    #[allow(clippy::too_many_arguments)]
    async fn process_path(
        recs: &Records,
        bundle: &str,
        directive: &str,
        target: &str,
        path_def: &str,
        asset_paths: &mut AssetPaths,
        seen: &[String],
        addons: &[String],
        installed: &[String],
        bundle_start_index: usize,
        assets_params: &Object,
    ) -> OdooResult<()> {
        if directive == INCLUDE_DIRECTIVE {
            // recursively call this function for each INCLUDE_DIRECTIVE directive.
            let mut seen = seen.to_vec();
            seen.push(bundle.to_string());
            return Box::pin(Self::fill_asset_paths(
                recs,
                path_def,
                asset_paths,
                &seen,
                addons,
                installed,
                assets_params,
            ))
            .await;
        }
        let paths = if can_aggregate(path_def) {
            Self::get_paths_for(recs, path_def, installed).await?
        } else {
            // external urls
            vec![GlobPath {
                path: path_def.to_string(),
                full_path: AssetFullPath::External,
                last_modified: Some(-1.0),
            }]
        };

        // retrieve target index when it applies
        let mut target_index = 0;
        let mut target_paths: Vec<GlobPath> = Vec::new();
        if DIRECTIVES_WITH_TARGET.contains(&directive) {
            target_paths = Self::get_paths_for(recs, target, installed).await?;
            if target_paths.is_empty()
                && !target
                    .rsplit('.')
                    .next()
                    .map(|extension| ASSET_EXTENSIONS.contains(&extension))
                    .unwrap_or(false)
            {
                // nothing to do: the extension of the target is wrong
                return Ok(());
            }
            let resolved_target = if !target_paths.is_empty() { target_paths[0].path.as_str() } else { target };
            target_index = asset_paths.index(resolved_target, bundle)?;
        }

        match directive {
            APPEND_DIRECTIVE => asset_paths.append(&paths, bundle),
            PREPEND_DIRECTIVE => asset_paths.insert(&paths, bundle, bundle_start_index),
            AFTER_DIRECTIVE => asset_paths.insert(&paths, bundle, target_index + 1),
            BEFORE_DIRECTIVE => asset_paths.insert(&paths, bundle, target_index),
            REMOVE_DIRECTIVE => asset_paths.remove(&paths, bundle)?,
            REPLACE_DIRECTIVE => {
                asset_paths.insert(&paths, bundle, target_index);
                asset_paths.remove(&target_paths, bundle)?;
            }
            // this should never happen
            _ => return Err(OdooError::internal("Unexpected directive")),
        }
        Ok(())
    }

    /// The `_get_paths` implementation over an explicit `installed` list (the
    /// registered method binds its arguments; `self` is only used for the
    /// logger in Python).
    async fn get_paths_for(_recs: &Records, path_def: &str, installed: &[String]) -> OdooResult<Vec<GlobPath>> {
        let mut paths: Vec<GlobPath> = Vec::new();
        // we expect to have all path definition unix style or url style, this is a safety
        let path_def = fs2web(path_def);
        let path_parts: Vec<&str> = path_def.split('/').filter(|part| !part.is_empty()).collect();
        if path_parts.is_empty() {
            // Python: `addon = path_parts[0]` -- IndexError
            return Err(OdooError::internal("list index out of range"));
        }
        let addon = path_parts[0];
        let addon_manifest = addon_manifest_paths(addon)?;
        let mut safe_path = false;
        if let Some(addon_manifest) = addon_manifest {
            // Assert that the path is in the installed addons
            if !installed.iter().any(|installed_addon| installed_addon == addon) {
                return Err(OdooError::internal(format!(
                    "Unallowed to fetch files from addon {addon} for file {path_def}. Addon {addon} is not installed"
                )));
            }
            // forbid escape from the current addon
            // "/mymodule/../myothermodule" is forbidden
            let mut joined_parts: Vec<&str> = vec![addon_manifest.addons_path.as_str()];
            joined_parts.extend(path_parts.iter().copied());
            let full_path = normpath(&slash_join(&joined_parts));
            let static_prefix = slash_join(&[addon_manifest.path.as_str(), "static", ""]);
            if full_path.starts_with(&static_prefix) {
                let paths_with_timestamps = glob_static_file(&full_path)?;
                paths = paths_with_timestamps
                    .into_iter()
                    .map(|(absolute_path, timestamp)| GlobPath {
                        path: fs2web(&absolute_path[addon_manifest.addons_path.len()..]),
                        full_path: AssetFullPath::Path(absolute_path),
                        last_modified: Some(timestamp),
                    })
                    .collect();
                safe_path = true;
            }
        }

        if paths.is_empty() && !can_aggregate(&path_def) {
            // http:// or /web/content
            paths.push(GlobPath {
                path: path_def.clone(),
                full_path: AssetFullPath::External,
                last_modified: Some(-1.0),
            });
        }

        if paths.is_empty() && !is_wildcard_glob(&path_def) {
            // an attachment url most likely
            paths.push(GlobPath { path: path_def.clone(), full_path: AssetFullPath::None, last_modified: None });
        }

        if paths.is_empty() {
            let mut msg = format!("IrAsset: the path \"{path_def}\" did not resolve to anything.");
            if !safe_path {
                msg += " It may be due to security reasons.";
            }
            odoo::netsvc::Logger::new("odoo.addons.base.models.ir_asset").warning(msg);
        }
        // Paths are filtered on the extensions (if any).
        Ok(paths)
    }

    /// The `_get_asset_paths` implementation over explicit parameters (the
    /// registered method binds its arguments).
    async fn get_asset_paths_for(
        recs: &Records,
        bundle: &str,
        assets_params: &Object,
    ) -> OdooResult<AssetPaths> {
        let installed = Self::installed_addons_list(recs).await?;
        let addons = Self::active_addons_list(recs, assets_params).await?;

        let mut asset_paths = AssetPaths::new();

        let addons = Self::topological_sort_for(recs, addons).await?;

        Self::fill_asset_paths(recs, bundle, &mut asset_paths, &[], &addons, &installed, assets_params).await?;
        Ok(asset_paths)
    }

    /// The `_get_installed_addons_list` implementation.
    async fn installed_addons_list(recs: &Records) -> OdooResult<Vec<String>> {
        // Python: `self.env.registry._init_modules.union(tools.config['server_wide_modules'])`
        let mut names: Vec<String> = recs.env().registry().init_modules.iter().cloned().collect();
        for module in &odoo::config::config().server_wide_modules {
            if !names.contains(module) {
                names.push(module.clone());
            }
        }
        Ok(names)
    }

    /// The `_get_active_addons_list` implementation.
    async fn active_addons_list(recs: &Records, _assets_params: &Object) -> OdooResult<Vec<String>> {
        // Can be overridden to filter the returned list of active modules.
        Self::installed_addons_list(recs).await
    }

    /// The `_topological_sort` implementation over an explicit addon list.
    async fn topological_sort_for(recs: &Records, addons: Vec<String>) -> OdooResult<Vec<String>> {
        let manifs = module_manifests(recs, &addons).await?;
        Ok(sort_module_manifests(manifs))
    }
}

/// The manifest data `_topological_sort` sorts: `Manifest.for_addon(addon)`
/// plus the `application`/`sequence` extracted by
/// `ir.module.module.get_values_from_terp` (ir_asset.py:283-288).
#[derive(Clone, Debug)]
struct TopoManifest {
    name: String,
    depends: Vec<String>,
    application: bool,
    sequence: i64,
}

/// The mapper of `_topological_sort` (ir_asset.py:283): the manifests come
/// from `odoo.modules` (`Manifest.for_addon`), which belongs to the
/// modules-loading unit.
async fn module_manifests(_recs: &Records, addons: &[String]) -> OdooResult<Vec<TopoManifest>> {
    let _ = addons;
    todo!("TODO(port): ir_asset.py:284 uses Manifest.for_addon + ir.module.module.get_values_from_terp (unit modules-loading)")
}

/// `sorted(manifs, key=sort_key)` then `misc.topological_sort`
/// (ir_asset.py:292-297).
///
/// The DFS duplicates `odoo_tools::misc::topological_sort` because that
/// function takes an `indexmap::IndexMap` and the `indexmap` crate is not a
/// dependency of the base crate -- the integrator may swap it for the
/// odoo_tools call once `indexmap` is a dependency.
fn sort_module_manifests(manifs: Vec<TopoManifest>) -> Vec<String> {
    // `sort_key(manif) = (not manif['application'], int(manif['sequence']), manif['name'])`
    let mut manifs = manifs;
    manifs.sort_by(|a, b| {
        let a_key = (!a.application, a.sequence, a.name.clone());
        let b_key = (!b.application, b.sequence, b.name.clone());
        a_key.cmp(&b_key)
    });
    // `{manif['name']: tuple(manif['depends']) for manif in manifs}` -- the
    // insertion order is the sorted order
    let graph: Vec<(String, Vec<String>)> =
        manifs.into_iter().map(|manif| (manif.name, manif.depends)).collect();

    let mut result = Vec::new();
    let mut visited = HashSet::new();
    fn visit(graph: &[(String, Vec<String>)], name: &str, visited: &mut HashSet<String>, result: &mut Vec<String>) {
        if visited.insert(name.to_string()) {
            if let Some((_, deps)) = graph.iter().find(|(node, _)| node == name) {
                // first visit all dependencies of n, then append n to result
                for dep in deps {
                    visit(graph, dep, visited, result);
                }
                result.push(name.to_string());
            }
        }
    }
    for (name, _) in &graph {
        visit(&graph, name, &mut visited, &mut result);
    }
    result
}

/// The assets commands of an addon's manifest for a bundle
/// (`Manifest.for_addon(addon)._Manifest__manifest_cached['assets'].get(bundle, ())`,
/// ir_asset.py:182); each command is processed with `_process_command`.
fn manifest_assets(_addon: &str, _bundle: &str) -> OdooResult<Vec<(String, Option<String>, String)>> {
    todo!("TODO(port): ir_asset.py:182 uses Manifest.for_addon(addon)._Manifest__manifest_cached['assets'] (unit modules-loading)")
}

/// `Manifest.for_addon(addon, display_warning=False)` (ir_asset.py:333): the
/// manifest of an addon on disk, `None` when the addon does not exist. The
/// manifests belong to the modules-loading unit.
struct AddonManifestPaths {
    /// the directory of the addon (`addon_manifest.path`)
    path: String,
    /// the directory the addons live in (`addon_manifest.addons_path`)
    addons_path: String,
}

fn addon_manifest_paths(_addon: &str) -> OdooResult<Option<AddonManifestPaths>> {
    todo!("TODO(port): ir_asset.py:333 uses Manifest.for_addon(addon, display_warning=False) (unit modules-loading)")
}

odoo_orm::method! {
    /// `_get_asset_params(self)`: this method can be overriden to add param
    /// _get_asset_paths call. Those params will be part of the orm cache key
    /// (ir_asset.py:81).
    async fn _get_asset_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!({})))
    }
}

odoo_orm::method! {
    /// `_get_asset_bundle_url(self, filename, unique, assets_params,
    /// ignore_params=False)` (ir_asset.py:88).
    async fn _get_asset_bundle_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let filename: String = p.opt("filename")?
            .ok_or_else(|| OdooError::internal("missing required argument 'filename'"))?;
        let unique: String = p.opt("unique")?
            .ok_or_else(|| OdooError::internal("missing required argument 'unique'"))?;
        let _assets_params: Value = p.get("assets_params", v!({}))?;
        let _ignore_params: bool = p.get("ignore_params", false)?;
        p.done()?;
        Ok(Ret::Value(Value::from(format!("/web/assets/{unique}/{filename}"))))
    }
}

odoo_orm::method! {
    /// `_parse_bundle_name(self, bundle_name, debug_assets)`
    /// (ir_asset.py:91).
    async fn _parse_bundle_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bundle_name: String = p.opt("bundle_name")?
            .ok_or_else(|| OdooError::internal("missing required argument 'bundle_name'"))?;
        let debug_assets: bool = p.get("debug_assets", false)?;
        p.done()?;
        let (bundle_name, rtl, asset_type, autoprefix) = parse_bundle_name_impl(&bundle_name, debug_assets)?;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from(bundle_name.as_str()),
            Value::from(rtl),
            Value::from(asset_type.as_str()),
            Value::from(autoprefix),
        ])))
    }
}

/// The `_parse_bundle_name` implementation (the pure logic of
/// ir_asset.py:91-113).
fn parse_bundle_name_impl(bundle_name: &str, debug_assets: bool) -> OdooResult<(String, bool, String, bool)> {
    // Python: `bundle_name, asset_type = bundle_name.rsplit('.', 1)` -- a
    // name without a dot raises ValueError ("not enough values to unpack")
    let Some((bundle, asset_type)) = bundle_name.rsplit_once('.') else {
        return Err(OdooError::internal(format!(
            "not enough values to unpack (expected 2, got 1): {bundle_name:?}"
        )));
    };
    let mut bundle_name = bundle.to_string();
    let mut asset_type = asset_type.to_string();
    if BINARY_EXTENSIONS.contains(&asset_type.as_str()) {
        asset_type = "binary".to_string();
        // Python: `bundle_name = bundle_name.rsplit('.', 1)[0]` -- keeps the
        // whole name when there is no dot left
        if let Some((head, _)) = bundle_name.rsplit_once('.') {
            bundle_name = head.to_string();
        }
    }
    let mut rtl = false;
    let mut autoprefix = false;
    if !debug_assets && asset_type != "binary" {
        let Some((head, min_)) = bundle_name.rsplit_once('.') else {
            return Err(OdooError::internal(format!(
                "not enough values to unpack (expected 2, got 1): {bundle_name:?}"
            )));
        };
        let head = head.to_string();
        let min_ = min_.to_string();
        bundle_name = head;
        if min_ != "min" {
            return Err(OdooError::internal("'min' expected in extension in non debug mode"));
        }
    }
    if asset_type == "css" {
        if let Some(stripped) = bundle_name.strip_suffix(".autoprefixed") {
            bundle_name = stripped.to_string();
            autoprefix = true;
        }
        if let Some(stripped) = bundle_name.strip_suffix(".rtl") {
            bundle_name = stripped.to_string();
            rtl = true;
        }
    } else if asset_type != "js" && asset_type != "binary" {
        return Err(OdooError::internal("Only js, css and binary assets bundle are supported for now"));
    }
    if bundle_name.split('.').count() != 2 && asset_type != "binary" {
        return Err(OdooError::internal(format!(
            "{bundle_name} is not a valid bundle name, should have two parts"
        )));
    }
    Ok((bundle_name, rtl, asset_type, autoprefix))
}

odoo_orm::method! {
    /// `_get_asset_paths(self, bundle, assets_params)`: fetches all asset
    /// file paths from a given list of addons matching a certain bundle. The
    /// returned list is composed of tuples containing the file path [1], the
    /// first addon calling it [0] and the bundle name. Asset loading is
    /// performed as follows:
    ///
    /// 1. All 'ir.asset' records matching the given bundle and with a
    ///    sequence strictly less than 16 are applied.
    ///
    /// 2. The manifests of the given addons are checked for assets
    ///    declaration for the given bundle. If any, they are read
    ///    sequentially and their operations are applied to the current list.
    ///
    /// 3. After all manifests have been parsed, the remaining 'ir.asset'
    ///    records matching the bundle are also applied to the current list.
    ///
    /// :param bundle: name of the bundle from which to fetch the file paths
    /// :param assets_params: parameters needed by overrides, mainly
    ///     website_id -- see `_get_asset_params`
    /// :returns: the list of tuples (path, full_path, bundle, last_modified)
    async fn _get_asset_paths(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let bundle: String = p.opt("bundle")?
            .ok_or_else(|| OdooError::internal("missing required argument 'bundle'"))?;
        let assets_params: Value = p.get("assets_params", v!({}))?;
        p.done()?;
        let assets_params_obj = assets_params.as_object().cloned().unwrap_or_default();
        let asset_paths = IrAsset::get_asset_paths_for(recs, &bundle, &assets_params_obj).await?;
        Ok(Ret::Value(Value::from_vec(asset_paths.list.iter().map(AssetPathEntry::to_value))))
    }
}

odoo_orm::method! {
    /// `_get_related_assets(self, domain, **kwargs)`: returns a set of assets
    /// matching the domain, regardless of their active state. This method can
    /// be overridden to filter the results.
    ///
    /// :param domain: search domain
    /// :returns: ir.asset recordset (ir_asset.py:239)
    async fn _get_related_assets(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.opt("domain")?.unwrap_or(null);
        let _ = p.remaining();
        // active_test is needed to disable some assets through filter_duplicate
        // for website: they will be filtered on active afterward
        let assets = recs
            .with_context(vals! {"active_test": false})
            .sudo(true)
            .search(&domain, 0, None, Some("sequence, id"))
            .await?;
        Ok(Ret::Records(assets))
    }
}

odoo_orm::method! {
    /// `_get_related_bundle(self, target_path_def, root_bundle)`: returns the
    /// first bundle directly defining a glob matching the target path. This is
    /// useful when generating an 'ir.asset' record to override a specific
    /// asset and target the right bundle, i.e. the first one defining the
    /// target path.
    ///
    /// :param target_path_def: path to match.
    /// :param root_bundle: bundle from which to initiate the search.
    /// :returns: the first matching bundle or None (ir_asset.py:250)
    async fn _get_related_bundle(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let target_path_def: String = p.opt("target_path_def")?
            .ok_or_else(|| OdooError::internal("missing required argument 'target_path_def'"))?;
        let root_bundle: String = p.opt("root_bundle")?
            .ok_or_else(|| OdooError::internal("missing required argument 'root_bundle'"))?;
        p.done()?;
        let installed = IrAsset::installed_addons_list(recs).await?;
        let target_paths = IrAsset::get_paths_for(recs, &target_path_def, &installed).await?;
        // Python: `target_path, _full_path, _modified = self._get_paths(...)[0]`
        let target_path = match target_paths.first() {
            Some(target_path) => &target_path.path,
            None => return Err(OdooError::internal("list index out of range")),
        };
        let ret = recs.call("_get_asset_params", &[], &Object::new()).await?;
        let Ret::Value(assets_params_value) = ret else {
            return Err(OdooError::internal("_get_asset_params did not return a value"));
        };
        let assets_params = assets_params_value.as_object().cloned().unwrap_or_default();
        let asset_paths = IrAsset::get_asset_paths_for(recs, &root_bundle, &assets_params).await?;

        for entry in &asset_paths.list {
            if entry.path == *target_path {
                return Ok(Ret::Value(Value::from(entry.bundle.as_str())));
            }
        }

        Ok(Ret::Value(Value::from(root_bundle.as_str())))
    }
}

odoo_orm::method! {
    /// `_get_active_addons_list(self, **kwargs)`: can be overridden to filter
    /// the returned list of active modules (ir_asset.py:272).
    async fn _get_active_addons_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _ = p.remaining();
        let ret = recs.call("_get_installed_addons_list", &[], &Object::new()).await?;
        Ok(ret)
    }
}

odoo_orm::method! {
    /// `_topological_sort(self, addons_tuple)`: returns a list of sorted
    /// modules name accord to the spec in ir.module.module that is,
    /// application desc, sequence, name then topologically sorted
    /// (ir_asset.py:278).
    async fn _topological_sort(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let addons_tuple: Vec<String> = p.opt("addons_tuple")?
            .ok_or_else(|| OdooError::internal("missing required argument 'addons_tuple'"))?;
        p.done()?;
        let sorted = IrAsset::topological_sort_for(recs, addons_tuple).await?;
        Ok(Ret::Value(Value::from_vec(sorted)))
    }
}

odoo_orm::method! {
    /// `_get_installed_addons_list(self)`: returns the list of all installed
    /// addons (ir_asset.py:301).
    async fn _get_installed_addons_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let names = IrAsset::installed_addons_list(recs).await?;
        Ok(Ret::Value(Value::from_vec(names)))
    }
}

odoo_orm::method! {
    /// `_get_paths(self, path_def, installed)`: returns a list of tuple
    /// (path, full_path, modified) matching a given glob (path_def). The glob
    /// can only occur in the static direcory of an installed addon.
    ///
    /// If the path_def matches a (list of) file, the result will contain the
    /// full_path and the modified time.
    /// Ex: ('/base/static/file.js',
    ///      '/home/user/source/odoo/odoo/addons/base/static/file.js', 643636800)
    ///
    /// If the path_def looks like a non aggregable path (http://,
    /// /web/assets), only return the path
    /// Ex: ('http://example.com/lib.js', EXTERNAL_ASSET, -1)
    /// The timestamp -1 is given to be thruthy while carrying no information.
    ///
    /// If the path_def is not a wildward, but may still be a valid addons
    /// path, return a False path with No timetamp
    /// Ex: ('/_custom/web.asset_frontend', None, None)
    ///
    /// :param path_def: the definition (glob) of file paths to match
    /// :param installed: the list of installed addons
    /// :returns: a list of tuple: (path, full_path, modified) (ir_asset.py:308)
    async fn _get_paths(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let path_def: String = p.opt("path_def")?
            .ok_or_else(|| OdooError::internal("missing required argument 'path_def'"))?;
        let installed: Vec<String> = p.opt("installed")?.unwrap_or_default();
        p.done()?;
        let paths = IrAsset::get_paths_for(recs, &path_def, &installed).await?;
        Ok(Ret::Value(Value::from_vec(paths.iter().map(|entry| {
            Value::Tuple(vec![
                Value::from(entry.path.as_str()),
                entry.full_path.to_value(),
                match entry.last_modified {
                    Some(mtime) => Value::from(mtime),
                    None => null,
                },
            ])
        }))))
    }
}

odoo_orm::method! {
    /// `_process_command(self, command)`: parses a given command to return
    /// its directive, target and path definition (ir_asset.py:368).
    async fn _process_command(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let command: Value = p.opt("command")?.unwrap_or(null);
        p.done()?;
        let (directive, target, path_def) = process_command_impl(&command)?;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from(directive.as_str()),
            match target {
                Some(target) => Value::from(target.as_str()),
                None => null,
            },
            Value::from(path_def.as_str()),
        ])))
    }
}

/// The `_process_command` implementation (the pure logic of ir_asset.py:368).
fn process_command_impl(command: &Value) -> OdooResult<(String, Option<String>, String)> {
    match command {
        // Default directive: append
        Value::Str(command) => Ok((APPEND_DIRECTIVE.to_string(), None, command.clone())),
        command @ (Value::Array(_) | Value::Tuple(_)) => {
            let parts = command.as_slice().unwrap_or_default();
            let Some(directive) = parts.first().and_then(Value::as_str) else {
                return Err(OdooError::internal(format!("invalid asset command {command:?}")));
            };
            if DIRECTIVES_WITH_TARGET.contains(&directive) {
                // directive, target, path_def
                let Some(path_def) = parts.get(2).and_then(Value::as_str) else {
                    return Err(OdooError::internal(format!(
                        "invalid asset command {command:?}: expected (directive, target, path)"
                    )));
                };
                let target = parts.get(1).and_then(Value::as_str).filter(|target| !target.is_empty());
                Ok((directive.to_string(), target.map(String::from), path_def.to_string()))
            } else {
                // directive, path_def
                let Some(path_def) = parts.get(1).and_then(Value::as_str) else {
                    return Err(OdooError::internal(format!(
                        "invalid asset command {command:?}: expected (directive, path)"
                    )));
                };
                Ok((directive.to_string(), None, path_def.to_string()))
            }
        }
        // Python: `command[0]` on a scalar raises TypeError
        other => Err(OdooError::internal(format!(
            "'{other:?}' object is not subscriptable"
        ))),
    }
}

/// The classes of this Python file, for `mixins::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrAsset)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `fs2web` (ir_asset.py:28): the file system separators become slashes.
    /// (Only meaningful on a Windows host, like Python's `os.path.sep` test.)
    #[test]
    fn test_fs2web() {
        if std::path::MAIN_SEPARATOR == '/' {
            assert_eq!(fs2web("web/static/x.js"), "web/static/x.js");
        } else {
            assert_eq!(fs2web("web\\static\\x.js"), "web/static/x.js");
            assert_eq!(fs2web("web/static/x.js"), "web/static/x.js");
            assert_eq!(fs2web(""), "");
        }
    }

    /// `can_aggregate` (ir_asset.py:35): no scheme, no netloc and not a
    /// `/web/content` url.
    #[test]
    fn test_can_aggregate() {
        assert!(can_aggregate("/web/assets/1234/web.assets_frontend.js"));
        assert!(can_aggregate("base/static/src/core/utils.js"));
        assert!(can_aggregate("web.searchable"));
        // a scheme or a netloc makes it external
        assert!(!can_aggregate("http://example.com/lib.js"));
        assert!(!can_aggregate("https://example.com/lib.js"));
        assert!(!can_aggregate("//cdnjs.cloudflare.com/x.js"));
        // /web/content is served through the controllers
        assert!(!can_aggregate("/web/content/123/lib.js"));
        // a scheme-like first segment is a scheme for url_parse
        assert!(!can_aggregate("mydomain.com:8069/x.js"));
    }

    /// `is_wildcard_glob` (ir_asset.py:40).
    #[test]
    fn test_is_wildcard_glob() {
        assert!(is_wildcard_glob("/web/file[14].*"));
        assert!(is_wildcard_glob("base/static/src/**/*.js"));
        assert!(is_wildcard_glob("base/static/src/x?.js"));
        assert!(!is_wildcard_glob("/web/myfile.scss"));
        assert!(!is_wildcard_glob("base/static/src/core/utils.js"));
    }

    /// `_parse_bundle_name` (ir_asset.py:91).
    #[test]
    fn test_parse_bundle_name() {
        // a plain js bundle
        assert_eq!(
            parse_bundle_name_impl("web.assets_frontend.min.js", false).unwrap(),
            ("web.assets_frontend".to_string(), false, "js".to_string(), false)
        );
        // debug mode keeps the (possibly missing) min part
        assert_eq!(
            parse_bundle_name_impl("web.assets_frontend.js", true).unwrap(),
            ("web.assets_frontend".to_string(), false, "js".to_string(), false)
        );
        // css variants
        assert_eq!(
            parse_bundle_name_impl("web.assets_frontend.min.css", false).unwrap(),
            ("web.assets_frontend".to_string(), false, "css".to_string(), false)
        );
        assert_eq!(
            parse_bundle_name_impl("web.assets_frontend.rtl.min.css", false).unwrap(),
            ("web.assets_frontend".to_string(), true, "css".to_string(), false)
        );
        assert_eq!(
            parse_bundle_name_impl("web.assets_frontend.rtl.autoprefixed.min.css", false).unwrap(),
            ("web.assets_frontend".to_string(), true, "css".to_string(), true)
        );
        // the rtl/autoprefixed suffixes come before the min part: a bundle
        // like 'web.assets_frontend.min.rtl.css' does not have 'min' as the
        // last part of the non-extension name, like in Python
        let err = parse_bundle_name_impl("web.assets_frontend.min.rtl.css", false).unwrap_err();
        assert!(err.to_string().contains("'min' expected"), "{err}");
        // autoprefixed only applies to css
        assert_eq!(
            parse_bundle_name_impl("web.assets_frontend.autoprefixed.min.css", false).unwrap(),
            ("web.assets_frontend".to_string(), false, "css".to_string(), true)
        );
        // a three-part js bundle name is refused, like in Python
        let err = parse_bundle_name_impl("web.assets_frontend.autoprefixed.min.js", false).unwrap_err();
        assert!(err.to_string().contains("is not a valid bundle name"), "{err}");
        // binary bundles (woff/woff2) lose their .min and skip the two-parts check
        assert_eq!(
            parse_bundle_name_impl("web.assets_frontend.min.woff2", false).unwrap(),
            ("web.assets_frontend".to_string(), false, "binary".to_string(), false)
        );
        // errors
        let err = parse_bundle_name_impl("web.assets_frontend.min.scss", false).unwrap_err();
        assert!(err.to_string().contains("Only js, css and binary assets bundle"), "{err}");
        let err = parse_bundle_name_impl("web.assets_frontend.css", false).unwrap_err();
        assert!(err.to_string().contains("'min' expected"), "{err}");
        let err = parse_bundle_name_impl("web.assets.main.min.js", false).unwrap_err();
        assert!(err.to_string().contains("is not a valid bundle name, should have two parts"), "{err}");
        let err = parse_bundle_name_impl("nodefault.js", false).unwrap_err();
        assert!(err.to_string().contains("not enough values to unpack"), "{err}");
    }

    /// `_process_command` (ir_asset.py:368).
    #[test]
    fn test_process_command() {
        // a plain string: default append directive
        assert_eq!(
            process_command_impl(&v!("base/static/src/x.js")).unwrap(),
            (APPEND_DIRECTIVE.to_string(), None, "base/static/src/x.js".to_string())
        );
        // a 1-element list cannot unpack into (directive, path_def), like in
        // Python ("not enough values to unpack (expected 2, got 1)")
        assert!(process_command_impl(&v!(["base/static/src/x.js"])).is_err());
        // (directive, path)
        assert_eq!(
            process_command_impl(&v!(["prepend", "base/static/src/x.js"])).unwrap(),
            (PREPEND_DIRECTIVE.to_string(), None, "base/static/src/x.js".to_string())
        );
        // (directive, target, path) -- the target directives keep the target
        assert_eq!(
            process_command_impl(&v!(["after", "web/static/src/a.js", "web/static/src/b.js"])).unwrap(),
            (AFTER_DIRECTIVE.to_string(), Some("web/static/src/a.js".to_string()), "web/static/src/b.js".to_string())
        );
        assert_eq!(
            process_command_impl(&v!(["replace", "web/static/src/a.js", "web/static/src/b.js"])).unwrap(),
            (REPLACE_DIRECTIVE.to_string(), Some("web/static/src/a.js".to_string()), "web/static/src/b.js".to_string())
        );
        // an empty target reads as no target
        assert_eq!(
            process_command_impl(&v!(["before", null, "web/static/src/b.js"])).unwrap(),
            (BEFORE_DIRECTIVE.to_string(), None, "web/static/src/b.js".to_string())
        );
        // include (no target)
        assert_eq!(
            process_command_impl(&v!(["include", "web.assets_common"])).unwrap(),
            (INCLUDE_DIRECTIVE.to_string(), None, "web.assets_common".to_string())
        );
        // a scalar command is not subscriptable
        assert!(process_command_impl(&v!(42)).is_err());
        assert!(process_command_impl(&null).is_err());
    }

    /// `AssetPaths.append` (ir_asset.py:395): known paths are skipped, order
    /// preserved.
    #[test]
    fn test_asset_paths_append() {
        let mut asset_paths = AssetPaths::new();
        let paths = |names: &[&str]| -> Vec<GlobPath> {
            names
                .iter()
                .map(|name| GlobPath {
                    path: name.to_string(),
                    full_path: AssetFullPath::None,
                    last_modified: None,
                })
                .collect()
        };
        asset_paths.append(&paths(&["/a.js", "/b.js"]), "web.assets_common");
        assert_eq!(asset_paths.list.len(), 2);
        assert_eq!(asset_paths.list[0].path, "/a.js");
        assert_eq!(asset_paths.list[0].bundle, "web.assets_common");
        // re-appending known paths is a no-op
        asset_paths.append(&paths(&["/b.js", "/c.js"]), "web.assets_backend");
        assert_eq!(asset_paths.list.len(), 3);
        assert_eq!(asset_paths.list[1].path, "/b.js");
        assert_eq!(asset_paths.list[1].bundle, "web.assets_common", "the first bundle wins");
        assert_eq!(asset_paths.list[2].path, "/c.js");
        assert_eq!(asset_paths.list[2].bundle, "web.assets_backend");
    }

    /// `AssetPaths.insert` (ir_asset.py:402).
    #[test]
    fn test_asset_paths_insert() {
        let mut asset_paths = AssetPaths::new();
        let paths = |names: &[&str]| -> Vec<GlobPath> {
            names
                .iter()
                .map(|name| GlobPath {
                    path: name.to_string(),
                    full_path: AssetFullPath::None,
                    last_modified: None,
                })
                .collect()
        };
        asset_paths.append(&paths(&["/a.js", "/b.js"]), "bundle");
        // insert at the front
        asset_paths.insert(&paths(&["/pre.js"]), "bundle", 0);
        assert_eq!(
            asset_paths.list.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>(),
            ["/pre.js", "/a.js", "/b.js"]
        );
        // insert in the middle
        asset_paths.insert(&paths(&["/mid.js"]), "bundle", 2);
        assert_eq!(
            asset_paths.list.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>(),
            ["/pre.js", "/a.js", "/mid.js", "/b.js"]
        );
        // an index past the end clamps, like Python list slicing
        asset_paths.insert(&paths(&["/end.js"]), "bundle", 99);
        assert_eq!(
            asset_paths.list.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>(),
            ["/pre.js", "/a.js", "/mid.js", "/b.js", "/end.js"]
        );
        // a known path is not inserted
        asset_paths.insert(&paths(&["/a.js"]), "bundle", 0);
        assert_eq!(asset_paths.list.len(), 5);
    }

    /// `AssetPaths.remove` (ir_asset.py:411) and `index` (ir_asset.py:387).
    #[test]
    fn test_asset_paths_remove_and_index() {
        let mut asset_paths = AssetPaths::new();
        let paths = |names: &[&str]| -> Vec<GlobPath> {
            names
                .iter()
                .map(|name| GlobPath {
                    path: name.to_string(),
                    full_path: AssetFullPath::None,
                    last_modified: None,
                })
                .collect()
        };
        asset_paths.append(&paths(&["/a.js", "/b.js", "/c.js"]), "bundle");

        // index of a known path
        assert_eq!(asset_paths.index("/b.js", "bundle").unwrap(), 1);
        assert_eq!(asset_paths.index("/a.js", "bundle").unwrap(), 0);

        // removing unknown paths raises like Python
        let err = asset_paths.index("/nope.js", "bundle").unwrap_err();
        assert!(err.to_string().contains("not found in bundle bundle"), "{err}");
        let err = asset_paths.remove(&paths(&["/nope.js"]), "bundle").unwrap_err();
        assert!(err.to_string().contains("['/nope.js']"), "{err}");
        // removing nothing is fine (Python returns without raising)
        asset_paths.remove(&[], "bundle").unwrap();

        // removing known paths drops them all
        asset_paths.remove(&paths(&["/a.js", "/c.js"]), "bundle").unwrap();
        assert_eq!(
            asset_paths.list.iter().map(|entry| entry.path.as_str()).collect::<Vec<_>>(),
            ["/b.js"]
        );
        // the memo forgets them: they can be appended again
        asset_paths.append(&paths(&["/a.js"]), "bundle");
        assert_eq!(asset_paths.list.len(), 2);
        assert_eq!(asset_paths.index("/a.js", "bundle").unwrap(), 1);
    }

    /// `sort_module_manifests` (ir_asset.py:292-297): sorted by
    /// (not application, sequence, name) then topologically sorted.
    #[test]
    fn test_sort_module_manifests() {
        let manif = |name: &str, application: bool, sequence: i64, depends: &[&str]| TopoManifest {
            name: name.to_string(),
            depends: depends.iter().map(|d| d.to_string()).collect(),
            application,
            sequence,
        };
        // `base` sorts first (application, sequence 0) and is a dependency of
        // everything; `app_b` and `app_a` are applications; `mod_a`/`mod_b`
        // plain modules
        let sorted = sort_module_manifests(vec![
            manif("web", false, 100, &["base"]),
            manif("app_b", true, 10, &["mod_b"]),
            manif("mod_a", false, 100, &["base"]),
            manif("app_a", true, 10, &["mod_a"]),
            manif("mod_b", false, 100, &["base"]),
            manif("base", true, 0, &[]),
        ]);
        // applications (desc by name within the same sequence) and modules
        // sorted by name; dependencies before dependents
        assert_eq!(
            sorted,
            vec![
                "base".to_string(),
                "mod_a".to_string(),
                "app_a".to_string(),
                "mod_b".to_string(),
                "app_b".to_string(),
                "web".to_string(),
            ]
        );
        // a module outside the set (like 'base') is visited but not output
        let sorted = sort_module_manifests(vec![manif("x", false, 100, &["not_in_set"])]);
        assert_eq!(sorted, vec!["x".to_string()]);
    }

    /// The path helpers: `slash_join` mirrors `os.path.join` (an empty last
    /// part adds a trailing separator), `normpath` folds `.`/`..`.
    #[test]
    fn test_path_helpers() {
        assert_eq!(slash_join(&["base", "static", ""]), "base/static/");
        assert_eq!(slash_join(&["base", "static", "x.js"]), "base/static/x.js");
        assert_eq!(slash_join(&["/abs", "x.js"]), "/abs/x.js");
        assert_eq!(normpath("base/./static/../static/x.js"), "base/static/x.js");
        assert_eq!(normpath("/a/b/../c"), "/a/c");
        assert_eq!(normpath("a/b/../../c"), "c");
        assert_eq!(normpath("/.."), "/");
        assert_eq!(normpath(""), ".");
    }

    /// The model declaration: fields, directives and metadata.
    #[test]
    fn test_model_declaration() {
        let meta = IrAsset.meta();
        assert_eq!(meta.name.as_deref(), Some("ir.asset"));
        assert_eq!(meta.description.as_deref(), Some("Asset"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));

        let fields = IrAsset.fields();
        let directive = fields.iter().find(|f| f.name == "directive").unwrap();
        let odoo_orm::fields::FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } =
            &directive.args
        else {
            panic!("directive is not a static selection");
        };
        assert_eq!(pairs.len(), 7);
        assert_eq!(pairs[0], (APPEND_DIRECTIVE.to_string(), "Append".to_string()));
        assert_eq!(pairs[6], (INCLUDE_DIRECTIVE.to_string(), "Include".to_string()));
        let default_value = |field: &FieldDef| -> Option<Value> {
            match field.default.clone() {
                Some(odoo_orm::fields::MethodSpec::Static(value)) => Some(value),
                _ => None,
            }
        };
        let directive_default = default_value(directive);
        assert_eq!(directive_default.as_ref().and_then(Value::as_str), Some(APPEND_DIRECTIVE));

        let sequence = fields.iter().find(|f| f.name == "sequence").unwrap();
        assert_eq!(sequence.required, Some(true));
        assert_eq!(default_value(sequence).and_then(|v| v.as_i64()), Some(DEFAULT_SEQUENCE));
        let active = fields.iter().find(|f| f.name == "active").unwrap();
        assert_eq!(default_value(active).map(|v| v.is_truthy()), Some(true));

        // the directives used with a target
        assert_eq!(DIRECTIVES_WITH_TARGET, [AFTER_DIRECTIVE, BEFORE_DIRECTIVE, REPLACE_DIRECTIVE]);
    }

    /// `AssetPathEntry::to_value`: the 4-tuple shape with the sentinel marker.
    #[test]
    fn test_asset_path_entry_to_value() {
        let entry = AssetPathEntry {
            path: "/lib.js".to_string(),
            full_path: AssetFullPath::Path("/srv/x.js".to_string()),
            bundle: "bundle".to_string(),
            last_modified: Some(643636800.0),
        };
        let value = entry.to_value();
        assert_eq!(value.idx(0).and_then(Value::as_str), Some("/lib.js"));
        assert_eq!(value.idx(1).and_then(Value::as_str), Some("/srv/x.js"));
        assert_eq!(value.idx(2).and_then(Value::as_str), Some("bundle"));
        assert_eq!(value.idx(3).and_then(Value::as_f64), Some(643636800.0));

        let external = AssetPathEntry {
            path: "/lib.js".to_string(),
            full_path: AssetFullPath::External,
            bundle: "bundle".to_string(),
            last_modified: Some(-1.0),
        };
        let value = external.to_value();
        assert_eq!(value.idx(1).and_then(Value::as_str), Some(EXTERNAL_ASSET_MARKER));
        assert_eq!(value.idx(3).and_then(Value::as_f64), Some(-1.0));

        let virtual_ = AssetPathEntry {
            path: "/web.asset_frontend".to_string(),
            full_path: AssetFullPath::None,
            bundle: "bundle".to_string(),
            last_modified: None,
        };
        let value = virtual_.to_value();
        assert!(value.idx(1).unwrap().is_null());
        assert!(value.idx(3).unwrap().is_null());
    }
}
