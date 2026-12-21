//! Port of `odoo/modules/loading.py` (unit: modules-loading): Modules (also
//! called addons) management — the data loading of a module graph and the
//! module loading of a registry (`load_modules`).
//!
//! Deviations from the Python source (also in the unit status file):
//! - Python builds the loading environment over the very registry it is
//!   loading (`assert registry is env.registry`). The Rust `Environment` can
//!   only hold a shared `Arc<Registry>` while the loading mutates the
//!   registry through `&mut`, so [`loading_environment`] builds the
//!   environments over a snapshot of the model classes taken when the loading
//!   starts and the mutations go to the caller's `&mut Registry`.
//! - `cr.sql_log_count` does not exist on the Rust cursor; the per-module
//!   query counts of the log lines use the global `odoo.sql_db.sql_counter`.
//! - The test suite machinery (`odoo.tests.loader`, unit tests-core) is
//!   reachable only through the [`set_test_loader`] hook: `odoo-modules`
//!   cannot depend on `odoo-tests`. Without a hook installed the loading
//!   takes the Python "suite without tests" path (`test_time` /
//!   `test_queries` stay 0, no failures log, "Modules loaded.").
//! - `registry._assertion_report` does not exist on the Rust `Registry` (it
//!   would be a server-start field, unit odoo-orm): the report is threaded
//!   as the `report` argument and stays `None` unless a test loader
//!   receives one.

use std::any::Any;
use std::collections::{BTreeSet, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use indexmap::IndexMap;
use once_cell::sync::Lazy;

use odoo::config;
use odoo::prelude::*;
use odoo::sql_db::{self, Cursor};
use odoo_tools::sql::{column_exists, table_exists};

use odoo_orm::addon::{LoadModulesOptions, ModuleLoader};
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;

use crate::convert::{ret_records, ret_value, ConvertMode as LoadMode, IdRef};
use crate::db as modules_db;
use crate::migration::{exec_script, MigrationManager, Stage};
use crate::module::{adapt_version, addon_registry, initialize_sys_path, load_openerp_module};
use crate::module_graph::{GraphMode, ModuleGraph, ModuleNode};

/// `_logger = logging.getLogger(__name__)`
const LOGGER: &str = "odoo.modules.loading";

/// `_FORCED_MODULES = ('base',)`
pub const _FORCED_MODULES: [&str; 1] = ["base"];
/// `MAX_REMOVED_MODULES = 50`
pub const MAX_REMOVED_MODULES: usize = 50;

/// `LoadKind = typing.Literal['data', 'demo']`: which manifest file list
/// `load_data` loads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadKind {
    /// `package.manifest['data']` (never noupdate)
    Data,
    /// `package.manifest['demo']` (always noupdate)
    Demo,
}

impl LoadKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LoadKind::Data => "data",
            LoadKind::Demo => "demo",
        }
    }

    /// `package.manifest[kind]`.
    fn file_list<'a>(self, package: &'a ModuleNode) -> &'a [String] {
        const EMPTY: &[String] = &[];
        package
            .manifest
            .as_ref()
            .map(|addon| match self {
                LoadKind::Data => &addon.manifest.data[..],
                LoadKind::Demo => &addon.manifest.demo[..],
            })
            .unwrap_or(EMPTY)
    }
}

/// Python `cr.sql_log_count`: the number of queries executed on the cursor.
/// The Rust cursor keeps no per-cursor counter, so the loading logs use the
/// global `odoo.sql_db.sql_counter` (deviation: the counts of the log lines
/// cover every cursor, like the Python "extra" counts do).
fn query_count() -> u64 {
    sql_db::sql_counter()
}

/// `[name for (name,) in cr.fetchall()]`.
async fn first_column_strings(cr: &Cursor) -> OdooResult<Vec<String>> {
    cr.fetchall()
        .await?
        .into_iter()
        .map(|mut row| {
            row.drain(..)
                .next()
                .and_then(|value| value.as_str().map(str::to_string))
                .ok_or_else(|| OdooError::internal("expected a string column value"))
        })
        .collect()
}

/// `Ret` -> `Object` (`get_values_from_terp` returns a dict); built on the
/// [`crate::convert::ret_value`] helper of the convert module.
fn ret_object(result: Ret) -> OdooResult<Object> {
    match ret_value(result)? {
        Value::Object(object) => Ok(object),
        other => Err(OdooError::internal(format!("expected a dict, got {}", other.py_repr()))),
    }
}

/// The `package.manifest` dict the Python source passes around, rebuilt from
/// the parsed manifest ([`crate::module::AddonManifest`]): the modeled keys
/// plus the `extra` ones.
fn manifest_value(package: &ModuleNode) -> OdooResult<Value> {
    let addon = package
        .manifest
        .as_ref()
        .ok_or_else(|| OdooError::internal(format!("module {}: no manifest", package.name)))?;
    let mut object = addon.manifest.extra.clone();
    object.insert("name".into(), Value::from(addon.manifest.name.clone()));
    object.insert("version".into(), Value::from(addon.manifest.version.clone()));
    object.insert("depends".into(), Value::from_vec(addon.manifest.depends.clone()));
    object.insert("data".into(), Value::from_vec(addon.manifest.data.clone()));
    object.insert("demo".into(), Value::from_vec(addon.manifest.demo.clone()));
    object.insert("license".into(), addon.manifest.license.clone().map_or(null, Value::from));
    object.insert("application".into(), Value::from(addon.manifest.application));
    object.insert("installable".into(), Value::from(addon.manifest.installable));
    object.insert("auto_install".into(), Value::from(addon.manifest.auto_install));
    object.insert("category".into(), addon.manifest.category.clone().map_or(null, Value::from));
    Ok(Value::Object(object))
}

/// Python: `env = api.Environment(cr, api.SUPERUSER_ID, {})` and
/// `assert registry is env.registry` — the loading environment shares the
/// registry it is loading. The Rust `Registry` is loaded through `&mut`
/// while `Environment` can only hold a shared `Arc`, so the environments of
/// the loading are built over a snapshot of the model classes taken when the
/// loading starts; the loading mutations go to the caller's `&mut Registry`.
/// Model classes added later in the loading are invisible to the environment
/// until unit orm-registry makes the loading-time registry fields
/// interior-mutable (see the status file).
fn loading_environment(registry: &Registry, cr: &Cursor) -> OdooResult<Environment> {
    let mut snapshot = Registry::init(&registry.db_name, Vec::new());
    for (model_name, class) in &registry.models {
        snapshot.set_model(model_name, Arc::clone(class));
    }
    Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), true, Arc::new(snapshot))
}

/// `convert_file(env, package.name, filename, idref, mode, noupdate=...)`
/// (loading.py:57) — the data-file importer of `crate::convert`
/// (unit modules-convert).
async fn load_data_file(
    env: &Environment,
    package: &ModuleNode,
    filename: &str,
    idref: &mut IdRef,
    mode: LoadMode,
    kind: LoadKind,
) -> OdooResult<()> {
    // noupdate = (kind == 'demo')
    crate::convert::convert_file(
        env,
        &package.name,
        filename,
        idref,
        mode,
        kind == LoadKind::Demo,
        None,
        None,
    )
    .await
}

/// `load_data(env, idref, mode, kind, package)` (loading.py:44).
///
/// noupdate is False, unless it is demo data
///
/// :returns: Whether a file was loaded
pub async fn load_data(
    env: &Environment,
    idref: &mut IdRef,
    mode: LoadMode,
    kind: LoadKind,
    package: &ModuleNode,
) -> OdooResult<bool> {
    let mut files: HashSet<String> = HashSet::new();
    for filename in kind.file_list(package) {
        if files.contains(filename) {
            log::warn!(
                target: LOGGER,
                "File {} is imported twice in module {} {}",
                filename,
                package.name,
                kind.as_str()
            );
        }
        files.insert(filename.to_string());

        log::info!(target: LOGGER, "loading {}/{}", package.name, filename);
        load_data_file(env, package, filename, idref, mode, kind).await?;
        env.cr().flush().await?; // run precommit hooks
    }

    Ok(!files.is_empty())
}

/// `load_demo(env, package, idref, mode)` (loading.py:63).
///
/// Loads demo data for the specified package.
pub async fn load_demo(env: &Environment, package: &ModuleNode, idref: &mut IdRef, mode: LoadMode) -> OdooResult<bool> {
    // try:
    //     if package.manifest.get('demo'):
    //         with env.cr.savepoint(flush=False):  # flush managed in load_data
    //             load_data(env(su=True, context=dict(env.context, install_demo=True)),
    //                       idref, mode, kind='demo', package=package)
    //     return True
    // except Exception:
    //     ... log the warning, record the demo failure, return False
    let mut savepoint = env.cr().savepoint(false).await?;
    let attempted: OdooResult<bool> = async {
        if package.manifest.as_ref().map_or(false, |addon| !addon.manifest.demo.is_empty()) {
            log::info!(target: LOGGER, "Module {}: loading demo", package.name);
            let mut context = env.context().clone();
            context.insert("install_demo".into(), Value::from(true));
            let demo_env = env.derived(None, Some(context), Some(true))?;
            let loaded = load_data(&demo_env, idref, mode, LoadKind::Demo, package).await?;
            savepoint.release().await?;
            return Ok(loaded);
        }
        Ok(true)
    }
    .await;
    if let Err(error) = attempted {
        // If we could not install demo data for this module
        // (`with` rolls the savepoint back before the exception escapes)
        savepoint.close(true).await?;
        log::warn!(
            target: LOGGER,
            "Module {} demo data failed to install, installed without demo data: {error}",
            package.name
        );

        let todo_record = env.ref_("base.demo_failure_todo", false).await?;
        let failure_model = env.try_model("ir.demo_failure").ok();
        if let Some(todo_record) = todo_record.filter(|record| !record.is_empty()) {
            if let Some(failure_model) = failure_model {
                todo_record.set("state", v!("open")).await?;
                // Python: Failure.create({'module_id': package.id,
                //                         'error': traceback.format_exc()})
                // — the port keeps the error message as the traceback.
                failure_model
                    .call(
                        "create",
                        &[v!({"module_id": package.id, "error": format!("{error}")})],
                        &Object::new(),
                    )
                    .await?;
            }
        }
        return Ok(false);
    }
    Ok(attempted?)
}

/// `force_demo(env)` (loading.py:88).
///
/// Forces the `demo` flag on all modules, and installs demo data for all
/// installed modules.
pub async fn force_demo(env: &Environment) -> OdooResult<()> {
    // assert env.registry.ready
    if !env.registry().ready {
        return Err(OdooError::internal("Need for a ready registry to force demo (assert env.registry.ready)"));
    }
    env.model("ir.config_parameter")
        .sudo(true)
        .call("set_int", &[v!("auth_password_policy.minlength"), v!(4)], &Object::new())
        .await?;
    env.cr().execute("UPDATE ir_module_module SET demo=True", &[]).await?;
    env.cr()
        .execute(
            "SELECT name FROM ir_module_module WHERE state IN ('installed', 'to upgrade', 'to remove')",
            &[],
        )
        .await?;
    let module_list = first_column_strings(env.cr()).await?;
    let mut graph = ModuleGraph::new(env.cr().clone(), GraphMode::Load);
    graph.extend(&module_list).await?;

    for package in graph.iter()? {
        load_demo(env, package, &mut IdRef::new(), LoadMode::Init).await?;
    }

    env.model("ir.module.module").call("invalidate_model", &[v!([v!("demo")])], &Object::new()).await?;

    // If demo data triggered module state changes (to install/upgrade/remove),
    // commit and rebuild registry to process button_install/upgrade calls.
    let states = v!([
        v!(["state", "in", Value::Tuple(vec![v!("to install"), v!("to upgrade"), v!("to remove")])])
    ]);
    let count = ret_value(env.model("ir.module.module").call("search_count", &[states], &Object::new()).await?)?
        .to_i64()
        .unwrap_or(0);
    if count > 0 {
        env.cr().commit().await?;
        // Registry.new(env.cr.dbname, update_module=True) — the port's
        // `registry_init::Registry::new_registry` derives `update_module`
        // from the install/upgrade/reinit lists and has no explicit flag
        // (Python forces True with empty lists here)
        todo!(
            "TODO(port): loading.py:111 uses Registry.new(update_module=True); \
             new_registry needs an explicit update_module flag (unit odoo-orm)"
        );
        // env.cr.rollback() follows the rebuild in the Python source
    }
    Ok(())
}

/// `load_module_graph(env, graph, update_module=False, report=None,
/// install_demo=True)` (loading.py:115). The `registry` argument is what
/// Python reads through `env.registry`; `report` stands for the
/// `OdooTestResult` of odoo.tests.result (handed to the [`test_loader`]
/// hook).
///
/// Load, upgrade and install not loaded module nodes in the ``graph`` for
/// ``registry``.
///
/// :param registry: the registry being loaded (Python: ``env.registry``)
/// :param env:
/// :param graph: graph of module nodes to load
/// :param update_module: whether to update modules or not
/// :param report: the test report of the loading (Python: `OdooTestResult`),
///     passed by reference so the loading can hand the same report down
/// :param install_demo: whether to attempt installing demo data for newly installed modules
pub async fn load_module_graph(
    registry: &mut Registry,
    env: &Environment,
    graph: &mut ModuleGraph,
    update_module: bool,
    report: &mut Option<&mut dyn Any>,
    install_demo: bool,
) -> OdooResult<()> {
    // assert isinstance(env.cr, odoo.sql_db.Cursor) — every Rust environment
    // carries a real cursor; the Python type check has no equivalent.
    // Python reads `Registry(self.cr.dbname)._force_upgrade_scripts`; during
    // a load that is the registry being loaded (see the status file).
    let force_upgrade_scripts = registry.force_upgrade_scripts().clone();
    let migrations = MigrationManager::new(env.cr().clone(), graph, &force_upgrade_scripts)?;
    let module_count = graph.len();
    log::info!(target: LOGGER, "loading {module_count} modules...");

    // register, instantiate and initialize models for each modules
    let t0 = Instant::now();
    let loading_extra_query_count = sql_db::sql_counter();
    let loading_cursor_query_count = query_count();

    let mut models_updated: BTreeSet<String> = BTreeSet::new();

    // the load order is computed once (Python: enumerate(graph)); the nodes
    // are re-fetched by name so the loop can mutate them through
    // `graph.node_mut` (Python mutates `package.demo` / `package.state` while
    // iterating, and `demo_installable` of the later nodes reads it)
    let load_order: Vec<String> =
        graph.iter()?.into_iter().map(|package| package.name.clone()).collect();
    for (position, module_name) in load_order.into_iter().enumerate() {
        let index = position + 1;
        let module_id = graph_node(graph, &module_name)?.id;

        if registry.init_modules.contains(&module_name) {
            continue;
        }

        let module_t0 = Instant::now();
        let module_cursor_query_count = query_count();
        let module_extra_query_count = sql_db::sql_counter();

        let update_operation = if update_module {
            let state = graph_node(graph, &module_name)?.state.clone();
            if state == "to install" {
                Some("install")
            } else if state == "to upgrade" {
                Some("upgrade")
            } else if registry.reinit_modules().contains(&module_name) {
                Some("reinit")
            } else {
                None
            }
        } else {
            None
        };
        // module_log_level = logging.DEBUG; INFO when updating
        let module_log_level = if update_operation.is_some() { log::Level::Info } else { log::Level::Debug };
        log::log!(
            target: LOGGER,
            module_log_level,
            "Loading module {} ({index}/{module_count})",
            module_name
        );

        if let Some(operation) = update_operation {
            if operation == "upgrade" || registry.force_upgrade_scripts().contains(&module_name) {
                if module_name != "base" {
                    registry._setup_models(env.cr(), Some(&[])).await?; // incremental setup
                }
                migrations.migrate_module(graph_node(graph, &module_name)?, Stage::Pre)?;
            }
            if module_name != "base" {
                env.flush_all().await?;
            }
        }

        load_openerp_module(&module_name)?;

        if update_operation == Some("install") {
            let pre_init = graph_node(graph, &module_name)?
                .manifest
                .as_ref()
                .and_then(|addon| addon.manifest.raw_value("pre_init_hook"))
                .filter(|hook| hook.is_truthy());
            if pre_init.is_some() {
                registry._setup_models(env.cr(), Some(&[])).await?; // incremental setup
                // getattr(py_module, pre_init)(env) — the hook function lives
                // in AddonDef.hooks, found through the addon registry
                run_addon_hook(env, &module_name, "pre_init_hook", |hooks| hooks.pre_init).await?;
            }
        }

        // registry.load(package) (registry.py:435): the module loader passes
        // the AddonDef.models() of the module (see the module loader hook)
        let addons = addon_registry()?;
        let addon = addons
            .iter()
            .find(|addon| addon.name == module_name)
            .ok_or_else(|| OdooError::internal(format!("No module named 'odoo.addons.{module_name}'")))?;
        let model_defs = (addon.models)();
        let mut model_names = registry.load_module(&module_name, &model_defs)?;

        if update_operation.is_some() {
            model_names =
                odoo_orm::model_classes::descendants_of(registry, &model_names, &["_inherit", "_inherits"])?;
            models_updated.extend(model_names.iter().cloned());
            for model_name in &model_names {
                registry.models_to_check.remove(model_name);
            }
            registry._setup_models(env.cr(), Some(&[])).await?; // incremental setup
            // registry.init_models(env.cr, model_names, {'module': package.name},
            //                      update_operation == 'install')
            let mut context = Object::new();
            context.insert("module".into(), Value::from(module_name.clone()));
            registry
                .init_models(env.cr(), &model_names, &context, update_operation == Some("install"))
                .await?;
        } else if update_module && graph_node(graph, &module_name)?.state != "to remove" {
            // The current module has simply been loaded. The models extended by this module
            // and for which we updated the schema, must have their schema checked again.
            // This is because the extension may have changed the model,
            // e.g. adding required=True to an existing field, but the schema has not been
            // updated by this module because it's not marked as 'to upgrade/to install'.
            let descendants =
                odoo_orm::model_classes::descendants_of(registry, &model_names, &["_inherit", "_inherits"])?;
            let to_check: BTreeSet<String> =
                descendants.into_iter().filter(|model_name| models_updated.contains(model_name)).collect();
            registry.models_to_check.extend(to_check);
        } else if update_module && graph_node(graph, &module_name)?.state == "to remove" {
            // For all model extented (with _inherit) in the package to uninstall, we need to
            // update ir.model / ir.model.fields along side not-null SQL constrains.
            registry.models_to_check.extend(model_names.iter().cloned());
        }

        // Can't put this line out of the loop: ir.module.module will be
        // registered by init_models() above.
        let mut module = if update_operation.is_some() {
            Some(env.model("ir.module.module").browse(vec![Id::Db(module_id)]))
        } else {
            None
        };
        if let Some(module) = &module {
            module.call("_check", &[], &Object::new()).await?;

            let mut idref: IdRef = IdRef::new();

            if update_operation == Some("install") {
                load_data(env, &mut idref, LoadMode::Init, LoadKind::Data, graph_node(graph, &module_name)?)
                    .await?;
                if install_demo && graph_node(graph, &module_name)?.demo_installable(graph) {
                    // package.demo = load_demo(env, package, idref, 'init')
                    let loaded = load_demo(
                        env,
                        graph_node(graph, &module_name)?,
                        &mut idref,
                        LoadMode::Init,
                    )
                    .await?;
                    graph_node_mut(graph, &module_name)?.demo = loaded;
                }
            } else {
                // 'upgrade' or 'reinit'
                // upgrading the module information
                let package = graph_node(graph, &module_name)?;
                let values = ret_object(
                    module.call("get_values_from_terp", &[manifest_value(package)?], &Object::new()).await?,
                )?;
                module.call("write", &[Value::Object(values)], &Object::new()).await?;
                let mode = if update_operation == Some("upgrade") { LoadMode::Update } else { LoadMode::Init };
                load_data(env, &mut idref, mode, LoadKind::Data, package).await?;
                if package.demo {
                    // package.demo = load_demo(env, package, idref, mode)
                    let loaded = load_demo(env, package, &mut idref, mode).await?;
                    graph_node_mut(graph, &module_name)?.demo = loaded;
                }
            }
            let demo = graph_node(graph, &module_name)?.demo;
            env.cr()
                .execute(
                    "UPDATE ir_module_module SET demo = %s WHERE id = %s",
                    &[Value::from(demo), Value::from(module_id)],
                )
                .await?;
            module.call("invalidate_model", &[v!([v!("demo")])], &Object::new()).await?;

            migrations.migrate_module(graph_node(graph, &module_name)?, Stage::Post)?;

            // Group reflection can be done only after loading the data
            env.model("ir.model.fields")
                .call("_reflect_field_groups", &[Value::from_vec(model_names.iter().cloned())], &Object::new())
                .await?;

            // Update translations for all installed languages
            let overwrite = config::config().i18n_overwrite;
            let mut kwargs = Object::new();
            kwargs.insert("overwrite".into(), Value::from(overwrite));
            module.call("_update_translations", &[], &kwargs).await?;
        }

        registry.init_modules.insert(module_name.clone());

        if let Some(operation) = update_operation {
            let module = module.as_ref().expect("an update operation implies the ir.module.module record");
            if operation == "install" {
                let post_init = graph_node(graph, &module_name)?
                    .manifest
                    .as_ref()
                    .and_then(|addon| addon.manifest.raw_value("post_init_hook"))
                    .filter(|hook| hook.is_truthy());
                if post_init.is_some() {
                    // getattr(py_module, post_init)(env) — the hook function
                    // lives in AddonDef.hooks, found through the addon registry
                    run_addon_hook(env, &module_name, "post_init_hook", |hooks| hooks.post_init).await?;
                }
            } else if operation == "upgrade" {
                // validate the views that have not been checked yet
                env.model("ir.ui.view")
                    .call("_validate_module_views", &[Value::from(module_name.clone())], &Object::new())
                    .await?;
            }

            registry.updated_modules.push(module_name.clone());

            let addon = graph_node(graph, &module_name)?
                .manifest
                .as_ref()
                .ok_or_else(|| OdooError::internal(format!("module {module_name}: no manifest")))?;
            let ver = adapt_version(&addon.manifest.version)?;
            // Set new modules and dependencies
            module.call("write", &[v!({"state": "installed", "latest_version": ver})], &Object::new()).await?;

            // package.state = 'installed' (loading.py:252)
            graph_node_mut(graph, &module_name)?.state = "installed".to_string();
            env.flush_all().await?;
            env.cr().commit().await?;
        }

        let mut test_time = 0.0f64;
        let mut test_queries: u64 = 0;
        let mut test_results: Option<TestRunSummary> = None;

        let update_from_config = {
            let cfg = config::config();
            !cfg.update.is_empty() || !cfg.init.is_empty() || !cfg.reinit.is_empty()
        };
        if config::config().test_enable && (update_operation.is_some() || !update_from_config) {
            // from odoo.tests import loader (unit tests-core) — the suite
            // machinery is reachable only through the test loader hook (see
            // [`set_test_loader`]); without a hook the suite stays empty and
            // the block is skipped (the Python "suite without tests" path)
            if let Some(loader) = test_loader() {
                let tests_t0 = Instant::now();
                let tests_q0 = sql_db::sql_counter();
                let suite_results = loader.run_module_suite(
                    &module_name,
                    report.as_mut().map(|report| &mut **report),
                )?;
                if suite_results.is_some() && report.is_none() {
                    // assert report is not None, "Missing report during tests"
                    return Err(OdooError::internal("Missing report during tests"));
                }
                if let Some(results) = suite_results {
                    test_time = tests_t0.elapsed().as_secs_f64();
                    test_queries = sql_db::sql_counter().saturating_sub(tests_q0);
                    test_results = Some(results);
                    // tests may have reset the environment: re-browse the
                    // module record (nothing later in the iteration reads it,
                    // so the rebinding is kept for the Python correspondence)
                    #[allow(unused_assignments)]
                    {
                        module = Some(env.model("ir.module.module").browse(vec![Id::Db(module_id)]));
                    }
                }
            }
        }

        let extra_queries =
            sql_db::sql_counter().saturating_sub(module_extra_query_count).saturating_sub(test_queries);
        let mut extras: Vec<String> = Vec::new();
        if test_queries > 0 {
            extras.push(format!("+{test_queries} test"));
        }
        if extra_queries > 0 {
            extras.push(format!("+{extra_queries} other"));
        }
        let elapsed = module_t0.elapsed().as_secs_f64();
        let test_suffix = if test_time > 0.0 { format!(" (incl. {test_time:.2}s test)") } else { String::new() };
        let extras_suffix = if extras.is_empty() { String::new() } else { format!(" ({})", extras.join(", ")) };
        let queries = query_count().saturating_sub(module_cursor_query_count);
        let message = format!("Module {module_name} loaded in {elapsed:.2}{test_suffix}, {queries} queries{extras_suffix}");
        log::log!(target: LOGGER, module_log_level, "{message}");
        // if test_results and not test_results.wasSuccessful():
        if let Some(results) = &test_results {
            if !results.was_successful {
                log::error!(
                    target: LOGGER,
                    "Module {}: {} failures, {} errors of {} tests",
                    module_name,
                    results.failures_count,
                    results.errors_count,
                    results.tests_run
                );
            }
        }
    }

    // `_logger.runbot("%s modules loaded in %.2fs, %s queries (+%s extra)",
    // ...)` — the port maps the RUNBOT level to INFO (odoo::netsvc); the
    // extra queries cover the tests, the notifications and any other closed
    // cursor.
    log::info!(
        target: LOGGER,
        "{} modules loaded in {:.2}, {} queries (+{} extra)",
        graph.len(),
        t0.elapsed().as_secs_f64(),
        query_count().saturating_sub(loading_cursor_query_count),
        sql_db::sql_counter().saturating_sub(loading_extra_query_count)
    );
    Ok(())
}

/// `graph[name]` (Python raises `KeyError` on a missing node).
fn graph_node<'a>(graph: &'a ModuleGraph, name: &str) -> OdooResult<&'a ModuleNode> {
    graph
        .get(name)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {}", Value::from(name).py_repr())))
}

/// A mutable `graph[name]` (the loading mutates `package.demo` /
/// `package.state`, which Python reaches through the node objects it holds).
fn graph_node_mut<'a>(graph: &'a mut ModuleGraph, name: &str) -> OdooResult<&'a mut ModuleNode> {
    graph
        .node_mut(name)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {}", Value::from(name).py_repr())))
}

/// `getattr(py_module, hook_name)(env)` (loading.py:180, 241, 548): the hook
/// functions live in `AddonDef.hooks`, found through the addon registry
/// ([`crate::module::addon_registry`]; odoo-modules cannot depend on the
/// addons registry crate, the server installs it with
/// `module::set_addon_registry`).
async fn run_addon_hook(
    env: &Environment,
    module_name: &str,
    hook_name: &str,
    which: fn(&odoo_orm::addon::AddonHooks) -> Option<odoo_orm::addon::AddonHook>,
) -> OdooResult<()> {
    let addons = addon_registry()?;
    let addon_hooks = addons
        .iter()
        .find(|addon| addon.name == module_name)
        .ok_or_else(|| OdooError::internal(format!("No module named 'odoo.addons.{module_name}'")))?
        .hooks;
    let hook = which(&addon_hooks).ok_or_else(|| {
        OdooError::internal(format!(
            "module 'odoo.addons.{module_name}' has no attribute '{hook_name}'"
        ))
    })?;
    // the hook receives an empty recordset carrying the loading environment
    // (its registry and cursor); the loading environment is the snapshot
    // registry (see loading_environment), so a hook on a model that is not
    // registered yet fails here until the environments share the live
    // registry
    let recs = env.try_model(module_name)?;
    let _ = hook(&recs).await?;
    Ok(())
}

/// The module names requested on the command line (`set(module_names)` with
/// `'all'` discarded) — the `_check_module_names` bookkeeping, factored out
/// so it can be tested without a database.
fn requested_module_names(module_names: impl IntoIterator<Item = String>) -> BTreeSet<String> {
    let mut mod_names: BTreeSet<String> = module_names.into_iter().collect();
    mod_names.remove("all");
    mod_names
}

/// The requested names missing from `known` — the second query of
/// `_check_module_names`, factored out so it can be tested without a
/// database (sorted, unlike the Python set, to keep the log deterministic).
fn incorrect_module_names(requested: &BTreeSet<String>, known: &[String]) -> Vec<String> {
    requested.iter().filter(|name| !known.contains(*name)).cloned().collect()
}

/// `_check_module_names(cr, module_names)` (loading.py:306).
pub async fn _check_module_names(cr: &Cursor, module_names: impl IntoIterator<Item = String>) -> OdooResult<()> {
    let mod_names = requested_module_names(module_names);
    if !mod_names.is_empty() {
        cr.execute(
            "SELECT count(id) AS count FROM ir_module_module WHERE name in %s",
            &[Value::Tuple(mod_names.iter().map(|name| Value::from(name.clone())).collect())],
        )
        .await?;
        let count = cr
            .fetchone()
            .await?
            .and_then(|mut row| row.drain(..).next())
            .and_then(|value| value.to_i64());
        // assert row is not None  # for typing
        if count != Some(mod_names.len() as i64) {
            // find out what module name(s) are incorrect:
            cr.execute("SELECT name FROM ir_module_module", &[]).await?;
            let known: Vec<String> = cr
                .dictfetchall()
                .await?
                .iter()
                .filter_map(|record| record.get("name").and_then(|value| value.as_str().map(str::to_string)))
                .collect();
            let incorrect_names = incorrect_module_names(&mod_names, &known);
            log::warn!(target: LOGGER, "invalid module names, ignored: {}", incorrect_names.join(", "));
        }
    }
    Ok(())
}

/// `load_modules(registry, cr, *, update_module=False, upgrade_modules=(),
/// install_modules=(), reinit_modules=(), new_db_demo=False)` (loading.py:320).
///
/// Load the modules for a registry object that has just been created.  This
/// function is part of Registry.new() and should not be used anywhere else.
///
/// :param registry: The new inited registry object used to load modules.
/// :param cr: the cursor of the registry being loaded
/// :param update_module: Whether to update (install, upgrade, or uninstall) modules.
/// :param upgrade_modules: A collection of module names to upgrade.
/// :param install_modules: A collection of module names to install.
/// :param reinit_modules: A collection of module names to reinitialize.
/// :param new_db_demo: Whether to install demo data for new database.
pub async fn load_modules(
    registry: &mut Registry,
    cr: &Cursor,
    update_module: bool,
    upgrade_modules: &[String],
    install_modules: &[String],
    reinit_modules: &[String],
    new_db_demo: bool,
) -> OdooResult<()> {
    initialize_sys_path();

    // prevent endless wait for locks on schema changes (during online
    // installs) if a concurrent transaction has accessed the table;
    // connection settings are automatically reset when the connection is
    // borrowed from the pool
    cr.execute("SET SESSION lock_timeout = '15s'", &[]).await?;
    if !modules_db::is_initialized(cr).await? {
        if !update_module {
            return Err(OdooError::internal(format!(
                "Database {} not initialized, you can force it with `-i base`",
                cr.dbname()
            )));
        }
        log::info!(target: LOGGER, "Initializing database {}", cr.dbname());
        modules_db::initialize(cr).await?;
    } else if reinit_modules.iter().any(|name| name == "base") {
        registry.reinit_modules().insert("base".to_string());
    }

    if upgrade_modules.iter().any(|name| name == "base") {
        cr.execute(
            "update ir_module_module set state=%s where name=%s and state=%s",
            &[v!("to upgrade"), v!("base"), v!("installed")],
        )
        .await?;
    }

    // STEP 1: LOAD BASE (must be done before module dependencies can be computed for later steps)
    let mut graph = ModuleGraph::new(cr.clone(), if update_module { GraphMode::Update } else { GraphMode::Load });
    graph.extend(&["base".to_string()]).await?;
    if graph.is_empty() {
        log::error!(target: LOGGER, "module base cannot be loaded! (hint: verify addons-path)");
        return Err(OdooError::internal("Module `base` cannot be loaded! (hint: verify addons-path)"));
    }
    if update_module && !upgrade_modules.is_empty() {
        let base = graph.get("base").ok_or_else(|| OdooError::internal("KeyError: 'base'"))?;
        let installed_version = base.installed_version.clone().unwrap_or_default();
        for pyfile in &config::config().pre_upgrade_scripts {
            exec_script(cr, &installed_version, pyfile, "base", Stage::Pre, None)?;
        }
    }

    if update_module && table_exists(cr, "ir_model_fields").await? {
        // determine the fields which are currently translated in the database
        cr.execute("SELECT model || '.' || name, translate FROM ir_model_fields WHERE translate IS NOT NULL", &[])
            .await?;
        for row in cr.fetchall().await? {
            let mut row = row.into_iter();
            let full_name = row
                .next()
                .and_then(|value| value.as_str().map(str::to_string))
                .ok_or_else(|| OdooError::internal("expected a string field name"))?;
            let translate = row.next().unwrap_or(Value::Null);
            // the registry field carries the string form of the column value
            // (`Mutex<IndexMap<String, String>>`, unit orm-registry); the
            // loading only ever reads the keys back
            registry.database_translated_fields().insert(full_name, translate.to_string());
        }

        // determine the fields which are currently company dependent in the database
        if column_exists(cr, "ir_model_fields", "company_dependent").await? {
            cr.execute("SELECT model || '.' || name FROM ir_model_fields WHERE company_dependent IS TRUE", &[])
                .await?;
            *registry.database_company_dependent_fields() = first_column_strings(cr).await?.into_iter().collect();
        }
    }

    // report = registry._assertion_report — the assertion report of the test
    // run (odoo.tests.result). The Rust `Registry` does not carry the field
    // (unit odoo-orm), so the report is `None` unless the server threads one;
    // the test loader hook ([`test_loader`]) receives it.
    let mut report: Option<&mut dyn Any> = None;
    let env = loading_environment(registry, cr)?;
    // Python: assert registry is env.registry — see loading_environment.
    load_module_graph(registry, &env, &mut graph, update_module, &mut report, new_db_demo).await?;

    // Python: `load_lang = tools.config._cli_options.pop('load_language',
    // None)` — the option is consumed once; the port reads it and clears it.
    let load_lang = config::config().language.clone();
    if load_lang.is_some() {
        config::update_config(|cfg| cfg.language = None);
    }
    if load_lang.is_some() || update_module {
        // some base models are used below, so make sure they are set up
        registry._setup_models(cr, Some(&[])).await?; // incremental setup
    }

    if let Some(load_lang) = &load_lang {
        for lang in load_lang.split(',') {
            // tools.translate.load_language(cr, lang) (translate.py:2415)
            crate::translate_io::load_language(cr, lang).await?;
        }
    }

    // STEP 2: Mark other modules to be loaded/updated
    if update_module {
        let module_model = env.model("ir.module.module");
        log::info!(target: LOGGER, "updating modules list");
        module_model.call("update_list", &[], &Object::new()).await?;

        _check_module_names(cr, install_modules.iter().chain(upgrade_modules.iter()).cloned()).await?;

        if !install_modules.is_empty() {
            let domain = v!([
                v!(["state", "=", "uninstalled"]),
                v!(["name", "in", Value::Tuple(install_modules.iter().map(|name| v!(name.clone())).collect())]),
            ]);
            let modules = ret_records(module_model.call("search", &[domain], &Object::new()).await?)?;
            if !modules.is_empty() {
                modules.call("button_install", &[], &Object::new()).await?;
            }
        }

        if !upgrade_modules.is_empty() {
            let domain = v!([
                v!(["state", "in", Value::Tuple(vec![v!("installed"), v!("to upgrade")])]),
                v!(["name", "in", Value::Tuple(upgrade_modules.iter().map(|name| v!(name.clone())).collect())]),
            ]);
            let modules = ret_records(module_model.call("search", &[domain], &Object::new()).await?)?;
            if !modules.is_empty() {
                modules.call("button_upgrade", &[], &Object::new()).await?;
            }
        }

        if !reinit_modules.is_empty() {
            let domain = v!([
                v!(["state", "in", Value::Tuple(vec![v!("installed"), v!("to upgrade")])]),
                v!(["name", "in", Value::Tuple(reinit_modules.iter().map(|name| v!(name.clone())).collect())]),
            ]);
            let modules = ret_records(module_model.call("search", &[domain], &Object::new()).await?)?;
            // reinit_modules = modules.downstream_dependencies(
            //     exclude_states=('uninstalled', 'uninstallable', 'to remove', 'to install')) + modules
            let mut kwargs = Object::new();
            kwargs.insert(
                "exclude_states".into(),
                Value::Tuple(vec![v!("uninstalled"), v!("uninstallable"), v!("to remove"), v!("to install")]),
            );
            let downstream = ret_records(modules.call("downstream_dependencies", &[], &kwargs).await?)?;
            let reinit_records = downstream.concat_one(&modules)?;
            let names = ret_value(reinit_records.call("mapped", &[v!("name")], &Object::new()).await?)?;
            // registry._reinit_modules.update(m for m in reinit_modules.mapped('name')
            //     if m not in graph._imported_modules)
            let imported = graph.imported_modules().await?;
            if let Some(names) = names.as_array() {
                for name in names.iter().filter_map(|value| value.as_str().map(str::to_string)) {
                    if !imported.contains(&name) {
                        registry.reinit_modules().insert(name);
                    }
                }
            }
        }

        env.flush_all().await?;
        cr.execute("update ir_module_module set state=%s where name=%s", &[v!("installed"), v!("base")])
            .await?;
        module_model.call("invalidate_model", &[v!([v!("state")])], &Object::new()).await?;
    }

    // STEP 3: Load marked modules (skipping base which was done in STEP 1)
    // loop this step in case extra modules' states are changed to 'to install'/'to update' during loading

    graph.extend(&_FORCED_MODULES.iter().map(|name| name.to_string()).collect::<Vec<_>>()).await?;
    for module_name in _FORCED_MODULES {
        let module = graph_node(&graph, module_name)?;
        // `KeyError` means some direct or indirect dependencies
        // are missing for the forced modules.
        if module.state != "installed" && module.state != "to install" && module.state != "to upgrade" {
            // module.state = 'to install'
            graph_node_mut(&mut graph, module_name)?.state = "to install".to_string();
        }
    }

    loop {
        let states = if update_module {
            Value::Tuple(vec![v!("installed"), v!("to upgrade"), v!("to remove"), v!("to install")])
        } else {
            Value::Tuple(vec![v!("installed"), v!("to upgrade"), v!("to remove")])
        };
        cr.execute("SELECT name from ir_module_module WHERE state IN %s", &[states]).await?;
        let mut module_list: Vec<String> = Vec::new();
        for row in cr.fetchall().await? {
            let name = row
                .into_iter()
                .next()
                .and_then(|value| value.as_str().map(str::to_string))
                .ok_or_else(|| OdooError::internal("expected a string module name"))?;
            if !graph.contains(&name) {
                module_list.push(name);
            }
        }
        if module_list.is_empty() {
            break;
        }
        graph.extend(&module_list).await?;
        log::debug!(target: LOGGER, "Updating graph with {} more modules", module_list.len());
        let updated_modules_count = registry.updated_modules.len();
        load_module_graph(registry, &env, &mut graph, update_module, &mut report, true).await?;
        if registry.updated_modules.len() == updated_modules_count {
            break;
        }
    }

    if update_module {
        // set up the registry without the patch for translated fields
        let database_translated_fields: IndexMap<String, String> =
            std::mem::take(&mut *registry.database_translated_fields());
        registry._setup_models(cr, Some(&[])).await?; // incremental setup
        // determine which translated fields should no longer be translated,
        // and make their model fix the database schema
        let mut models_to_untranslate: BTreeSet<String> = BTreeSet::new();
        for full_name in database_translated_fields.keys() {
            // model_name, field_name = full_name.rsplit('.', 1)
            let Some((model_name, field_name)) = full_name.rsplit_once('.') else {
                return Err(OdooError::internal(format!(
                    "not enough values to unpack (expected 2, got less) in {full_name:?}"
                )));
            };
            if registry.contains(model_name) {
                let field = registry.get(model_name).and_then(|class| class.fields.get(field_name));
                if field.map_or(false, |field| !field.is_translated()) {
                    log::debug!(
                        target: LOGGER,
                        "Making field {} non-translated",
                        field.map(|field| field.name.as_str()).unwrap_or_default()
                    );
                    models_to_untranslate.insert(model_name.to_string());
                }
            }
        }
        // registry.init_models(cr, list(models_to_untranslate), {'models_to_check': True})
        let mut context = Object::new();
        context.insert("models_to_check".into(), Value::from(true));
        registry
            .init_models(cr, &models_to_untranslate.into_iter().collect::<Vec<_>>(), &context, true)
            .await?;
    }

    registry.loaded = true;
    registry._setup_models(cr, None).await?;

    // check that all installed modules have been loaded by the registry
    let module_model = env.model("ir.module.module");
    let domain = ret_value(module_model.call("_get_modules_to_load_domain", &[], &Object::new()).await?)?;
    let mut kwargs = Object::new();
    kwargs.insert("order".into(), v!("name"));
    let modules = ret_records(
        module_model.call("search_fetch", &[domain, v!([v!("name")])], &kwargs).await?,
    )?;
    let names = ret_value(modules.call("mapped", &[v!("name")], &Object::new()).await?)?;
    let missing: Vec<String> = names
        .as_array()
        .map(|items| items.iter().filter_map(|value| value.as_str().map(str::to_string)).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|name| !graph.contains(name))
        .collect();
    if !missing.is_empty() {
        log::error!(
            target: LOGGER,
            "Some modules are not loaded, some dependencies or manifest may be missing: {missing:?}"
        );
    }

    // STEP 3.5: execute migration end-scripts
    if update_module {
        let force_upgrade_scripts = registry.force_upgrade_scripts().clone();
        let migrations = MigrationManager::new(cr.clone(), &graph, &force_upgrade_scripts)?;
        for package in graph.iter()? {
            migrations.migrate_module(package, Stage::End)?;
        }
    }

    // check that new module dependencies have been properly installed after a migration/upgrade
    cr.execute("SELECT name from ir_module_module WHERE state IN ('to install', 'to upgrade')", &[])
        .await?;
    let mut module_list = first_column_strings(cr).await?;
    if !module_list.is_empty() {
        module_list.sort();
        log::error!(
            target: LOGGER,
            "Some modules have inconsistent states, some dependencies may be missing: {module_list:?}"
        );
    }

    // STEP 3.6: apply remaining constraints in case of an upgrade
    registry.finalize_constraints(cr).await?;

    // STEP 4: Finish and cleanup installations
    if update_module {
        env.transaction().will_change_registry();
    }
    if !registry.updated_modules.is_empty() {
        cr.execute("SELECT model from ir_model", &[]).await?;
        for row in cr.fetchall().await? {
            let model = row
                .into_iter()
                .next()
                .and_then(|value| value.as_str().map(str::to_string))
                .ok_or_else(|| OdooError::internal("expected a string model name"))?;
            if registry.contains(&model) {
                let mut kwargs = Object::new();
                kwargs.insert("log".into(), Value::from(true));
                env.model(&model).call("_check_removed_columns", &[], &kwargs).await?;
            } else if log::log_enabled!(log::Level::Info) {
                // more an info that a warning...
                // `_logger.runbot(...)` — RUNBOT maps to INFO (odoo::netsvc)
                log::info!(
                    target: LOGGER,
                    "Model {model} is declared but cannot be loaded! (Perhaps a module was partially removed or renamed)"
                );
            }
        }

        // Cleanup orphan records
        env.model("ir.model.data")
            .call(
                "_process_end",
                &[Value::from_vec(registry.updated_modules.iter().cloned())],
                &Object::new(),
            )
            .await?;
        // Cleanup cron
        if let Some(vacuum_cron) = env.ref_("base.autovacuum_job", false).await? {
            // trigger after a small delay to give time for assets to regenerate
            let at = chrono::Local::now().naive_local() + chrono::Duration::minutes(1);
            let mut kwargs = Object::new();
            kwargs.insert("at".into(), Value::from(at));
            vacuum_cron.call("_trigger", &[], &kwargs).await?;
        }

        // Compute the groups as light or regular
        // When `_apply_group_regular()` runs, thes groups already exists in the
        // database, but the overrides of `_get_light_group_xmlids` is not yet in
        // the registry (Modules load one by one, models first then data).  As a
        // result, the group is categorized as regular and linked to
        // `base.group_user_regular`, and no subsequent process runs to update
        // it.  Redo the classification now that every module is in.
        env.model("res.groups").call("_apply_group_regular", &[], &Object::new()).await?;

        // Commit once everything is installed and clean
        env.cr().commit().await?;
    }

    // STEP 5: Uninstall modules to remove
    if update_module {
        // Remove records referenced from ir_model_data for modules to be
        // removed (and removed the references from ir_model_data).
        cr.execute("SELECT name, id FROM ir_module_module WHERE state=%s", &[v!("to remove")]).await?;
        let mut modules_to_remove: IndexMap<String, i64> = IndexMap::new();
        for row in cr.fetchall().await? {
            let mut row = row.into_iter();
            let name = row
                .next()
                .and_then(|value| value.as_str().map(str::to_string))
                .ok_or_else(|| OdooError::internal("expected a string module name"))?;
            let id_ = row
                .next()
                .and_then(|value| value.to_i64())
                .ok_or_else(|| OdooError::internal("expected an int module id"))?;
            modules_to_remove.insert(name, id_);
        }
        if !modules_to_remove.is_empty() {
            // static_modules, imported_modules = tools.partition(
            //     lambda m: m in graph, modules_to_remove)
            let imported_modules: Vec<String> =
                modules_to_remove.keys().filter(|name| !graph.contains(*name)).cloned().collect();
            let removing_modules: Vec<String> = if !imported_modules.is_empty() {
                // remove all imported modules (not in graph) together to avoid checking dependencies between them
                imported_modules.clone()
            } else {
                // remove at most MAX_REMOVED_MODULES in inverse order of dependencies
                let mut removing: Vec<String> = graph
                    .iter()?
                    .into_iter()
                    .rev()
                    .filter(|package| modules_to_remove.contains_key(&package.name))
                    .map(|package| package.name.clone())
                    .collect();
                removing.truncate(MAX_REMOVED_MODULES);
                removing
            };

            registry.uninstalling_modules = removing_modules.iter().cloned().collect();
            if imported_modules.is_empty() {
                for name in &removing_modules {
                    let node = graph_node(&graph, name)?;
                    let uninstall_hook = node
                        .manifest
                        .as_ref()
                        .and_then(|addon| addon.manifest.raw_value("uninstall_hook"))
                        .filter(|hook| hook.is_truthy());
                    if uninstall_hook.is_some() {
                        // getattr(py_module, uninstall_hook)(env) — the hook
                        // function lives in AddonDef.hooks, found through the
                        // addon registry
                        run_addon_hook(&env, name, "uninstall_hook", |hooks| hooks.uninstall).await?;
                        env.flush_all().await?;
                    }
                }
            }
            let ids: Vec<i64> = removing_modules.iter().map(|name| modules_to_remove[name.as_str()]).collect();
            let module = env.model("ir.module.module").browse(ids);
            module.call("module_uninstall", &[], &Object::new()).await?;

            registry.loaded = false;
            log::info!(target: LOGGER, "Reloading registry once more after uninstalling modules");
            return Ok(());
        }
    }

    // STEP 5.5: Verify extended fields on every model
    // This will fix the schema of all models in a situation such as:
    //   - module A is loaded and defines model M;
    //   - module B is installed/upgraded and extends model M;
    //   - module C is loaded and extends model M;
    //   - module B and C depend on A but not on each other;
    // The changes introduced by module C are not taken into account by the upgrade of B.
    if update_module {
        // We need to fix custom fields for which we have dropped the not-null constraint.
        cr.execute("SELECT DISTINCT model FROM ir_model_fields WHERE state = 'manual'", &[]).await?;
        for row in cr.fetchall().await? {
            let model_name = row
                .into_iter()
                .next()
                .and_then(|value| value.as_str().map(str::to_string))
                .ok_or_else(|| OdooError::internal("expected a string model name"))?;
            if registry.contains(&model_name) {
                registry.models_to_check.insert(model_name);
            }
        }
    }
    if !registry.models_to_check.is_empty() {
        // Doesn't check models that didn't exist anymore, it might happen during uninstallation
        let kept: BTreeSet<String> =
            registry.models_to_check.iter().filter(|model| registry.contains(model)).cloned().collect();
        registry.models_to_check = kept;
        // registry.init_models(cr, registry._models_to_check,
        //                      {'models_to_check': True, 'update_custom_fields': True})
        let models_to_check: Vec<String> = registry.models_to_check.iter().cloned().collect();
        let mut context = Object::new();
        context.insert("models_to_check".into(), Value::from(true));
        context.insert("update_custom_fields".into(), Value::from(true));
        registry.init_models(cr, &models_to_check, &context, true).await?;
    }

    // STEP 6: verify custom views on every model
    if update_module {
        let view = env.model("ir.ui.view");
        for model in registry.iter() {
            // try: View._validate_custom_views(model)
            // except Exception as e: log the warning
            let result = view.call("_validate_custom_views", &[Value::from(model.clone())], &Object::new()).await;
            if let Err(error) = result {
                log::warn!(target: LOGGER, "invalid custom view(s) for model {model}: {error}");
            }
        }
    }

    // if not registry._assertion_report or registry._assertion_report.wasSuccessful():
    //     _logger.info('Modules loaded.')
    // else:
    //     _logger.error('At least one test failed when loading the modules.')
    // — the report lives on the test loader hook (the Rust Registry has no
    // _assertion_report field); no hook installed means no report: Python's
    // first branch
    match test_loader().map(|loader| loader.report_was_successful()) {
        None | Some(None) | Some(Some(true)) => {
            log::info!(target: LOGGER, "Modules loaded.");
        }
        Some(Some(false)) => {
            log::error!(target: LOGGER, "At least one test failed when loading the modules.");
        }
    }

    // STEP 9: call _register_hook on every model
    // This is done *exactly once* when the registry is being loaded. See the
    // management of those hooks in `Registry._setup_models__`: all the calls to
    // _setup_models__() done here do not mess up with hooks, as registry.ready
    // is False.
    for model_name in env.model_names() {
        let model = env.try_model(model_name)?;
        model.call("_register_hook", &[], &Object::new()).await?;
    }
    env.flush_all().await?;

    // STEP 10: check that we can trust nullable columns
    registry.check_null_constraints(cr).await?;
    Ok(())
}

/// `reset_modules_state(cr)` (loading.py:601).
///
/// Resets modules flagged as "to x" to their original state
///
/// Warning, this function was introduced in response to commit 763d714
/// which locks cron jobs for dbs which have modules marked as 'to %'.
/// The goal of this function is to be called ONLY when module
/// installation/upgrade/uninstallation fails, which is the only known case
/// for which modules can stay marked as 'to %' for an indefinite amount
/// of time
pub async fn reset_modules_state(cr: &Cursor) -> OdooResult<()> {
    if !table_exists(cr, "ir_module_module").await? {
        log::info!(target: LOGGER, "skipping reset_modules_state, ir_module_module table does not exists");
        return Ok(());
    }
    cr.execute("UPDATE ir_module_module SET state='installed' WHERE state IN ('to remove', 'to upgrade')", &[])
        .await?;
    cr.execute("UPDATE ir_module_module SET state='uninstalled' WHERE state='to install'", &[]).await?;
    log::warn!(target: LOGGER, "Transient module states were reset");
    Ok(())
}

/// The outcome of a module test run (the fields of `OdooTestResult` the
/// loading reads, loading.py:262-297).
#[derive(Debug, Clone, Copy, Default)]
pub struct TestRunSummary {
    /// `test_results.failures_count`
    pub failures_count: u64,
    /// `test_results.errors_count`
    pub errors_count: u64,
    /// `test_results.testsRun`
    pub tests_run: u64,
    /// `test_results.wasSuccessful()`
    pub was_successful: bool,
}

/// The test suite machinery of `odoo.tests` (unit tests-core), installed as a
/// hook so odoo-modules does not depend on odoo-tests (which depends on every
/// addon crate). The server installs it at startup when `--test-enable` is
/// on, together with the module loader hook.
pub trait TestLoader: Send + Sync {
    /// `suite = loader.make_suite([module_name], 'at_install')` followed by
    /// `test_results = loader.run_suite(suite, global_report=report)` — the
    /// report merge (`report.update(test_results)`) is the hook's job.
    /// `Ok(None)` when the suite has no test (`if suite.countTestCases():`),
    /// in which case the loading keeps `test_time`/`test_queries` at zero and
    /// skips the module re-browse.
    fn run_module_suite(
        &self,
        module_name: &str,
        report: Option<&mut dyn Any>,
    ) -> OdooResult<Option<TestRunSummary>>;

    /// `registry._assertion_report.wasSuccessful()`; `None` when no report is
    /// installed (Python `if not registry._assertion_report`). The Rust
    /// `Registry` does not carry `_assertion_report` (unit odoo-orm), so the
    /// report lives with the hook.
    fn report_was_successful(&self) -> Option<bool>;
}

/// The installed test loader ([`set_test_loader`]). A plain lock instead of a
/// `OnceLock` so the tests can install one and restore the previous state
/// (the module loader hook, set only once per server, uses a `OnceLock`).
static TEST_LOADER: Lazy<Mutex<Option<Arc<dyn TestLoader>>>> = Lazy::new(|| Mutex::new(None));

/// `set_test_loader(loader)`: install the test suite hook, once at server
/// start. Re-installing replaces the previous hook (the tests restore the
/// state they found).
pub fn set_test_loader(loader: Arc<dyn TestLoader>) {
    *TEST_LOADER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(loader);
}

/// Remove the installed test loader (the tests restore the state they
/// found); returns the removed one.
pub fn take_test_loader() -> Option<Arc<dyn TestLoader>> {
    TEST_LOADER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take()
}

/// `test_loader()`: the installed test suite hook; `None` when the server did
/// not install one — the loading then skips the test blocks, like Python with
/// a suite without tests.
pub fn test_loader() -> Option<Arc<dyn TestLoader>> {
    TEST_LOADER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone()
}

/// The module loader installed once at server start
/// (`odoo_orm::addon::set_module_loader`): its `load_modules` is the
/// [`load_modules`] of this module (ORM_DESIGN.md §10).
pub struct ModuleLoaderImpl;

impl ModuleLoader for ModuleLoaderImpl {
    fn load_modules(&self, registry: &mut Registry, cr: &Cursor, options: &LoadModulesOptions) -> OdooResult<()> {
        // Python: load_modules(registry, cr, update_module=False,
        //                      upgrade_modules=(), install_modules=(),
        //                      reinit_modules=(), new_db_demo=False)
        block_on_loading(load_modules(
            registry,
            cr,
            options.update_module,
            &options.upgrade_modules,
            &options.install_modules,
            &options.reinit_modules,
            options.new_db_demo.unwrap_or(false),
        ))
    }
}

/// Bridge the synchronous [`ModuleLoader`] hook to the async loading: Python
/// drives the loading from the synchronous `Registry.new`, while the port's
/// database layer is async. On a running runtime the current handle blocks
/// (`block_in_place` keeps the other workers alive; it needs the
/// multi-thread flavour); without a runtime (early server startup) a
/// temporary one drives the loading.
fn block_on_loading<T>(future: impl std::future::Future<Output = OdooResult<T>>) -> OdooResult<T> {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(future)),
        Err(_) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| OdooError::internal(format!("cannot start a runtime for the module loading: {error}")))?
            .block_on(future),
    }
}

// ---------------------------------------------------------------------------
// Tests (no database)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::module::tests::{AddonsPathGuard, FS_TESTS_LOCK};

    /// Write a module with a manifest into a temporary addons directory and
    /// return its `ModuleNode` (`ModuleNode::new` reads the manifest through
    /// the addons paths, like the Python `Manifest.for_addon`).
    fn module_node(dir: &std::path::Path, module: &str, manifest: &str) -> ModuleNode {
        let module_dir = dir.join(module);
        std::fs::create_dir_all(&module_dir).unwrap();
        std::fs::write(module_dir.join("__manifest__.py"), manifest).unwrap();
        ModuleNode::new(module).expect("module node")
    }

    #[test]
    fn check_module_names_rules() {
        // 'all' is discarded from the requested names
        let requested = requested_module_names(
            ["base".to_string(), "sale".to_string(), "all".to_string(), "nope".to_string()],
        );
        assert_eq!(requested, BTreeSet::from(["base".to_string(), "sale".to_string(), "nope".to_string()]));
        // only 'all' requested: the check is skipped (empty set)
        assert!(requested_module_names(["all".to_string()]).is_empty());

        // the incorrect names are the requested ones missing from the table
        let known = vec!["base".to_string(), "sale".to_string()];
        assert_eq!(incorrect_module_names(&requested, &known), vec!["nope".to_string()]);
        // everything requested exists: nothing is reported
        assert!(incorrect_module_names(
            &BTreeSet::from(["base".to_string(), "sale".to_string()]),
            &known
        )
        .is_empty());
    }

    #[test]
    fn load_modes_and_kinds() {
        assert_eq!(LoadMode::Init.as_str(), "init");
        assert_eq!(LoadMode::Update.as_str(), "update");
        assert_eq!(LoadKind::Data.as_str(), "data");
        assert_eq!(LoadKind::Demo.as_str(), "demo");
    }

    #[test]
    fn load_kind_file_lists_and_manifest_value() {
        let _lock = FS_TESTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let addons_dir = tempfile::tempdir().unwrap();
        let _guard = AddonsPathGuard::push(addons_dir.path());
        let node = module_node(
            addons_dir.path(),
            "zz_loading_fs_test",
            r#"{
    'name': 'Loading',
    'version': '1.0',
    'depends': ['base'],
    'data': ['a.xml', 'a.xml', 'b.csv'],
    'demo': ['demo.xml'],
    'custom_key': {'x': 1},
}"#,
        );

        // package.manifest[kind] — the demo list is the noupdate one
        assert_eq!(
            LoadKind::Data.file_list(&node),
            &["a.xml".to_string(), "a.xml".to_string(), "b.csv".to_string()]
        );
        assert_eq!(LoadKind::Demo.file_list(&node), &["demo.xml".to_string()]);

        // the manifest dict passed to get_values_from_terp: the modeled keys
        // plus the extra ones
        let value = manifest_value(&node).unwrap();
        let object = value.as_object().unwrap();
        assert_eq!(object.get("name").and_then(Value::as_str), Some("zz_loading_fs_test"));
        assert_eq!(object.get("version").and_then(Value::as_str), Some("20.0.1.0"));
        assert_eq!(object.get("depends").and_then(Value::as_array).map(|items| items.len()), Some(1));
        assert_eq!(object.get("custom_key").and_then(|value| value.get("x")).and_then(Value::as_i64), Some(1));
        assert_eq!(object.get("installable").and_then(Value::as_bool), Some(true));

        // a module without a manifest: no file at all
        let node = ModuleNode::new("zz_loading_absent_fs_test").unwrap();
        assert!(LoadKind::Data.file_list(&node).is_empty());
        assert!(manifest_value(&node).is_err());
    }

    #[test]
    fn loading_constants() {
        // _FORCED_MODULES = ('base',); MAX_REMOVED_MODULES = 50
        assert_eq!(_FORCED_MODULES, ["base"]);
        assert_eq!(MAX_REMOVED_MODULES, 50);
    }

    #[test]
    fn block_on_loading_runs_a_future_without_a_runtime() {
        // the unit tests run without a tokio runtime: the temporary-runtime
        // branch of the bridge
        let result = block_on_loading(async { Ok::<i32, OdooError>(42) }).unwrap();
        assert_eq!(result, 42);
        let error = block_on_loading(async { Err::<i32, OdooError>(OdooError::internal("boom")) }).unwrap_err();
        assert_eq!(error.to_string(), "boom");
    }

    #[test]
    fn ret_helpers_shapes() {
        assert_eq!(ret_value(Ret::Value(v!(3))).unwrap(), v!(3));
        assert!(ret_value(Ret::None).is_err());
        assert!(ret_object(Ret::Value(v!({"a": 1}))).is_ok());
        assert!(ret_object(Ret::Value(v!(3))).is_err());
    }

    /// The test loader hook (see [`set_test_loader`]): install, read, remove;
    /// the test restores the state it found.
    #[test]
    fn test_loader_hook_round_trip() {
        struct NoTests;
        impl TestLoader for NoTests {
            fn run_module_suite(
                &self,
                _module_name: &str,
                _report: Option<&mut dyn Any>,
            ) -> OdooResult<Option<TestRunSummary>> {
                // an empty suite (Python `if suite.countTestCases():`)
                Ok(None)
            }

            fn report_was_successful(&self) -> Option<bool> {
                // registry._assertion_report.wasSuccessful()
                Some(true)
            }
        }

        let previous = take_test_loader();
        assert!(test_loader().is_none());
        set_test_loader(Arc::new(NoTests));
        let loader = test_loader().expect("hook installed");
        // the summary of an empty suite is None: the loading keeps the
        // test_time / test_queries at zero
        assert!(loader.run_module_suite("zz_no_tests", None).unwrap().is_none());
        assert_eq!(loader.report_was_successful(), Some(true));
        // remove and restore
        assert!(take_test_loader().is_some());
        assert!(test_loader().is_none());
        if let Some(previous) = previous {
            set_test_loader(previous);
        }
    }

    /// The graph node mutator used by the loading (`package.demo` /
    /// `package.state`, loading.py:214, 221, 252, 435).
    #[test]
    fn graph_node_mut_mutates_one_node() {
        let mut g = ModuleGraph::new(odoo::sql_db::Cursor::detached("loading_node_mut"), GraphMode::Load);
        g.insert_node_for_tests(ModuleNode::new("base").unwrap());
        g.insert_node_for_tests(ModuleNode::new("zz_mut_fs_test").unwrap());
        // package.state = 'installed' / package.demo = True
        g.node_mut("zz_mut_fs_test").unwrap().state = "installed".to_string();
        g.node_mut("zz_mut_fs_test").unwrap().demo = true;
        assert_eq!(g.get("base").unwrap().state, "uninstalled");
        assert_eq!(g.get("zz_mut_fs_test").unwrap().state, "installed");
        assert!(g.get("zz_mut_fs_test").unwrap().demo);
        // a missing node: Python KeyError
        let error = graph_node_mut(&mut g, "zz_missing_fs_test").unwrap_err();
        assert!(error.to_string().contains("KeyError"), "{error}");
        let error = graph_node(&g, "zz_missing_fs_test").unwrap_err();
        assert!(error.to_string().contains("KeyError"), "{error}");
    }
}
