//! Port of `odoo/orm/registry.py` — the `Registry` type (unit: orm-core,
//! first part). The setup of models and fields, the trigger trees and the
//! signaling live in `registry_setup.rs` / `registry_init.rs` (unit
//! orm-registry); the functions that need them keep their signature here and
//! are `todo!()`.
//!
//! The registry is essentially a mapping between model names and composed
//! model classes ([`ModelClass`]). There is one registry instance per
//! database; it is shared by every `Environment` of a request, and is never
//! mutated after [`Registry::init`] except through the sequence counters used
//! for cross-worker invalidation.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use once_cell::sync::Lazy;

use odoo::prelude::*;
use odoo::sql_db::Cursor;

// The odoo-tools dependency: `odoo_tools` is an extern crate in the real crate
// (see crates/core/odoo-orm/Cargo.toml); the unit scratch crate provides it as
// a module instead, and the porting unit's lib.rs re-exports it as
// `crate::odoo_tools` so that this import works in both builds.
#[allow(unused_imports)]

use odoo_tools::sql::{SQL, SqlArg};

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
    // rebuilt.
    /// `registry_sequence`.
    pub registry_sequence: i64,
    /// `registry_caches__`: cache name -> (sequence, data).
    pub registry_caches: IndexMap<String, (i64, Arc<CacheData>)>,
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
}

/// The registries by database name (`Registry.registries`, an LRU of 42).
static REGISTRIES: Lazy<Mutex<odoo_tools::lru::Lru<String, Arc<Registry>>>> =
    Lazy::new(|| Mutex::new(odoo_tools::lru::Lru::new(42)));

/// `Registry.idle_timeout`: registries unused for longer than this are
/// dropped by [`Registry::drop_idle`] (0 disables the mechanism).
pub static IDLE_TIMEOUT: Lazy<Mutex<Duration>> = Lazy::new(|| Mutex::new(Duration::from_secs(0)));

impl Registry {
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
    /// the models, and signal the change. The whole loading machinery needs
    /// the module loader hook and the schema setup; it belongs to unit
    /// orm-registry.
    pub fn new(
        db_name: String,
        install_modules: Vec<String>,
        upgrade_modules: Vec<String>,
        reinit_modules: Vec<String>,
        new_db_demo: Option<bool>,
        lock_wait: u64,
    ) -> OdooResult<Arc<Registry>> {
        let _ = (db_name, install_modules, upgrade_modules, reinit_modules, new_db_demo, lock_wait);
        todo!("TODO(port): registry.py:119 unit orm-registry")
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
            field_setup_dependents: IndexMap::new(),
            many2one_company_dependents: IndexMap::new(),
            not_null_fields: BTreeSet::new(),
            registry_sequence: -1,
            registry_caches: IndexMap::new(),
            has_unaccent: false,
            has_trigram: false,
            has_bytewise_collation: false,
            init_modules: BTreeSet::new(),
            updated_modules: Vec::new(),
            uninstalling_modules: BTreeSet::new(),
            loaded_xmlids: BTreeSet::new(),
            models_to_check: models_to_check.into_iter().collect(),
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
    /// delegate to them. Needs the `_inherit_children` / `_inherits_children`
    /// sets maintained by unit orm-registry.
    pub fn descendants(&self, model_names: &[String], kinds: &[&str]) -> OdooResult<Vec<String>> {
        let _ = (model_names, kinds);
        todo!("TODO(port): registry.py:417 needs model._inherit_children/_inherits_children (unit orm-registry)")
    }

    //
    // Loading and setup — the bodies belong to unit orm-registry.
    //

    /// `registry.load(module)` (registry.py:435): load a module in the
    /// registry, and return the names of the directly modified models.
    pub fn load(&mut self, module: &str) -> OdooResult<Vec<String>> {
        let _ = module;
        todo!("TODO(port): registry.py:435 needs model_classes.add_to_registry (unit orm-registry)")
    }

    /// `registry._setup_models__(cr, model_names=None)` (registry.py:467):
    /// perform the setup of models.
    pub fn setup_models(&mut self, cr: &Cursor, model_names: Option<&[String]>) -> OdooResult<()> {
        let _ = (cr, model_names);
        todo!("TODO(port): registry.py:467 unit orm-registry (registry_setup.rs)")
    }

    /// `registry.setup_signaling()` (registry.py:1097): create the registry
    /// signaling sequences.
    pub fn setup_signaling(&mut self) -> OdooResult<()> {
        todo!("TODO(port): registry.py:1097 unit orm-registry (registry_init.rs)")
    }

    /// `registry.get_sequences(cr)` (registry.py:1131): read the sequences
    /// from the database.
    pub async fn get_sequences(&self, cr: &Cursor) -> OdooResult<(i64, IndexMap<String, i64>)> {
        let _ = cr;
        todo!("TODO(port): registry.py:1131 unit orm-registry (registry_init.rs)")
    }

    /// `registry._signal_changes(cr, names)` (registry.py:1143): increase the
    /// sequences signaling a change.
    pub fn signal_changes(&mut self, cr: &Cursor, names: &[String]) -> OdooResult<()> {
        let _ = (cr, names);
        todo!("TODO(port): registry.py:1143 unit orm-registry (registry_init.rs)")
    }

    /// `registry.cursor(readonly=False)` (registry.py:1168): a new cursor on
    /// the registry's database.
    pub async fn cursor(&self, readonly: bool) -> OdooResult<Cursor> {
        let _ = readonly;
        todo!("TODO(port): registry.py:1168 unit orm-registry (registry_init.rs)")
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
    use crate::model_class::ModelMeta;

    fn partner() -> Arc<ModelClass> {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        Arc::new(class)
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
        assert_eq!(registry.registry_sequence, -1);
        assert!(registry.models.is_empty());
        assert!(registry.field_depends.is_empty());
        assert!(registry.registry_caches.is_empty());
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
}
