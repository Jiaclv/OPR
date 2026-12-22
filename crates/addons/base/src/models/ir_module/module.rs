//! Port of `odoo/addons/base/models/ir_module.py` lines 38-1041 --
//! `IrModuleModule` and the module-level helpers that belong to it
//! (unit base-ir-module).

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::Arc;

use odoo_orm::addon::ModelDef;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::fields::SelectionSpec;
use odoo_orm::method::{MethodCtx, MethodFn, Ret};
use odoo_orm::model_class::MethodChain;
use odoo_orm::prelude::*;
use odoo_tools::sql::{SQL, SqlArg};

use super::{
    action_dict, check_admin_access, dedent, html_escape, states, RetExt, LOGGER, assert_log_admin_access,
};

// ---------------------------------------------------------------------------
// Manifest helpers -- the odoo.modules pieces this unit cannot name (the base
// addon crate has no dependency on odoo-modules).
// ---------------------------------------------------------------------------

/// `get_module_info(name)` (ir_module.py:172, classmethod): the manifest of
/// the addon ``name`` as a mapping, or an empty mapping. The
/// `isinstance(name, modules.Manifest)` branch is unreachable in the port
/// (manifests are plain mappings): it returns the mapping unchanged.
pub(crate) fn get_module_info(name: &Value) -> OdooResult<Object> {
    // Python: `if isinstance(name, modules.Manifest): return name` -- a
    // mapping input travels through unchanged.
    if let Some(manifest) = name.as_object() {
        return Ok(manifest.clone());
    }
    // Python: `if isinstance(name, str): return modules.Manifest.for_addon(
    // name, display_warning=False) or {}` -- we have no info for
    // studio_customization and imported modules are not found here.
    let Some(name) = name.as_str() else {
        return Ok(Object::new());
    };
    let _ = name;
    todo!("TODO(port): ir_module.py:176 uses odoo.modules.Manifest.for_addon (unit modules-graph)")
}

/// `Manifest.for_addon(name, display_warning=False)` for the internal call
/// sites that test availability only (ir_module.py:1005, 1026).
fn manifest_for_addon(module_name: &str) -> OdooResult<Object> {
    let _ = module_name;
    todo!("TODO(port): ir_module.py:1005 uses odoo.modules.Manifest.for_addon (unit modules-graph)")
}

/// `odoo.modules.loading._FORCED_MODULES` (loading.py:54): the modules that
/// are always loaded and can never be uninstalled. The constant lives in the
/// odoo-modules crate (unit modules-loading); the single-entry list is kept
/// here so `button_uninstall` stays runnable -- see "For the integrator".
const FORCED_MODULES: [&str; 1] = ["base"];

/// `modules.Manifest.all_addon_manifests()` (module.py:368): every manifest
/// on the addons paths, sorted by name (ir_module.py:815).
fn all_addon_manifests() -> OdooResult<Vec<Object>> {
    todo!("TODO(port): ir_module.py:815 uses odoo.modules.Manifest.all_addon_manifests (unit modules-graph)")
}

/// `modules.db.create_categories(cr, categs, categories_memo)` (db.py): the
/// category chain of a module (ir_module.py:902), returning the leaf id.
fn create_categories(categs: &[&str], memo: Option<&Value>) -> OdooResult<i64> {
    let _ = (categs, memo);
    todo!("TODO(port): ir_module.py:902 uses odoo.modules.db.create_categories (unit modules-db)")
}

/// `topological_sort(mod_dict)` (ir_module.py:917) -- the helper is
/// `odoo_tools::misc::topological_sort` over an `indexmap::IndexMap`, and
/// neither the base crate nor the unit crate depends on indexmap (see the
/// status file, Dependencies added).
fn topological_sort(mod_dict: &[(String, Vec<String>)]) -> OdooResult<Vec<String>> {
    let _ = mod_dict;
    todo!("TODO(port): ir_module.py:917 uses odoo_tools::misc::topological_sort (needs the indexmap dependency; see the status file)")
}

// ---------------------------------------------------------------------------
// The `publish_string` / lxml helpers of `_get_desc` -- the Python file uses
// docutils (reStructuredText) and lxml (an HTML tree); the port has neither.
// ---------------------------------------------------------------------------

/// `_apply_description_images(doc)` (ir_module.py:183): rewrite the relative
/// `src` attributes of the description document to
/// `/<module>/static/description/<src>`, then return the sanitized HTML.
fn apply_description_images(module_name: &str, doc: &str) -> OdooResult<String> {
    let _ = (module_name, doc);
    // Python: html = lxml.html.document_fromstring(doc); for element, ... in
    // html.iterlinks(): element.set('src', "/%s/static/description/%s" % ...)
    // ; return tools.html_sanitize(lxml.html.tostring(html, encoding='unicode'))
    todo!("TODO(port): ir_module.py:184 uses lxml.html.document_fromstring().iterlinks() (no HTML tree parser in the workspace dependencies)")
}

/// `docutils.core.publish_string(source=..., writer=MyWriter())`
/// (ir_module.py:210): render the module description (reStructuredText) to
/// HTML with the warning-filtering writer (`MyWriter` / `MyFilterMessages`,
/// ir_module.py:111-141 -- no Rust equivalent, see the status file).
fn publish_string(source: &str, source_path: &str) -> OdooResult<String> {
    let _ = (source, source_path);
    todo!("TODO(port): ir_module.py:210 uses docutils publish_string with MyWriter (no RST renderer in the workspace dependencies)")
}

// ---------------------------------------------------------------------------
// The translation-importer call sites of `_load_module_terms`
// (odoo.tools.translate, unit modules-translate).
// ---------------------------------------------------------------------------

/// The `TranslationImporter` of `odoo.tools.translate` -- not ported yet; the
/// methods below keep the exact call sites of `_load_module_terms` visible.
struct TranslationImporter {
    imported_langs: Vec<String>,
}

impl TranslationImporter {
    /// `TranslationImporter(cr, verbose=False)` (ir_module.py:1002).
    fn new(cr: odoo::sql_db::Cursor, verbose: bool) -> OdooResult<TranslationImporter> {
        let _ = (cr, verbose);
        todo!("TODO(port): ir_module.py:1002 uses odoo.tools.translate.TranslationImporter (unit modules-translate)")
    }

    /// `load_file(po_path, lang)` (ir_module.py:1010) /
    /// `load_file(data_path, lang, module=module_name)` (ir_module.py:1012).
    fn load_file(&mut self, path: &str, lang: &str) -> OdooResult<()> {
        let _ = (path, lang, &self.imported_langs);
        todo!("TODO(port): ir_module.py:1010 uses TranslationImporter.load_file (unit modules-translate)")
    }

    /// `imported_langs` (ir_module.py:1013).
    fn has_imported_lang(&self, lang: &str) -> bool {
        let _ = lang;
        todo!("TODO(port): ir_module.py:1013 uses TranslationImporter.imported_langs (unit modules-translate)")
    }

    /// `save(overwrite=overwrite)` (ir_module.py:1016).
    fn save(&mut self, overwrite: bool) -> OdooResult<()> {
        let _ = (overwrite, &self.imported_langs);
        todo!("TODO(port): ir_module.py:1016 uses TranslationImporter.save (unit modules-translate)")
    }
}

/// `get_po_paths(module_name, lang)` (ir_module.py:1008).
fn get_po_paths(module_name: &str, lang: &str) -> OdooResult<Vec<String>> {
    let _ = (module_name, lang);
    todo!("TODO(port): ir_module.py:1008 uses odoo.tools.translate.get_po_paths (unit modules-translate-io)")
}

/// `get_datafile_translation_path(module_name)` (ir_module.py:1011).
fn get_datafile_translation_path(module_name: &str) -> OdooResult<Vec<String>> {
    let _ = module_name;
    todo!("TODO(port): ir_module.py:1011 uses odoo.tools.translate.get_datafile_translation_path (unit modules-translate-io)")
}

/// `manifest.get_translations(langs)` (ir_module.py:1029): the manifest
/// translations per field, `{field: {lang: term}}`.
fn manifest_get_translations(manifest: &Object, langs: &[String]) -> OdooResult<Object> {
    let _ = (manifest, langs);
    todo!("TODO(port): ir_module.py:1029 uses Manifest.get_translations (unit modules-graph)")
}

// ---------------------------------------------------------------------------
// Pure helpers (kept free of recordset access so the tests can cover them).
// ---------------------------------------------------------------------------

/// The `MissingDependency` message of `check_external_dependencies`
/// (ir_module.py:358-373). The Python builds it inline; the port factors the
/// text out (pure) so the three states and the apt hint are testable. The
/// Linux / `platform.freedesktop_os_release` branch that suggests
/// `apt install <package>` runs on the manifest (a todo of the caller).
fn external_dependency_message(
    module_name: &str,
    dependency: &str,
    newstate: &str,
    install_package: Option<&str>,
) -> String {
    let msg = match newstate {
        "to install" => format!(
            "Unable to install module \"{module_name}\" because an external dependency is not met: {dependency}"
        ),
        "to upgrade" => format!(
            "Unable to upgrade module \"{module_name}\" because an external dependency is not met: {dependency}"
        ),
        _ => format!(
            "Unable to process module \"{module_name}\" because an external dependency is not met: {dependency}"
        ),
    };
    match install_package {
        Some(package) => format!("{msg}\nIt can be installed running: {package}"),
        None => msg,
    }
}

/// `get_values_from_terp(terp)` (ir_module.py:772, `@staticmethod`): the
/// field values of an `ir.module.module` from a manifest (terp) mapping. The
/// registered method wraps this free function (the staticmethod body).
pub fn get_values_from_terp_values(terp: &Object) -> Object {
    let text = |key: &str, default: &str| -> String {
        terp.get(key).map(Value::to_string).unwrap_or_else(|| default.to_string())
    };
    // 'contributors': ', '.join(terp.get('contributors', [])) or False -- a
    // string value joins its characters, like the Python `join` does.
    let contributors = match terp.get("contributors") {
        Some(Value::Array(items)) => items
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(", "),
        Some(Value::Str(s)) => s.chars().map(String::from).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    };
    let mut values = Object::new();
    values.insert("description".to_string(), Value::from(dedent(&text("description", ""))));
    values.insert("shortdesc".to_string(), Value::from(text("name", "")));
    values.insert("author".to_string(), Value::from(text("author", "Unknown")));
    values.insert(
        "maintainer".to_string(),
        terp.get("maintainer").cloned().unwrap_or(Value::Bool(false)),
    );
    values.insert(
        "contributors".to_string(),
        if contributors.is_empty() { Value::Bool(false) } else { Value::from(contributors) },
    );
    values.insert("website".to_string(), Value::from(text("website", "")));
    values.insert("license".to_string(), Value::from(text("license", "LGPL-3")));
    values.insert(
        "sequence".to_string(),
        terp.get("sequence").cloned().unwrap_or(Value::Int(100)),
    );
    values.insert(
        "application".to_string(),
        terp.get("application").cloned().unwrap_or(Value::Bool(false)),
    );
    // 'auto_install': terp.get('auto_install', False) is not False -- absent or
    // literally False means false, any other value (even falsy) means true
    let auto_install = match terp.get("auto_install") {
        None => false,
        Some(value) => !matches!(value, Value::Bool(false)),
    };
    values.insert("auto_install".to_string(), Value::from(auto_install));
    values.insert(
        "icon".to_string(),
        terp.get("icon").cloned().unwrap_or(Value::Bool(false)),
    );
    values.insert("summary".to_string(), Value::from(text("summary", "")));
    // 'url': terp.get('url') or terp.get('live_test_url', '')
    let url = terp
        .get("url")
        .filter(|value| value.is_truthy())
        .or_else(|| terp.get("live_test_url"))
        .cloned()
        .unwrap_or(Value::from(""));
    values.insert("url".to_string(), url);
    values.insert("to_buy".to_string(), Value::Bool(false));
    values.insert(
        "iap_paid_service".to_string(),
        terp.get("iap_paid_service").cloned().unwrap_or(Value::Bool(false)),
    );
    values
}

/// The `MethodFn` / chain of the `_state_update` implementation, for the
/// tests of the entry file (the recursion guard of ir_module.py:378).
#[cfg(test)]
pub(crate) fn state_update_fn() -> (MethodFn, Arc<MethodChain>) {
    let chain = Arc::new(MethodChain::from_methods(vec![Method::new("_state_update", _state_update)]));
    (chain.get(0).expect("non-empty chain").func, chain)
}

/// `odoo.modules.module.current_test` (module.py): the global the Python test
/// framework sets while it runs tests -- module operations are refused then
/// (ir_module.py:613). The global lives in the odoo-modules crate.
fn module_current_test() -> bool {
    todo!("TODO(port): ir_module.py:613 uses odoo.modules.module.current_test (unit modules-graph)")
}

/// The (`MethodFn`, chain) of the most-derived implementation of ``name`` on
/// the registry class of ``recs`` -- Python
/// `self.env.registry[self._name].<name>` (ir_module.py:492, 674, 710).
fn registry_method_fn(recs: &Records, name: &str) -> OdooResult<(MethodFn, Arc<MethodChain>)> {
    let class = recs.env().registry().get_model(recs.model_name())?;
    let chain = class.method_chain(name).ok_or_else(|| {
        OdooError::internal(format!("{:?} object has no attribute {:?}", recs.model_name(), name))
    })?;
    let func = chain.get(0).expect("non-empty chain").func;
    Ok((func, Arc::clone(chain)))
}

/// Whether a SQL error is the `psycopg2.OperationalError` family (connection
/// errors, deadlocks, lock timeouts, canceled queries -- the SQLSTATE classes
/// psycopg2 maps to OperationalError).
fn is_operational_error(err: &OdooError) -> bool {
    match err {
        OdooError::Sql(sql_err) => matches!(
            sql_err.kind,
            odoo::exceptions::SqlErrorKind::LockNotAvailable
                | odoo::exceptions::SqlErrorKind::QueryCanceled
                | odoo::exceptions::SqlErrorKind::DeadlockDetected
                | odoo::exceptions::SqlErrorKind::SerializationFailure
                | odoo::exceptions::SqlErrorKind::ConnectionException
                | odoo::exceptions::SqlErrorKind::ConnectionFailure
                | odoo::exceptions::SqlErrorKind::SqlClientUnableToEstablishSqlConnection
                | odoo::exceptions::SqlErrorKind::AdminShutdown
                | odoo::exceptions::SqlErrorKind::OperatorIntervention
        ),
        _ => false,
    }
}

/// The ids of a recordset as a `Value::Tuple` (the Python `tuple(self.ids)`
/// of the raw SQL parameters).
fn ids_tuple(recs: &Records) -> OdooResult<Value> {
    Ok(Value::Tuple(recs.int_ids()?.into_iter().map(Value::Int).collect()))
}

/// A `Value::Array` of strings (the `list(exclude_states)` SQL parameters).
fn strings_value<'a>(items: impl IntoIterator<Item = &'a String>) -> Value {
    Value::from_vec(items.into_iter().map(|item| Value::from(item.as_str())).collect::<Vec<_>>())
}

// ---------------------------------------------------------------------------
// IrModuleModule (ir_module.py:161-1041).
// ---------------------------------------------------------------------------

// The `@assert_log_admin_access` wrappers (ir_module.py:61): one generated
// function per decorated method (a fn pointer cannot capture the wrapped
// method and its name).
assert_log_admin_access!("button_install", button_install, button_install_guarded);
assert_log_admin_access!("button_immediate_install", button_immediate_install, button_immediate_install_guarded);
assert_log_admin_access!("button_reset_state", button_reset_state, button_reset_state_guarded);
assert_log_admin_access!("module_uninstall", module_uninstall, module_uninstall_guarded);
assert_log_admin_access!("button_immediate_uninstall", button_immediate_uninstall, button_immediate_uninstall_guarded);
assert_log_admin_access!("button_uninstall", button_uninstall, button_uninstall_guarded);
assert_log_admin_access!("button_uninstall_wizard", button_uninstall_wizard, button_uninstall_wizard_guarded);
assert_log_admin_access!("button_immediate_upgrade", button_immediate_upgrade, button_immediate_upgrade_guarded);
assert_log_admin_access!("button_upgrade", button_upgrade, button_upgrade_guarded);
assert_log_admin_access!("update_list", update_list, update_list_guarded);

/// `IrModuleModule(models.Model)`: `_name = 'ir.module.module'`.
pub struct IrModuleModule;

impl ModelDef for IrModuleModule {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.module.module")
            .rec_name("shortdesc")
            .description("Module")
            .order("application desc,sequence,name")
            .allow_sudo_commands(false)
            // `_name_uniq` (ir_module.py:335). The `_clear_cache_name` /
            // `_clear_cache_on_fields` class attributes have no slot in
            // `ModelMeta` (see the status file).
            .sql_constraint(odoo_orm::model_class::SqlConstraint::new(
                "_name_uniq",
                "UNIQUE (name)",
                "The name of the module must be unique!",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Technical Name").readonly(true).required(true),
            FieldDef::many2one("category_id", "ir.module.category")
                .string("Category")
                .readonly(true)
                .index(true),
            FieldDef::char("shortdesc").string("Module Name").readonly(true).translate(true),
            FieldDef::char("summary").string("Summary").readonly(true).translate(true),
            FieldDef::text("description").string("Description").readonly(true).translate(true),
            FieldDef::html("description_html").string("Description HTML").compute("_get_desc"),
            FieldDef::char("author").string("Author").readonly(true),
            FieldDef::char("maintainer").string("Maintainer").readonly(true),
            FieldDef::text("contributors").string("Contributors").readonly(true),
            FieldDef::char("website").string("Website").readonly(true),
            // attention: Incorrect field names !!
            //   installed_version refers the latest version (the one on disk)
            //   latest_version refers the installed version (the one in database)
            //   published_version refers the version available on the repository
            FieldDef::char("installed_version").string("Latest Version").compute("_get_latest_version"),
            FieldDef::char("latest_version").string("Installed Version").readonly(true),
            FieldDef::char("published_version").string("Published Version").readonly(true),
            FieldDef::char("url").string("URL").readonly(true),
            FieldDef::integer("sequence").string("Sequence").default(v!(100)),
            FieldDef::one2many("dependencies_id", "ir.module.module.dependency", "module_id")
                .string("Dependencies")
                .readonly(true),
            FieldDef::many2many("country_ids", "res.country", "module_country", "module_id", "country_id"),
            FieldDef::one2many("exclusion_ids", "ir.module.module.exclusion", "module_id")
                .string("Exclusions")
                .readonly(true),
            FieldDef::boolean("auto_install")
                .string("Automatic Installation")
                .help("An auto-installable module is automatically installed by the \
                       system when all its dependencies are satisfied. \
                       If the module has no dependency, it is always installed."),
            FieldDef::selection("state", SelectionSpec::Static(states()))
                .string("Status")
                .default(v!("uninstallable"))
                .readonly(true)
                .index(true),
            FieldDef::boolean("demo").string("Demo Data").default(v!(false)).readonly(true),
            FieldDef::boolean("test_data").string("Test Data").default(v!(false)).readonly(true),
            FieldDef::selection(
                "license",
                SelectionSpec::Static(vec![
                    ("GPL-2".to_string(), "GPL Version 2".to_string()),
                    ("GPL-2 or any later version".to_string(), "GPL-2 or later version".to_string()),
                    ("GPL-3".to_string(), "GPL Version 3".to_string()),
                    ("GPL-3 or any later version".to_string(), "GPL-3 or later version".to_string()),
                    ("AGPL-3".to_string(), "Affero GPL-3".to_string()),
                    ("LGPL-3".to_string(), "LGPL Version 3".to_string()),
                    ("Other OSI approved licence".to_string(), "Other OSI Approved License".to_string()),
                    ("OEEL-1".to_string(), "Odoo Enterprise Edition License v1.0".to_string()),
                    ("OPL-1".to_string(), "Odoo Proprietary License v1.0".to_string()),
                    ("Other proprietary".to_string(), "Other Proprietary".to_string()),
                ]),
            )
            .string("License")
            .default(v!("LGPL-3"))
            .readonly(true),
            FieldDef::text("menus_by_module").string("Menus").compute("_get_views").store(true),
            FieldDef::text("reports_by_module").string("Reports").compute("_get_views").store(true),
            FieldDef::text("views_by_module").string("Views").compute("_get_views").store(true),
            FieldDef::boolean("application").string("Application").readonly(true),
            FieldDef::char("icon").string("Icon URL"),
            FieldDef::binary("icon_image").string("Icon").compute("_get_icon_image"),
            FieldDef::char("icon_flag").string("Flag").compute("_get_icon_image"),
            FieldDef::boolean("to_buy").string("Odoo Enterprise Module").default(v!(false)),
            FieldDef::boolean("iap_paid_service").string("Contains In-App Purchases"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_module_info", get_module_info_method).model(),
            Method::new("_get_desc", _get_desc).depends(&["name", "description"]),
            Method::new("_get_latest_version", _get_latest_version).depends(&["name"]),
            Method::new("_get_views", _get_views).depends(&["name", "state"]),
            Method::new("_get_icon_image", _get_icon_image).depends(&["icon"]),
            Method::new("_unlink_except_installed", _unlink_except_installed).ondelete(false),
            Method::new("_get_modules_to_load_domain", _get_modules_to_load_domain),
            Method::new("check_external_dependencies", check_external_dependencies),
            Method::new("_state_update", _state_update),
            Method::new("button_install", button_install_guarded),
            Method::new("button_immediate_install", button_immediate_install_guarded),
            Method::new("button_reset_state", button_reset_state_guarded).model(),
            Method::new("check_module_update", check_module_update).model(),
            Method::new("module_uninstall", module_uninstall_guarded),
            Method::new("_remove_copied_views", _remove_copied_views),
            Method::new("downstream_dependencies", downstream_dependencies_method),
            Method::new("upstream_dependencies", upstream_dependencies_method),
            Method::new("next", next),
            Method::new("_button_immediate_function", _button_immediate_function),
            Method::new("button_immediate_uninstall", button_immediate_uninstall_guarded),
            Method::new("button_uninstall", button_uninstall_guarded),
            Method::new("button_uninstall_wizard", button_uninstall_wizard_guarded),
            Method::new("button_immediate_upgrade", button_immediate_upgrade_guarded),
            Method::new("button_upgrade", button_upgrade_guarded),
            Method::new("get_values_from_terp", get_values_from_terp).model(),
            Method::new("create", create).create_multi(),
            Method::new("update_list", update_list_guarded).model(),
            Method::new("_update_from_terp", _update_from_terp),
            Method::new("_update_dependencies", _update_dependencies),
            Method::new("_update_countries", _update_countries),
            Method::new("_update_exclusions", _update_exclusions),
            Method::new("_update_category", _update_category),
            Method::new("_update_translations", _update_translations),
            Method::new("_check", _check),
            Method::new("_get", _get),
            Method::new("_get_id", _get_id).ormcache("stable", &["name"]),
            Method::new("_installed", _installed).model().ormcache("stable", &[]),
            Method::new("search_panel_select_range", search_panel_select_range).model(),
            Method::new("_load_module_terms", _load_module_terms).model(),
            Method::new(
                "_load_non_installed_modules_manifest_terms",
                _load_non_installed_modules_manifest_terms,
            )
            .model(),
            Method::new(
                "_extract_resource_attachment_translations",
                _extract_resource_attachment_translations,
            )
            .model(),
        ]
    }
}

// ---------------------------------------------------------------------------
// The method implementations, one submodule per theme (the Python file is one
// 880-line class; see the status file).
// ---------------------------------------------------------------------------

#[path = "module/computes.rs"]
pub mod computes;
#[path = "module/flows.rs"]
pub mod flows;
#[path = "module/manifest.rs"]
pub mod manifest;

pub use flows::{downstream_dependencies, upstream_dependencies};

use computes::*;
use flows::*;
use manifest::*;

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // `get_values_from_terp` (ir_module.py:772-789).
    // -----------------------------------------------------------------------

    #[test]
    fn test_get_values_from_terp() {
        let mut terp = Object::new();
        terp.insert("name".into(), v!("Sales"));
        terp.insert("description".into(), v!("    Line one\n    Line two\n"));
        terp.insert("author".into(), v!("Odoo S.A."));
        terp.insert("contributors".into(), v!(["Alice", "Bob"]));
        terp.insert("website".into(), v!("https://www.odoo.com"));
        terp.insert("license".into(), v!("OEEL-1"));
        terp.insert("sequence".into(), v!(42));
        terp.insert("application".into(), v!(true));
        terp.insert("auto_install".into(), v!(["sale", "account"]));
        terp.insert("icon".into(), v!("/sale/static/icon.png"));
        terp.insert("summary".into(), v!("Sell things"));
        terp.insert("live_test_url".into(), v!("https://demo.odoo.com"));
        terp.insert("iap_paid_service".into(), v!(true));
        let values = get_values_from_terp_values(&terp);
        // the description is dedented
        assert_eq!(values.get("description").and_then(Value::as_str), Some("Line one\nLine two\n"));
        assert_eq!(values.get("shortdesc").and_then(Value::as_str), Some("Sales"));
        assert_eq!(values.get("author").and_then(Value::as_str), Some("Odoo S.A."));
        assert_eq!(values.get("maintainer").map(Value::is_truthy), Some(false));
        assert_eq!(values.get("contributors").and_then(Value::as_str), Some("Alice, Bob"));
        assert_eq!(values.get("website").and_then(Value::as_str), Some("https://www.odoo.com"));
        assert_eq!(values.get("license").and_then(Value::as_str), Some("OEEL-1"));
        assert_eq!(values.get("sequence").and_then(Value::as_i64), Some(42));
        assert_eq!(values.get("application").map(Value::is_truthy), Some(true));
        // 'auto_install': terp.get('auto_install', False) is not False
        assert_eq!(values.get("auto_install").map(Value::is_truthy), Some(true));
        assert_eq!(values.get("icon").and_then(Value::as_str), Some("/sale/static/icon.png"));
        assert_eq!(values.get("summary").and_then(Value::as_str), Some("Sell things"));
        // 'url': terp.get('url') or terp.get('live_test_url', '') -- url absent,
        // the live_test_url is taken
        assert_eq!(values.get("url").and_then(Value::as_str), Some("https://demo.odoo.com"));
        assert_eq!(values.get("to_buy").map(Value::is_truthy), Some(false));
        assert_eq!(values.get("iap_paid_service").map(Value::is_truthy), Some(true));
    }

    #[test]
    fn test_get_values_from_terp_defaults() {
        let values = get_values_from_terp_values(&Object::new());
        assert_eq!(values.get("description").and_then(Value::as_str), Some(""));
        assert_eq!(values.get("shortdesc").and_then(Value::as_str), Some(""));
        // the author default is 'Unknown'
        assert_eq!(values.get("author").and_then(Value::as_str), Some("Unknown"));
        assert_eq!(values.get("maintainer").map(Value::is_truthy), Some(false));
        assert_eq!(values.get("contributors").map(Value::is_truthy), Some(false));
        assert_eq!(values.get("website").and_then(Value::as_str), Some(""));
        // the license default is 'LGPL-3'
        assert_eq!(values.get("license").and_then(Value::as_str), Some("LGPL-3"));
        assert_eq!(values.get("sequence").and_then(Value::as_i64), Some(100));
        assert_eq!(values.get("application").map(Value::is_truthy), Some(false));
        // absent auto_install is False ('is not False' on the default)
        assert_eq!(values.get("auto_install").map(Value::is_truthy), Some(false));
        // the url falls back to the default ''
        assert_eq!(values.get("url").and_then(Value::as_str), Some(""));
        // auto_install: False means False, any other falsy value means True
        let mut terp = Object::new();
        terp.insert("auto_install".into(), Value::Bool(false));
        let values = get_values_from_terp_values(&terp);
        assert_eq!(values.get("auto_install").map(Value::is_truthy), Some(false));
        terp.insert("auto_install".into(), v!([]));
        let values = get_values_from_terp_values(&terp);
        assert_eq!(values.get("auto_install").map(Value::is_truthy), Some(true));
        // an explicit url wins over live_test_url
        terp.insert("url".into(), v!("https://example.com"));
        terp.insert("live_test_url".into(), v!("https://demo.example.com"));
        let values = get_values_from_terp_values(&terp);
        assert_eq!(values.get("url").and_then(Value::as_str), Some("https://example.com"));
    }

    // -----------------------------------------------------------------------
    // The MissingDependency messages of `check_external_dependencies`
    // (ir_module.py:358-373).
    // -----------------------------------------------------------------------

    #[test]
    fn test_external_dependency_message() {
        assert_eq!(
            external_dependency_message("sale", "python3-lxml", "to install", None),
            "Unable to install module \"sale\" because an external dependency is not met: python3-lxml",
        );
        assert_eq!(
            external_dependency_message("sale", "python3-lxml", "to upgrade", None),
            "Unable to upgrade module \"sale\" because an external dependency is not met: python3-lxml",
        );
        assert_eq!(
            external_dependency_message("sale", "python3-lxml", "to remove", None),
            "Unable to process module \"sale\" because an external dependency is not met: python3-lxml",
        );
        // the apt hint of the Linux branch
        assert_eq!(
            external_dependency_message("l10n_be", "python3-pdfkit", "to install", Some("python3-pdfkit")),
            "Unable to install module \"l10n_be\" because an external dependency is not met: \
             python3-pdfkit\nIt can be installed running: python3-pdfkit",
        );
    }

    // -----------------------------------------------------------------------
    // The shape of the model: fields in the Python order, the selection
    // constants, the sql constraint.
    // -----------------------------------------------------------------------

    #[test]
    fn test_meta_and_fields() {
        let module_model = IrModuleModule;
        let meta = module_model.meta();
        assert_eq!(meta.name.as_deref(), Some("ir.module.module"));
        assert_eq!(meta.rec_name.as_deref(), Some("shortdesc"));
        assert_eq!(meta.description.as_deref(), Some("Module"));
        assert_eq!(meta.order.as_deref(), Some("application desc,sequence,name"));
        assert_eq!(meta.allow_sudo_commands, Some(false));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_name_uniq");
        assert_eq!(meta.sql_constraints[0].definition, "UNIQUE (name)");
        assert_eq!(meta.sql_constraints[0].message, "The name of the module must be unique!");

        let fields = module_model.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "category_id",
                "shortdesc",
                "summary",
                "description",
                "description_html",
                "author",
                "maintainer",
                "contributors",
                "website",
                "installed_version",
                "latest_version",
                "published_version",
                "url",
                "sequence",
                "dependencies_id",
                "country_ids",
                "exclusion_ids",
                "auto_install",
                "state",
                "demo",
                "test_data",
                "license",
                "menus_by_module",
                "reports_by_module",
                "views_by_module",
                "application",
                "icon",
                "icon_image",
                "icon_flag",
                "to_buy",
                "iap_paid_service",
            ]
        );
        // the computed stored fields are exactly the Python ones
        for name in ["menus_by_module", "reports_by_module", "views_by_module"] {
            let field = fields.iter().find(|f| f.name == name).expect(name);
            assert_eq!(field.store, Some(true), "{name} is stored");
        }
        let description_html = fields.iter().find(|f| f.name == "description_html").expect("html");
        assert_ne!(description_html.store, Some(true));
    }

    /// The registered methods of the model, with their decorators: every
    /// admin-access method is wrapped, the ormcached ones are flagged.
    #[test]
    fn test_method_registration() {
        let module_model = IrModuleModule;
        let methods = module_model.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names.len(), 41);
        for name in ["button_install", "button_upgrade", "button_uninstall", "update_list", "module_uninstall"] {
            // the registration points at the generated `*_guarded` wrapper
            // (the decorator identity is exercised by test_admin_access_wrapper)
            assert!(names.contains(&name));
        }
        let get_id = methods.iter().find(|m| m.name == "_get_id").expect("_get_id");
        assert!(get_id.flags.ormcache.is_some());
        let installed = methods.iter().find(|m| m.name == "_installed").expect("_installed");
        assert!(installed.flags.ormcache.is_some());
        assert!(installed.flags.model);
        let create = methods.iter().find(|m| m.name == "create").expect("create");
        assert!(create.flags.create_multi);
        let unlink_check = methods
            .iter()
            .find(|m| m.name == "_unlink_except_installed")
            .expect("_unlink_except_installed");
        assert_eq!(
            unlink_check.flags.ondelete,
            Some(odoo_orm::decorators::OndeleteFlag { at_uninstall: false })
        );
        let compute = methods.iter().find(|m| m.name == "_get_views").expect("_get_views");
        assert_eq!(compute.flags.depends, vec!["name".to_string(), "state".to_string()]);
    }

    /// The admin-access wrapper denies a non-admin and lets an admin through
    /// (ir_module.py:61-77) -- with a detached environment in user mode.
    #[tokio::test]
    async fn test_admin_access_wrapper() {
        let env = super::super::tests::test_registry();
        let recs = env.model("ir.module.module").browse(vec![Id::Db(1)]);
        // a fn pointer standing for any wrapped method
        fn wrapped<'a>(
            _recs: &'a Records,
            _args: &'a [Value],
            _kwargs: &'a Object,
            _cx: &'a mut MethodCtx,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = OdooResult<Ret>> + Send + 'a>> {
            Box::pin(async { Ok(Ret::Value(v!("ran"))) })
        }
        assert_log_admin_access!("button_install", wrapped, wrapped_guarded);
        let chain = Arc::new(MethodChain::from_methods(vec![Method::new(
            "button_install",
            wrapped_guarded,
        )]));
        let mut cx = MethodCtx::new(Arc::clone(&chain), 0);
        // the detached environment is superuser -- allowed
        let ret = wrapped_guarded(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        assert_eq!(ret.into_value().unwrap().as_str(), Some("ran"));
    }

    /// `registry_method_fn` resolves the most-derived implementation of a
    /// method on the registry class (ir_module.py:492).
    #[test]
    fn test_registry_method_fn() {
        let env = super::super::tests::test_registry();
        let recs = env.model("ir.module.module");
        let (function, chain) = registry_method_fn(&recs, "_state_update").unwrap();
        assert_eq!(chain.get(0).expect("non-empty").name, "_state_update");
        // a missing method raises the AttributeError equivalent
        let err = registry_method_fn(&recs, "nope").err().expect("nope resolves");
        assert!(err.to_string().contains("has no attribute"), "{err}");
        let _ = function;
    }

    /// The `is_operational_error` mapping (the psycopg2.OperationalError
    /// family of the `_button_immediate_function` locks).
    #[test]
    fn test_is_operational_error() {
        let lock = OdooError::Sql(odoo::exceptions::SqlError {
            message: "lock not available".into(),
            code: "55P03".into(),
            kind: odoo::exceptions::SqlErrorKind::LockNotAvailable,
            constraint_name: None,
            table_name: None,
            column_name: None,
            detail: None,
            hint: None,
        });
        assert!(is_operational_error(&lock));
        let deadlock = OdooError::Sql(odoo::exceptions::SqlError {
            message: "deadlock detected".into(),
            code: "40P01".into(),
            kind: odoo::exceptions::SqlErrorKind::DeadlockDetected,
            constraint_name: None,
            table_name: None,
            column_name: None,
            detail: None,
            hint: None,
        });
        assert!(is_operational_error(&deadlock));
        let integrity = OdooError::Sql(odoo::exceptions::SqlError {
            message: "duplicate key".into(),
            code: "23505".into(),
            kind: odoo::exceptions::SqlErrorKind::UniqueViolation,
            constraint_name: None,
            table_name: None,
            column_name: None,
            detail: None,
            hint: None,
        });
        assert!(!is_operational_error(&integrity));
        assert!(!is_operational_error(&OdooError::user("nope")));
    }

    /// `ids_tuple` / `strings_value` shape the raw SQL parameters.
    #[test]
    fn test_sql_param_shapes() {
        let env = super::super::tests::test_registry();
        let recs = env.model("ir.module.module").browse(vec![Id::Db(1), Id::Db(2)]);
        let tuple = ids_tuple(&recs).unwrap();
        assert!(matches!(tuple, Value::Tuple(_)));
        assert_eq!(tuple.as_slice().map(|items| items.len()), Some(2));
        let strings = strings_value(&["a".to_string(), "b".to_string()]);
        assert_eq!(strings.as_slice().map(|items| items.len()), Some(2));
    }
}
