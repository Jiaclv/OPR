//! Port of `odoo/orm/registry.py` — the `Registry` type (unit: orm-core,
//! first part). The setup of models and fields, the trigger trees and the
//! signaling live in `registry_setup.rs` / `registry_init.rs` (unit
//! orm-registry); the loading/setup entry points below bridge the synchronous
//! `Registry` API to those implementations.
//!
//! The registry is essentially a mapping between model names and composed
//! model classes ([`ModelClass`]). There is one registry instance per
//! database; it is shared by every `Environment` of a request, and is never
//! mutated after [`Registry::init`] except through the sequence counters used
//! for cross-worker invalidation.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use once_cell::sync::Lazy;

use odoo::prelude::*;
use odoo::sql_db::Cursor;

use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

// unit orm-registry: the field collectors are keyed by `FieldKey` (see the
// appended fields below).
use odoo_tools::misc::Collector;

// unit orm-registry: the types of the appended fields (the composition
// bookkeeping lives in model_classes.rs, the setup/trigger structures in
// registry_setup.rs and the loading/schema bookkeeping in registry_init.rs).
use crate::model_classes::ModelComposition;
use crate::registry_init::{ConstraintFn, ForeignKeySpec, PostInitFn};
use crate::registry_setup::TriggerTree;

use crate::addon::ModelDef;
use crate::environments::CacheData;
use crate::fields::FieldKey;
use crate::model_class::ModelClass;

/// The registry-level caches and their sizes (`_REGISTRY_CACHES`,
/// registry.py:53).
pub static _REGISTRY_CACHES: Lazy<IndexMap<&'static str, usize>> = Lazy::new(|| {
    IndexMap::from([
        ("default", 8192),
        ("assets", 512),
        ("stable", 1024),
        ("templates", 1024),
        ("routing", 1024),            // 2 entries per website
        ("routing.rewrites", 8192),   // url_rewrite entries
        ("templates.cached_values", 2048), // arbitrary
        ("groups", 64),               // see res.groups
    ])
});

/// Cache invalidation dependencies (`_CACHES_BY_KEY`, registry.py:66):
/// `{ 'cache_key': ('cache_container_1', 'cache_container_3', ...) }`.
pub static _CACHES_BY_KEY: Lazy<IndexMap<&'static str, Vec<&'static str>>> = Lazy::new(|| {
    IndexMap::from([
        ("default", vec!["default", "templates.cached_values"]),
        ("assets", vec!["assets", "templates.cached_values"]),
        ("stable", vec!["stable", "default", "templates.cached_values"]),
        ("templates", vec!["templates", "templates.cached_values"]),
        ("routing", vec!["routing", "routing.rewrites", "templates.cached_values"]),
        ("groups", vec!["groups", "default", "templates", "templates.cached_values"]),
    ])
});

/// The value `_unaccent` may transform: Python's `SQL | str | Composable`.
#[derive(Clone, Debug)]
pub enum UnaccentArg {
    /// A composed `odoo_tools::sql::SQL`.
    Sql(SQL),
    /// A plain SQL string fragment.
    Str(String),
}

impl From<SQL> for UnaccentArg {
    fn from(sql: SQL) -> UnaccentArg {
        UnaccentArg::Sql(sql)
    }
}

impl From<&str> for UnaccentArg {
    fn from(s: &str) -> UnaccentArg {
        UnaccentArg::Str(s.to_string())
    }
}

impl From<String> for UnaccentArg {
    fn from(s: String) -> UnaccentArg {
        UnaccentArg::Str(s)
    }
}

impl UnaccentArg {
    /// The SQL form, for the callers that always compose SQL.
    pub fn into_sql(self) -> OdooResult<SQL> {
        match self {
            UnaccentArg::Sql(sql) => Ok(sql),
            UnaccentArg::Str(s) => SQL::new(s),
        }
    }
}

/// `_unaccent(x)` (registry.py:78): wrap the operand in `unaccent(...)`.
pub fn _unaccent(x: impl Into<UnaccentArg>) -> UnaccentArg {
    match x.into() {
        UnaccentArg::Sql(sql) => {
            // Python: SQL("unaccent(%s)", x)
            UnaccentArg::Sql(SQL::format("unaccent(%s)", [SqlArg::from(sql)]).expect("unaccent(%s) formats"))
        }
        UnaccentArg::Str(s) => UnaccentArg::Str(format!("unaccent({s})")),
    }
}

/// The key of a many2many relation in [`Registry::many2many_relations`]:
/// `(relation, column1, column2)` — Python's defaultdict key tuple.
pub type RelationKey = (String, String, String);

/// Model registry for a particular database (`Registry`, registry.py:86).
///
/// Deviation from Python: the registry does not keep a `_db` connection; the
/// cursors are obtained through [`Registry::cursor`] when needed (the port's
/// connections are pooled by name in `odoo::sql_db`).
pub struct Registry {
    /// The database name (`db_name`).
    pub db_name: String,
    /// The modules installed on the database, in dependency order
    /// (`_init_modules` is the loading bookkeeping; the port keeps the
    /// load-order list the model classes also carry per model).
    pub modules: Vec<String>,
    /// Model name/model class mapping (`models`).
    pub models: IndexMap<String, Arc<ModelClass>>,

    /// Whether all modules are loaded (`loaded`).
    pub loaded: bool,
    /// Whether everything is set up (`ready`).
    pub ready: bool,
    /// When the registry was last used (`last_used`, for `_drop_idle`); kept
    /// in a mutex because the registries live in shared `Arc`s.
    pub last_used: Mutex<Instant>,

    // Field dependencies (`field_depends` / `field_depends_context`: Python
    // Collectors keyed by field identity; the port keys by (model, field)).
    /// `field_depends`: field -> its dependencies.
    pub field_depends: IndexMap<FieldKey, Vec<String>>,
    /// `field_depends_context`: field -> its context key dependencies.
    pub field_depends_context: IndexMap<FieldKey, Vec<String>>,
    /// `many2many_relations`: relation -> the (model, field) pairs using it.
    pub many2many_relations: HashMap<RelationKey, Vec<(String, String)>>,
    /// The many2many fields whose relation schema was implicit (Python's
    /// per-field `_explicit = False`, fields_relational.py:1324 — tracked by
    /// `many2many_setup_relation` of fields_relational.rs, unit orm-fields-2,
    /// for the same-schema collision check).
    pub many2many_implicit_fields: BTreeSet<FieldKey>,
    /// `field_setup_dependents`: related fields to invalidate when a
    /// dependency's setup is invalidated.
    pub field_setup_dependents: IndexMap<FieldKey, Vec<FieldKey>>,
    /// `many2one_company_dependents`: model name -> its company-dependent
    /// fields.
    pub many2one_company_dependents: IndexMap<String, Vec<FieldKey>>,
    /// `not_null_fields`: the fields with a NOT NULL constraint.
    pub not_null_fields: BTreeSet<FieldKey>,

    // Inter-process signaling: the `orm_signaling_...` sequence indicates
    // that the corresponding cache is invalid if the sequence is different.
    // The 'registry' sequence applies to the whole registry, which must be
    // rebuilt. Both are mutated through the shared `Arc` by the signaling
    // (Python mutates them on the shared registry object), hence the
    // interior mutability.
    /// `registry_sequence`.
    pub registry_sequence: AtomicI64,
    /// `registry_caches__`: cache name -> (sequence, data).
    pub registry_caches: Mutex<IndexMap<String, (i64, Arc<CacheData>)>>,
    /// Database capabilities, checked at setup (`has_unaccent`, ...).
    pub has_unaccent: bool,
    pub has_trigram: bool,
    pub has_bytewise_collation: bool,

    // Loading bookkeeping (`init`).
    /// Modules fully loaded and initialized (`_init_modules`).
    pub init_modules: BTreeSet<String>,
    /// Installed/updated modules (`updated_modules`).
    pub updated_modules: Vec<String>,
    /// Modules being uninstalled (`uninstalling_modules`).
    pub uninstalling_modules: BTreeSet<String>,
    /// Loaded xmlids for `IrModelData._process_end()` (`loaded_xmlids`).
    pub loaded_xmlids: BTreeSet<String>,
    /// Models to check after loading (`_models_to_check`).
    pub models_to_check: BTreeSet<String>,
    /// `_login_failures` (res_users.py:1383-1385, set on the registry by
    /// `_assert_can_auth`): the login failures per source address.
    pub login_failures: Mutex<HashMap<String, LoginFailures>>,

    // -----------------------------------------------------------------------
    // Appended by unit orm-registry. The fields below are interior-mutable:
    // the loading (modules-loading) and the environments share the registry
    // through `Arc`, and the trigger structures are Python cached properties
    // mutated in place (see porting/status/modules-loading.md).
    //
    /// The composition bookkeeping of the model definitions
    /// (`_base_classes__` / `_inherit_children` / `_inherits_children` /
    /// `_setup_done__` / `_original_module` / `_inherit_module` / `_custom` /
    /// `_table_objects` / `_depends` — model_classes.py), per model name.
    pub models_meta: Mutex<IndexMap<String, ModelComposition>>,
    /// `_field_triggers` (registry.py:740, cached_property): dependency field
    /// -> (path -> the fields depending on it).
    pub field_triggers_cache: Mutex<Option<Arc<crate::registry_setup::FieldTriggers>>>,
    /// `_field_trigger_trees` (registry.py:686): the computed trigger trees.
    pub field_trigger_trees: Mutex<HashMap<FieldKey, Arc<TriggerTree>>>,
    /// `field_inverses` (registry.py:602, cached_property).
    pub field_inverses_cache: Mutex<Option<Arc<Collector<FieldKey, FieldKey>>>>,
    /// `field_computed` (registry.py:611, cached_property).
    pub field_computed_cache: Mutex<Option<Arc<crate::registry_setup::FieldComputed>>>,
    /// `_is_modifying_relations` (registry.py:766).
    pub is_modifying_relations: Mutex<HashMap<FieldKey, bool>>,
    /// `_ordinary_tables` (registry.py:1082): the cached names of the regular
    /// tables; `None` until first queried.
    pub ordinary_tables: Mutex<Option<BTreeSet<String>>>,
    /// `_post_init_queue` (registry.py:786): the functions to call at the end
    /// of [`Registry::init_models`]; kept empty outside of it.
    pub post_init_queue: Mutex<std::collections::VecDeque<PostInitFn>>,
    /// `_foreign_keys` (registry.py:848): the expected foreign keys, kept
    /// during `init_models`.
    pub foreign_keys: Mutex<IndexMap<(String, String), ForeignKeySpec>>,
    /// `_is_install` (registry.py:849): whether `init_models` runs within an
    /// install (the constraint failures are then errors instead of delays).
    pub is_install: Mutex<bool>,
    /// `_constraint_queue` (registry.py:304): the constraint functions delayed
    /// to the end of the registry cycle.
    pub constraint_queue: Mutex<IndexMap<String, ConstraintFn>>,

    // Loading bookkeeping Python keeps on the registry during the module
    // loading (modules-loading threads them as `LoadingState` until this
    // unit lands them here; see porting/status/modules-loading.md).
    /// `_reinit_modules` (registry.py:309): modules to reinitialize.
    pub reinit_modules: Mutex<BTreeSet<String>>,
    /// `_force_upgrade_scripts` (registry.py:308): modules whose upgrade
    /// script must run.
    pub force_upgrade_scripts: Mutex<BTreeSet<String>>,
    /// `_database_translated_fields` (registry.py:296): the translated fields
    /// found in the database, `"{model}.{field}"` -> translate function name.
    pub database_translated_fields: Mutex<IndexMap<String, String>>,
    /// `_database_company_dependent_fields` (registry.py:297): the
    /// company-dependent fields found in the database.
    pub database_company_dependent_fields: Mutex<BTreeSet<String>>,
}

/// The registries by database name (`Registry.registries`, an LRU of 42).
static REGISTRIES: Lazy<Mutex<odoo_tools::lru::Lru<String, Arc<Registry>>>> =
    Lazy::new(|| Mutex::new(odoo_tools::lru::Lru::new(42)));

/// `Registry.idle_timeout`: registries unused for longer than this are
/// dropped by [`Registry::drop_idle`] (0 disables the mechanism).
pub static IDLE_TIMEOUT: Lazy<Mutex<Duration>> = Lazy::new(|| Mutex::new(Duration::from_secs(0)));

/// The model definitions registered per module (`models.MetaModel.
/// _module_to_models__`, models.py:232). Python fills it in the metaclass
/// when `odoo.addons.<module>` is imported; in the port the addon import
/// layer (the crate that resolves an addon name to its `AddonDef`) calls
/// [`register_module_models`], and [`Registry::load`] reads the definitions
/// back.
static MODULE_TO_MODELS: Lazy<Mutex<IndexMap<String, Vec<Arc<dyn ModelDef>>>>> =
    Lazy::new(|| Mutex::new(IndexMap::new()));

/// Register the model definitions of a module (Python: the metaclass
/// appends every model class to `MetaModel._module_to_models__[module]` at
/// import time, models.py:291). Calling it twice for the same module
/// replaces the previous definitions, like a re-imported module.
pub fn register_module_models(module: &str, model_defs: Vec<Arc<dyn ModelDef>>) {
    MODULE_TO_MODELS
        .lock()
        .expect("module_to_models lock")
        .insert(module.to_string(), model_defs);
}

/// `_module_to_models__.get(module, [])`: the definitions registered for a
/// module (an empty list for a module that registered none).
pub fn module_model_defs(module: &str) -> Vec<Arc<dyn ModelDef>> {
    MODULE_TO_MODELS
        .lock()
        .expect("module_to_models lock")
        .get(module)
        .cloned()
        .unwrap_or_default()
}

/// Drive a future to completion from synchronous ORM code — the same bridge
/// as the module loader's `block_on_loading` of `odoo-modules`: on a running
/// runtime the current handle blocks (`block_in_place` keeps the other
/// workers alive; it needs the multi-thread flavour); without a runtime (early
/// server startup, tests on a plain thread) a temporary one drives the future.
/// The addon units use it where Python walks a non-`Send` document tree
/// (lxml) between model calls (`ir.ui.view._check_xml`, ...).
pub fn block_on<T>(future: impl std::future::Future<Output = OdooResult<T>>) -> OdooResult<T> {
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => tokio::task::block_in_place(|| handle.block_on(future)),
        Err(_) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| OdooError::internal(format!("cannot start a runtime: {error}")))?
            .block_on(future),
    }
}

/// Drive a registry-loading future to completion from the synchronous
/// [`Registry::new`] / [`Registry::setup_models`] ([`block_on`]).
fn block_on_registry<T>(future: impl std::future::Future<Output = OdooResult<T>>) -> OdooResult<T> {
    block_on(future)
}

/// One entry of the registry's `_login_failures` map (res_users.py:1385): the
/// number of failures and the time of the last one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoginFailures {
    /// The failures since the last successful login.
    pub failures: i64,
    /// The time of the last failure (`datetime.datetime.min` when none).
    pub previous: chrono::NaiveDateTime,
}

impl Default for LoginFailures {
    /// `collections.defaultdict(lambda: (0, datetime.datetime.min))`
    fn default() -> Self {
        LoginFailures { failures: 0, previous: chrono::NaiveDateTime::MIN }
    }
}

impl Registry {
    /// `reg._login_failures[source]` (res_users.py:1388): the failures of the
    /// source address, `(0, datetime.min)` when it has none.
    pub fn login_failures(&self, source: &str) -> LoginFailures {
        self.login_failures.lock().unwrap_or_else(|e| e.into_inner()).get(source).copied().unwrap_or_default()
    }

    /// `reg._login_failures[source] = (failures + 1, datetime.now())`
    /// (res_users.py:1413).
    pub fn record_login_failure(&self, source: &str) {
        let mut failures = self.login_failures.lock().unwrap_or_else(|e| e.into_inner());
        let entry = failures.entry(source.to_string()).or_default();
        entry.failures += 1;
        entry.previous = chrono::Local::now().naive_local();
    }

    /// `reg._login_failures.pop(source, None)` (res_users.py:1416).
    pub fn clear_login_failures(&self, source: &str) {
        self.login_failures.lock().unwrap_or_else(|e| e.into_inner()).remove(source);
    }

    /// `Registry(db_name)` (`__new__`): return the registry for the given
    /// database name, creating it when there is none.
    pub fn get_or_new(db_name: &str) -> OdooResult<Arc<Registry>> {
        assert!(!db_name.is_empty(), "Missing database name");
        {
            let registries = REGISTRIES.lock().expect("registries lock");
            if let Some(registry) = registries.get(&db_name.to_string()) {
                // registry.last_used = time.monotonic()
                *registry.last_used.lock().expect("last_used lock") = Instant::now();
                return Ok(Arc::clone(&registry));
            }
        }
        Registry::new(db_name.to_string(), Vec::new(), Vec::new(), Vec::new(), None, 15)
    }

    /// `Registry.new(db_name, ...)` (registry.py:119): create and return a
    /// new registry for the given database name — load the modules, set up
    /// the models, and signal the change. The loading machinery lives in
    /// [`crate::registry_init::Registry::new_registry`]; Python drives it from
    /// the synchronous `Registry.new`, the port blocks on the async body (see
    /// [`block_on_registry`]).
    pub fn new(
        db_name: String,
        install_modules: Vec<String>,
        upgrade_modules: Vec<String>,
        reinit_modules: Vec<String>,
        new_db_demo: Option<bool>,
        lock_wait: u64,
    ) -> OdooResult<Arc<Registry>> {
        block_on_registry(Registry::new_registry(
            db_name,
            install_modules,
            upgrade_modules,
            reinit_modules,
            new_db_demo,
            lock_wait,
        ))
    }

    /// `Registry.init(db_name, models_to_check=None)` (registry.py:289):
    /// initialize the data structures of a registry.
    ///
    /// Deviation: the database capability checks (`has_unaccent`, ...) and
    /// the connection bookkeeping belong to `registry_init.rs` (unit
    /// orm-registry); the port defaults the capabilities to `false`.
    pub fn init(db_name: &str, models_to_check: Vec<String>) -> Registry {
        Registry {
            db_name: db_name.to_string(),
            modules: Vec::new(),
            models: IndexMap::new(),
            loaded: false,
            ready: false,
            last_used: Mutex::new(Instant::now()),
            field_depends: IndexMap::new(),
            field_depends_context: IndexMap::new(),
            many2many_relations: HashMap::new(),
            many2many_implicit_fields: BTreeSet::new(),
            field_setup_dependents: IndexMap::new(),
            many2one_company_dependents: IndexMap::new(),
            not_null_fields: BTreeSet::new(),
            registry_sequence: AtomicI64::new(-1),
            registry_caches: Mutex::new(IndexMap::new()),
            has_unaccent: false,
            has_trigram: false,
            has_bytewise_collation: false,
            init_modules: BTreeSet::new(),
            updated_modules: Vec::new(),
            uninstalling_modules: BTreeSet::new(),
            loaded_xmlids: BTreeSet::new(),
            login_failures: Mutex::new(HashMap::new()),
            models_to_check: models_to_check.into_iter().collect(),
            // unit orm-registry: composition and loading bookkeeping (the
            // appended fields above keep their Python names).
            models_meta: Mutex::new(IndexMap::new()),
            field_triggers_cache: Mutex::new(None),
            field_trigger_trees: Mutex::new(HashMap::new()),
            field_inverses_cache: Mutex::new(None),
            field_computed_cache: Mutex::new(None),
            is_modifying_relations: Mutex::new(HashMap::new()),
            ordinary_tables: Mutex::new(None),
            post_init_queue: Mutex::new(std::collections::VecDeque::new()),
            foreign_keys: Mutex::new(IndexMap::new()),
            is_install: Mutex::new(false),
            constraint_queue: Mutex::new(IndexMap::new()),
            reinit_modules: Mutex::new(BTreeSet::new()),
            force_upgrade_scripts: Mutex::new(BTreeSet::new()),
            database_translated_fields: Mutex::new(IndexMap::new()),
            database_company_dependent_fields: Mutex::new(BTreeSet::new()),
        }
    }

    //
    // Class-level management of the registries (classmethods in Python).
    //

    /// `Registry.delete(db_name)`: delete the registry linked to a given
    /// database.
    pub fn delete(db_name: &str) {
        REGISTRIES
            .lock()
            .expect("registries lock")
            .pop(&db_name.to_string());
    }

    /// `Registry.delete_all()`: delete all the registries.
    pub fn delete_all() {
        REGISTRIES.lock().expect("registries lock").clear();
    }

    /// `Registry._drop_idle()`: drop registries that have not been used for a
    /// while.
    pub fn drop_idle() {
        let timeout = *IDLE_TIMEOUT.lock().expect("idle timeout lock");
        if timeout <= Duration::from_secs(0) {
            return;
        }
        let now = Instant::now();
        let registries = REGISTRIES.lock().expect("registries lock");
        let stale: Vec<String> = registries
            .snapshot()
            .into_iter()
            .filter(|(_, registry)| {
                now.duration_since(*registry.last_used.lock().expect("last_used lock")) > timeout
            })
            .map(|(db_name, _)| db_name)
            .collect();
        for db_name in stale {
            log::info!("Drop idle registry for {db_name}");
            registries.pop(&db_name);
        }
    }

    /// The snapshot of the live registries, for diagnostics.
    pub fn all() -> Vec<(String, Arc<Registry>)> {
        REGISTRIES.lock().expect("registries lock").snapshot().into_iter().collect()
    }

    //
    // Mapping abstract methods implementation (`__len__`, `__iter__`,
    // `__getitem__`, ...).
    //

    /// `len(registry)`: the size of the registry.
    pub fn len(&self) -> usize {
        self.models.len()
    }

    /// Whether the registry has no model.
    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }

    /// `iter(registry)`: the model names.
    pub fn iter(&self) -> impl Iterator<Item = &String> + '_ {
        self.models.keys()
    }

    /// `registry[model_name]` — Python's `__getitem__`, with `KeyError`
    /// mapped to the equivalent internal error.
    pub fn get_model(&self, model_name: &str) -> OdooResult<Arc<ModelClass>> {
        self.models
            .get(model_name)
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{model_name:?} not found in registry")))
    }

    /// `model_name in registry`.
    pub fn contains(&self, model_name: &str) -> bool {
        self.models.contains_key(model_name)
    }

    /// `registry.get(model_name)`: the model class, or `None`.
    pub fn get(&self, model_name: &str) -> Option<&Arc<ModelClass>> {
        self.models.get(model_name)
    }

    /// The model classes, in registry order (Python `registry.values()`).
    pub fn models(&self) -> impl Iterator<Item = &Arc<ModelClass>> + '_ {
        self.models.values()
    }

    /// `registry[model_name] = model` (`__setitem__`): add or replace a model
    /// in the registry.
    pub fn set_model(&mut self, model_name: &str, model: Arc<ModelClass>) {
        self.models.insert(model_name.to_string(), model);
    }

    /// `del registry[model_name]` (`__delitem__`): remove a (custom) model
    /// from the registry. Python also clears the model from the
    /// `_inherit_children` sets of the others; that bookkeeping is maintained
    /// by unit orm-registry (see [`Registry::descendants`]).
    pub fn remove_model(&mut self, model_name: &str) -> OdooResult<Arc<ModelClass>> {
        self.models
            .shift_remove(model_name)
            .ok_or_else(|| OdooError::internal(format!("{model_name:?} not found in registry")))
    }

    /// `registry.descendants(model_names, *kinds)` (registry.py:417): the
    /// models corresponding to ``model_names`` and all those that inherit or
    /// delegate to them. The body lives in
    /// [`crate::model_classes::descendants_of`] (unit orm-registry).
    pub fn descendants(&self, model_names: &[String], kinds: &[&str]) -> OdooResult<Vec<String>> {
        crate::model_classes::descendants_of(self, model_names, kinds)
    }

    //
    // Loading and setup — the bodies live in registry_setup.rs (unit
    // orm-registry); these are the synchronous entry points the module loader
    // calls.
    //

    /// `registry.load(module)` (registry.py:435): load a module in the
    /// registry, and return the names of the directly modified models.
    ///
    /// Python reads the model definitions from
    /// `models.MetaModel._module_to_models__`, the map the metaclass fills
    /// when the module is imported; the port keeps the same map next to the
    /// registry ([`module_to_models`], filled by
    /// [`register_module_models`] from the addon import layer) and hands the
    /// definitions to [`crate::registry_setup::Registry::load_module`].
    pub fn load(&mut self, module: &str) -> OdooResult<Vec<String>> {
        let model_defs = module_model_defs(module);
        self.load_module(module, &model_defs)
    }

    /// `registry._setup_models__(cr, model_names=None)` (registry.py:467):
    /// perform the setup of models. The async body lives in
    /// [`crate::registry_setup::Registry::_setup_models`]; the module loading
    /// drives it from synchronous code, so the port blocks on it (see
    /// [`block_on_registry`]).
    pub fn setup_models(&mut self, cr: &Cursor, model_names: Option<&[String]>) -> OdooResult<()> {
        let model_names = model_names.map(<[String]>::to_vec);
        block_on_registry(self._setup_models(cr, model_names.as_deref()))
    }

    /// `registry_sequence` (an `AtomicI64` in the port because the signaling
    /// mutates it through the shared `Arc`).
    pub fn registry_sequence(&self) -> i64 {
        self.registry_sequence.load(Ordering::SeqCst)
    }

    /// Assign `registry_sequence` (Python: `registry.registry_sequence = x`).
    pub fn set_registry_sequence(&self, sequence: i64) {
        self.registry_sequence.store(sequence, Ordering::SeqCst);
    }

    /// The registry caches under their mutex
    /// (`registry.registry_caches__`).
    pub fn registry_caches(&self) -> MutexGuard<'_, IndexMap<String, (i64, Arc<CacheData>)>> {
        self.registry_caches
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.models_meta` (the composition bookkeeping appended by the
    /// modules-loading coordination) under its mutex.
    pub fn models_meta(&self) -> MutexGuard<'_, IndexMap<String, ModelComposition>> {
        self.models_meta
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.field_triggers_cache` under its mutex.
    pub fn field_triggers_cache(&self) -> MutexGuard<'_, Option<Arc<crate::registry_setup::FieldTriggers>>> {
        self.field_triggers_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.field_trigger_trees` under its mutex.
    pub fn field_trigger_trees(&self) -> MutexGuard<'_, HashMap<FieldKey, Arc<TriggerTree>>> {
        self.field_trigger_trees
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.field_inverses_cache` under its mutex.
    pub fn field_inverses_cache(&self) -> MutexGuard<'_, Option<Arc<Collector<FieldKey, FieldKey>>>> {
        self.field_inverses_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.field_computed_cache` under its mutex.
    pub fn field_computed_cache(&self) -> MutexGuard<'_, Option<Arc<crate::registry_setup::FieldComputed>>> {
        self.field_computed_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.is_modifying_relations` under its mutex.
    pub fn is_modifying_relations(&self) -> MutexGuard<'_, HashMap<FieldKey, bool>> {
        self.is_modifying_relations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.ordinary_tables` under its mutex.
    pub fn ordinary_tables(&self) -> MutexGuard<'_, Option<BTreeSet<String>>> {
        self.ordinary_tables
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.post_init_queue` under its mutex.
    pub fn post_init_queue(&self) -> MutexGuard<'_, std::collections::VecDeque<PostInitFn>> {
        self.post_init_queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.foreign_keys` under its mutex.
    pub fn foreign_keys(&self) -> MutexGuard<'_, IndexMap<(String, String), ForeignKeySpec>> {
        self.foreign_keys
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.is_install` (registry.py:849).
    pub fn is_install(&self) -> bool {
        self.is_install
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// Assign `registry._is_install`.
    pub fn set_is_install(&self, is_install: bool) {
        *self.is_install.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = is_install;
    }

    /// `registry._constraint_queue` under its mutex.
    pub fn constraint_queue(&self) -> MutexGuard<'_, IndexMap<String, ConstraintFn>> {
        self.constraint_queue
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.reinit_modules` under its mutex.
    pub fn reinit_modules(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.reinit_modules
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.force_upgrade_scripts` under its mutex.
    pub fn force_upgrade_scripts(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.force_upgrade_scripts
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.database_translated_fields` under its mutex.
    pub fn database_translated_fields(&self) -> MutexGuard<'_, IndexMap<String, String>> {
        self.database_translated_fields
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `registry.database_company_dependent_fields` under its mutex.
    pub fn database_company_dependent_fields(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.database_company_dependent_fields
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The registries map under its lock (Python `Registry.registries`) —
    /// used by the loading flow of `registry_init.rs`.
    pub(crate) fn registries() -> MutexGuard<'static, odoo_tools::lru::Lru<String, Arc<Registry>>> {
        REGISTRIES.lock().expect("registries lock")
    }

    /// `Registry.registries.count` — the size of the registries LRU
    /// (service/server.py:1257, 1503).
    pub fn registries_count() -> usize {
        Self::registries().count()
    }

    /// `Registry.registries.count = size` (service/server.py:1395, 1508):
    /// resize the registries LRU, like the `count` setter of `tools.LRU`.
    pub fn set_registries_count(count: usize) {
        Self::registries().set_count(count);
    }

    /// `registry.setup_signaling()` (registry.py:1097): create the registry
    /// signaling sequences in the database, and read the current ones.
    pub async fn setup_signaling(&mut self) -> OdooResult<()> {
        if self.registry_sequence() >= 0 || !self.registry_caches().is_empty() {
            return Err(OdooError::internal("Setup signaling already performed"));
        }
        let cr = self.cursor(false).await?;
        // The `orm_signaling_registry` sequence indicates when the registry
        // must be reloaded; the `orm_signaling_...` tables indicate when
        // caches must be invalidated (i.e. cleared). Insert-only tables are
        // used because sequences do not work with replication.
        let mut signaling_tables: Vec<Value> = Vec::with_capacity(_CACHES_BY_KEY.len() + 1);
        signaling_tables.push(Value::from("orm_signaling_registry"));
        for cache_name in _CACHES_BY_KEY.keys() {
            signaling_tables.push(Value::from(format!("orm_signaling_{cache_name}")));
        }
        cr.execute(
            "SELECT table_name FROM information_schema.tables WHERE table_name IN %s AND table_schema = current_schema",
            &[Value::Tuple(signaling_tables)],
        )
        .await?;
        let existing_sig_tables: Vec<String> = cr
            .fetchall()
            .await?
            .into_iter()
            .filter_map(|row| row.into_iter().next().and_then(|v| v.as_str().map(str::to_string)))
            .collect();
        for cache_name in std::iter::once("registry").chain(_CACHES_BY_KEY.keys().copied()) {
            let table_name = format!("orm_signaling_{cache_name}");
            if !existing_sig_tables.contains(&table_name) {
                cr.execute_sql(&SQL::format(
                    "CREATE TABLE %s (id SERIAL PRIMARY KEY, date TIMESTAMP DEFAULT now())",
                    [SQL::identifier(&table_name)?.into()],
                )?)
                .await?;
                cr.execute_sql(&SQL::format("INSERT INTO %s DEFAULT VALUES", [SQL::identifier(&table_name)?.into()])?)
                    .await?;
            }
        }

        let (db_registry_sequence, db_cache_sequences) = self.get_sequences(&cr).await?;
        self.set_registry_sequence(db_registry_sequence);
        *self.registry_caches() = _REGISTRY_CACHES
            .iter()
            .map(|(name, cache_size)| {
                (
                    name.to_string(),
                    (db_cache_sequences.get(*name).copied().unwrap_or(0), Arc::new(CacheData::new(*cache_size))),
                )
            })
            .collect();

        log::debug!(
            "Multiprocess load registry signaling: [Registry: {}] {}",
            db_registry_sequence,
            db_cache_sequences
                .iter()
                .map(|(name, seq)| format!("[Cache {name}: {seq}]"))
                .collect::<Vec<_>>()
                .join(" ")
        );
        Ok(())
    }

    /// `registry.get_sequences(cr)` (registry.py:1131): read the signaling
    /// sequences from the database — the registry sequence and the cache
    /// sequences (`max(id)` of the insert-only signaling tables).
    pub async fn get_sequences(&self, cr: &Cursor) -> OdooResult<(i64, IndexMap<String, i64>)> {
        let mut sql = String::from("SELECT (now() AT TIME ZONE 'UTC')");
        for cache_name in std::iter::once("registry").chain(_CACHES_BY_KEY.keys().copied()) {
            sql.push_str(&format!(
                ", ( SELECT max(id) FROM {})",
                odoo::sql_db::quote_identifier(&format!("orm_signaling_{cache_name}"))
            ));
        }
        cr.execute_raw(sql).await?;
        let row = cr
            .fetchone()
            .await?
            .ok_or_else(|| OdooError::internal("No result when reading signaling sequences"))?;
        // the row is `(now, registry_sequence, *cache_sequences_values)`
        let mut values = row.into_iter();
        let _now = values.next();
        let registry_sequence = values.next().and_then(|v| v.as_i64()).unwrap_or(0);
        let mut cache_sequences = IndexMap::new();
        for cache_name in _CACHES_BY_KEY.keys() {
            let sequence = values.next().and_then(|v| v.as_i64()).unwrap_or(0);
            cache_sequences.insert(cache_name.to_string(), sequence);
        }
        Ok((registry_sequence, cache_sequences))
    }

    /// `registry._signal_changes(cr, names)` (registry.py:1143): notify the
    /// other processes that the registry or some caches have been
    /// invalidated.
    pub async fn signal_changes(&self, cr: &Cursor, names: &[String]) -> OdooResult<()> {
        if names.is_empty() {
            return Ok(());
        }
        // Lock the table to be the only one signaling and consuming the
        // sequence until the end of the transaction, so that `max(id)` is
        // always the latest update.
        cr.execute_raw("LOCK TABLE orm_signaling_registry IN SHARE UPDATE EXCLUSIVE MODE")
            .await?;
        if names.iter().any(|name| name == "registry") {
            log::info!("Registry changed, signaling through the database");
            cr.execute_raw("INSERT INTO orm_signaling_registry DEFAULT VALUES").await?;
            // If another process concurrently updates the registry, the
            // sequence will actually be out-of-date, and the next call to
            // `_check_signaling()` will detect that and trigger a registry
            // reload.
            return Ok(());
        }

        let mut names = names.to_vec();
        names.sort();
        log::info!("Caches invalidated, signaling through the database: {names:?}");
        // If another process concurrently updates the cache, the sequences
        // will actually be out-of-date, and the next call to
        // `_check_signaling()` will use the new sequence.
        for cache_name in names {
            cr.execute_sql(&SQL::format(
                "INSERT INTO %s DEFAULT VALUES",
                [SQL::identifier(&format!("orm_signaling_{cache_name}"))?.into()],
            )?)
            .await?;
        }
        Ok(())
    }

    /// `registry.cursor(readonly=False)` (registry.py:1168): a new cursor on
    /// the registry's database.
    ///
    /// Deviation from Python: the registry keeps no connection; the port
    /// connects (through the connection pool) on each call, trying the
    /// read-only replica first when ``readonly`` is asked — Python keeps a
    /// failed-replica cooldown of 20 minutes, the port retries every call.
    pub async fn cursor(&self, readonly: bool) -> OdooResult<Cursor> {
        if readonly {
            if let Ok(replica) = odoo::sql_db::db_connect(&self.db_name, false, true) {
                match replica.cursor(Some(true)).await {
                    Ok(cursor) => return Ok(cursor),
                    Err(err) => {
                        log::warn!(
                            "Failed to connect on the replica database, falling back on the primary database: {err}"
                        );
                    }
                }
            }
        }
        let db = odoo::sql_db::db_connect(&self.db_name, false, false)?;
        db.cursor(Some(readonly)).await
    }

    //
    // The unaccent helpers.
    //

    /// `registry.unaccent(x)`: `_unaccent` when the database has the
    /// extension, the identity otherwise (registry.py:357).
    pub fn unaccent(&self, x: impl Into<UnaccentArg>) -> UnaccentArg {
        if self.has_unaccent {
            _unaccent(x)
        } else {
            x.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::FieldDef;
    use crate::method::{Method, Ret};
    use crate::model_class::ModelMeta;

    fn partner() -> Arc<ModelClass> {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        Arc::new(class)
    }

    /// The `base` model, registered before every test model (abstract, like
    /// `base.models.Base`).
    struct BaseDef;
    impl ModelDef for BaseDef {
        fn module(&self) -> &'static str {
            "base"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("base").description("Base").abstract_()
        }
    }

    /// A definition the load test registers (`_name = 'zz_load_a'`).
    struct DefA;
    impl ModelDef for DefA {
        fn module(&self) -> &'static str {
            "zz_load_mod"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("zz_load_a").description("Model A")
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![FieldDef::char("name").string("Name")]
        }
        fn methods(&self) -> Vec<Method> {
            vec![Method::new("create", |_, _, _, _| Box::pin(async { Ok(Ret::None) }))]
        }
    }

    /// A pure extension of `zz_load_a` (`_inherit = 'zz_load_a'`, no `_name`).
    struct ExtA;
    impl ModelDef for ExtA {
        fn module(&self) -> &'static str {
            "zz_load_mod"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::extending(&["zz_load_a"])
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![FieldDef::boolean("active")]
        }
    }

    #[test]
    fn test_module_to_models_bookkeeping() {
        // a unique module name: the map is global and the tests run in
        // parallel
        let module = "zz_module_to_models_test";
        assert!(module_model_defs(module).is_empty());
        register_module_models(module, vec![Arc::new(DefA) as Arc<dyn ModelDef>]);
        let defs = module_model_defs(module);
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].module(), "zz_load_mod");
        // registering again replaces, like a re-imported module
        register_module_models(module, vec![Arc::new(DefA), Arc::new(ExtA)]);
        assert_eq!(module_model_defs(module).len(), 2);
        // an unregistered module yields the empty list (`.get(name, [])`)
        assert!(module_model_defs("zz_no_such_module_test").is_empty());
    }

    #[test]
    fn test_load_and_descendants() {
        let module = "zz_load_mod_test";
        register_module_models(module, vec![Arc::new(BaseDef) as Arc<dyn ModelDef>, Arc::new(DefA), Arc::new(ExtA)]);
        let mut registry = Registry::init("test_db_load", Vec::new());
        assert!(!registry.ready);
        // loading the module registers its models in load order: one name
        // per definition, the pure extension included (Python appends
        // `model_cls._name` for every model of the module, registry.py:462)
        let model_names = registry.load(module).unwrap();
        assert_eq!(model_names, vec!["base".to_string(), "zz_load_a".to_string(), "zz_load_a".to_string()]);
        assert!(registry.contains("zz_load_a"));
        // a pure extension added the field to the composed class
        let class = registry.get_model("zz_load_a").unwrap();
        assert!(class.fields.contains_key("active"));
        // loading when the registry is ready fails (registry.py:443)
        registry.ready = true;
        let err = registry.load(module).unwrap_err();
        assert!(err.to_string().contains("Cannot load() when registry is ready"), "{err}");
        registry.ready = false;
        // descendants follows the _inherit children bookkeeping
        let descendants = registry
            .descendants(&["zz_load_a".to_string()], &["_inherit", "_inherits"])
            .unwrap();
        assert_eq!(descendants, vec!["zz_load_a".to_string()]);
        let descendants = registry.descendants(&["base".to_string()], &["_inherit"]).unwrap();
        assert!(descendants.contains(&"zz_load_a".to_string()), "{descendants:?}");
        // an unknown model yields an empty set, like Python
        let descendants = registry.descendants(&["zz_no_such_model".to_string()], &["_inherit"]).unwrap();
        assert!(descendants.is_empty());
    }

    #[test]
    fn test_registry_constants() {
        assert_eq!(_REGISTRY_CACHES["default"], 8192);
        assert_eq!(_REGISTRY_CACHES["groups"], 64);
        let keys: Vec<_> = _REGISTRY_CACHES.keys().copied().collect();
        assert_eq!(keys[0], "default");
        assert_eq!(_CACHES_BY_KEY["stable"], vec!["stable", "default", "templates.cached_values"]);
        assert_eq!(_CACHES_BY_KEY["routing"].len(), 3);
    }

    #[test]
    fn test_unaccent() {
        // the SQL form composes; the string form is textual
        let arg = _unaccent("name");
        let UnaccentArg::Str(s) = arg else { panic!() };
        assert_eq!(s, "unaccent(name)");
        let sql = SQL::identifier("name").unwrap();
        let arg = _unaccent(sql);
        let UnaccentArg::Sql(sql) = arg else { panic!() };
        let (code, _) = sql.into_parts();
        assert!(code.contains("unaccent("), "{code}");

        // Registry::unaccent applies it only when the database has the extension
        let mut registry = Registry::init("db", Vec::new());
        assert!(matches!(registry.unaccent("name"), UnaccentArg::Str(s) if s == "name"));
        registry.has_unaccent = true;
        let UnaccentArg::Str(s) = registry.unaccent("name") else { panic!() };
        assert_eq!(s, "unaccent(name)");
    }

    #[test]
    fn test_mapping_semantics() {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("res.partner", partner());
        // len / iter / contains / get
        assert_eq!(registry.len(), 1);
        assert_eq!(registry.iter().collect::<Vec<_>>(), vec!["res.partner"]);
        assert!(registry.contains("res.partner"));
        assert!(!registry.contains("sale.order"));
        assert!(registry.get("res.partner").is_some());
        assert!(registry.get("sale.order").is_none());
        assert_eq!(registry.models().count(), 1);
        // get_model: KeyError -> error
        let class = registry.get_model("res.partner").unwrap();
        assert_eq!(class.name, "res.partner");
        let err = match registry.get_model("sale.order") {
            Err(err) => err,
            Ok(_) => panic!("get_model of a missing model must fail"),
        };
        assert!(err.to_string().contains("not found in registry"), "{err}");
        // remove_model
        let removed = registry.remove_model("res.partner").unwrap();
        assert_eq!(removed.name, "res.partner");
        assert!(registry.is_empty());
        let err = match registry.remove_model("res.partner") {
            Err(err) => err,
            Ok(_) => panic!("remove_model of a missing model must fail"),
        };
        assert!(err.to_string().contains("not found in registry"), "{err}");
    }

    #[test]
    fn test_init_defaults() {
        let registry = Registry::init("db1", vec!["res.partner".to_string()]);
        assert_eq!(registry.db_name, "db1");
        assert!(!registry.loaded && !registry.ready);
        assert_eq!(registry.registry_sequence(), -1);
        assert!(registry.models.is_empty());
        assert!(registry.field_depends.is_empty());
        assert!(registry.registry_caches().is_empty());
        assert!(!registry.has_unaccent);
        assert_eq!(registry.models_to_check.iter().collect::<Vec<_>>(), vec!["res.partner"]);
    }

    #[test]
    fn test_registries_delete_and_drop_idle() {
        // class-level bookkeeping over the registries map
        Registry::delete_all();
        let registry = Registry::init("db_delete_me", Vec::new());
        let registry = Arc::new(registry);
        {
            let registries = REGISTRIES.lock().unwrap();
            registries.insert("db_delete_me".to_string(), Arc::clone(&registry));
        }
        assert!(Registry::all().iter().any(|(name, _)| name == "db_delete_me"));
        Registry::delete("db_delete_me");
        assert!(!Registry::all().iter().any(|(name, _)| name == "db_delete_me"));
        // drop_idle with a zero timeout does nothing
        Registry::drop_idle();
        // with a timeout, stale registries are dropped
        {
            let registries = REGISTRIES.lock().unwrap();
            registries.insert("db_old".to_string(), Arc::clone(&registry));
        }
        *IDLE_TIMEOUT.lock().unwrap() = Duration::from_secs(60);
        Registry::drop_idle(); // fresh registry: kept
        assert!(Registry::all().iter().any(|(name, _)| name == "db_old"));
        {
            // replace it with a stale registry (last_used 120s ago)
            let stale = Registry::init("db_old", Vec::new());
            *stale.last_used.lock().unwrap() = Instant::now() - Duration::from_secs(120);
            REGISTRIES.lock().unwrap().insert("db_old".to_string(), Arc::new(stale));
        }
        Registry::drop_idle();
        assert!(!Registry::all().iter().any(|(name, _)| name == "db_old"));
        *IDLE_TIMEOUT.lock().unwrap() = Duration::from_secs(0);
        Registry::delete_all();
    }

    /// The `_login_failures` map of `res.users._assert_can_auth`
    /// (res_users.py:1383-1416): `(0, datetime.min)` for an unknown source,
    /// counted on failure, popped on success.
    #[test]
    fn login_failures_are_counted_per_source() {
        let registry = Registry::init("login_failures_test_db", Vec::new());
        assert_eq!(registry.login_failures("10.0.0.1"), LoginFailures::default());
        assert_eq!(registry.login_failures("10.0.0.1").previous, chrono::NaiveDateTime::MIN);
        registry.record_login_failure("10.0.0.1");
        registry.record_login_failure("10.0.0.1");
        registry.record_login_failure("10.0.0.2");
        let failures = registry.login_failures("10.0.0.1");
        assert_eq!(failures.failures, 2);
        assert!(failures.previous > chrono::NaiveDateTime::MIN);
        assert_eq!(registry.login_failures("10.0.0.2").failures, 1);
        registry.clear_login_failures("10.0.0.1");
        assert_eq!(registry.login_failures("10.0.0.1"), LoginFailures::default());
        assert_eq!(registry.login_failures("10.0.0.2").failures, 1);
        registry.clear_login_failures("10.0.0.2");
    }
}
