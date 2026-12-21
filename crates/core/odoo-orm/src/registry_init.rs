//! Port of `odoo/orm/registry.py` — `Registry::new` (the module loading), the
//! database bookkeeping of `init`, `init_models` and the schema checks (unit:
//! orm-registry).
//!
//! `Registry::new` must not depend on `odoo-modules` (the module loader needs
//! the `ir.module.module` model of the `base` addon, which needs the registry
//! — a cycle in Python, impossible between crates). The cycle is cut with the
//! hook [`crate::addon::module_loader`], installed once at server start
//! (docs/ORM_DESIGN.md §10); the functions of `odoo.modules` that stay out of
//! reach (`db.is_initialized`, `Manifest.for_addon`,
//! `loading.MAX_REMOVED_MODULES`, `loading.reset_modules_state`) are
//! `todo!()` at their exact call sites.
//!
//! The bodies of `Registry::new` / `Registry::load` / `Registry::setup_models`
//! / `Registry::descendants` live here and in `registry_setup.rs` under their
//! Python names (`new_registry`, `load_module`, `_setup_models`,
//! `descendants_of`); the `registry.rs` stubs keep the signatures the first
//! wave chose and are re-pointed at integration (see the status file).

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

use indexmap::IndexMap;

use odoo::exceptions::SqlErrorKind;
use odoo::prelude::*;
use odoo::sql_db::{BoxFuture, Cursor};

use odoo_tools::sql;

use crate::addon::{module_loader, LoadModulesOptions};
use crate::environments::{Environment, Transaction};
use crate::fields::{field_key, FieldDef};
use crate::registry::Registry;
use crate::records::Records;
use crate::utils::SUPERUSER_ID;

/// The functions `Registry::post_init` queues for the end of `init_models`
/// (Python: `partial(func, *args, **kwargs)`, called with no argument).
pub type PostInitFn = Arc<dyn Fn() -> BoxFuture<'static, OdooResult<()>> + Send + Sync>;

/// The functions `Registry::post_constraint` may delay to the end of the
/// registry cycle (Python: `Callable[[BaseCursor], None]`); the port hands
/// them a cursor clone (a `Cursor` is a cheap handle).
pub type ConstraintFn = Arc<dyn Fn(Cursor) -> BoxFuture<'static, OdooResult<()>> + Send + Sync>;

/// The expected foreign keys of `_foreign_keys` (registry.py:848): the value
/// `(table2, column2, ondelete, model, module)` of Python; the model is kept
/// by name (Python keeps the recordset class, used only for reflecting the
/// constraint).
#[derive(Clone, Debug)]
pub struct ForeignKeySpec {
    /// The referenced table.
    pub table2: String,
    /// The referenced column.
    pub column2: String,
    /// The `ON DELETE` policy.
    pub ondelete: String,
    /// The model the field belongs to (Python: the model class).
    pub model: String,
    /// The module that declared the foreign key.
    pub module: String,
}

/// The PostgreSQL `confdeltype` letters (Python `sql._CONFDELTYPES`).
fn _confdeltypes(ondelete: &str) -> Option<&'static str> {
    match ondelete.to_uppercase().as_str() {
        "CASCADE" => Some("c"),
        "RESTRICT" => Some("r"),
        "SET NULL" => Some("n"),
        "SET DEFAULT" => Some("d"),
        "NO ACTION" => Some("a"),
        _ => None,
    }
}

impl Registry {
    /// `Registry.new(db_name, update_module=False, install_modules=(),
    /// upgrade_modules=(), reinit_modules=(), new_db_demo=None,
    /// lock_wait=15)` (registry.py:119): create and return a new registry for
    /// the given database name — set the signaling up, load the modules
    /// through the module loader hook, set up the models, initialize the
    /// schema, and signal the change.
    ///
    /// Deviations from Python:
    /// - the registry is built as an owned value and published in
    ///   [`Registry::registries`] when it becomes shared (a placeholder is
    ///   published during the loading, keeping the reentrancy guard of
    ///   Python's `registries[db_name] = registry`);
    /// - `load_modules` cannot replace the loading registry in the port (the
    ///   hook receives `&mut Registry`), so the re-read of
    ///   `cls.registries[db_name]` after the loading is dropped;
    /// - the CPython GC tuning (`gc.disabling_gc`) is dropped.
    pub async fn new_registry(
        db_name: String,
        mut install_modules: Vec<String>,
        mut upgrade_modules: Vec<String>,
        mut reinit_modules: Vec<String>,
        new_db_demo: Option<bool>,
        lock_wait: u64,
    ) -> OdooResult<Arc<Registry>> {
        // if (registry := cls.registries.get(db_name)) and not registry.ready:
        //     raise Exception('Registry for database %s can not be loaded recursively')
        {
            let registries = Registry::registries();
            if let Some(existing) = registries.get(&db_name) {
                if !existing.ready {
                    return Err(OdooError::internal(format!(
                        "Registry for database {db_name} can not be loaded recursively"
                    )));
                }
            }
        }

        let t0 = Instant::now();
        let mut update_module = false;
        let first_registry = Registry::registries().is_empty();

        // Initializing a registry will call general code which will in turn
        // call Registry() to obtain the registry being initialized. Make it
        // available in the registries dictionary then remove it if an
        // exception is raised (the port publishes a placeholder: the loading
        // itself works on an owned registry).
        Registry::registries().insert(
            db_name.clone(),
            Arc::new(Registry::init(&db_name, Vec::new())),
        );

        let result: OdooResult<Registry> = {
            let db_name = db_name.clone();
            async move {
            let mut registry = Registry::init(&db_name, Vec::new());
            registry.setup_signaling().await?;
            if !upgrade_modules.is_empty() || !install_modules.is_empty() || !reinit_modules.is_empty() {
                update_module = true;
            }

            // The transaction 'cr' defines a critical section for
            // multi-worker concurrency control. It uses a shared lock to
            // avoid registry updates while loading modules, and an exclusive
            // lock when updating the registry.
            let cr = registry.cursor(false).await?;
            cr.execute(&format!("SET SESSION lock_timeout = '{}s'", lock_wait), &[]).await?;

            if !update_module {
                // acquire the shared lock at the session level; this enables
                // to guard several transactions under the lock until the
                // cursor is closed
                cr.execute("SELECT pg_advisory_lock_shared(hashtext('registry_loading'))", &[]).await?;
                if db_is_initialized(&cr).await? {
                    // check whether we have a partially upgraded database
                    // that needs updating; PostgreSQL will detect deadlocks
                    // if several processes have the shared lock and try to
                    // acquire the exclusive lock
                    cr.commit().await?;
                    cr.execute(
                        "SELECT name, state FROM ir_module_module \
                         WHERE state IN ('to upgrade', 'to install', 'to remove') \
                         ORDER BY state = 'to remove' DESC",
                        &[],
                    )
                    .await?;
                    // modules that cannot be loaded (missing or not
                    // installable) stay in their transient state, an update
                    // would not change anything
                    for row in cr.fetchall().await? {
                        let name = row.first().and_then(Value::as_str).unwrap_or_default().to_string();
                        let state = row.get(1).and_then(Value::as_str).unwrap_or_default();
                        if state == "to remove" || manifest_installable(&name).await? {
                            log::info!("Force module updates, some modules must be installed/uninstalled/upgraded");
                            update_module = true;
                            break;
                        }
                    }
                }
            }
            let mut retries;
            if update_module {
                // acquire the exclusive lock; multiple workers were loading
                // the database and try to upgrade it, only one will succeed
                if let Err(err) = cr.execute("SELECT pg_advisory_lock(hashtext('registry_loading'))", &[]).await {
                    if matches!(&err, OdooError::Sql(sql_err) if sql_err.kind == SqlErrorKind::DeadlockDetected) {
                        return Err(OdooError::concurrency(
                            "Deadlock when waiting for lock to update the registry",
                        ));
                    }
                    return Err(err);
                }
                cr.commit().await?;
                retries = 5;
                if db_is_initialized(&cr).await? {
                    cr.execute("SELECT COUNT(*) FROM ir_module_module WHERE state = 'to remove'", &[]).await?;
                    let to_remove = cr
                        .fetchone()
                        .await?
                        .and_then(|row| row.first().and_then(Value::as_i64))
                        .unwrap_or(0);
                    let max_removed_modules = max_removed_modules().await?;
                    retries += (to_remove / max_removed_modules).max(0) as usize;
                }
            } else {
                retries = 1;
            }

            // now load modules
            let new_db_demo = new_db_demo.unwrap_or_else(|| odoo::config::config().with_demo);
            let _ = first_registry; // Python: gc.disabling_gc(), dropped
            let mut loaded = false;
            for _ in 0..retries {
                // load_modules multiple times in case there are modules to be
                // uninstalled; the load happens on the owned registry, in a
                // fresh context in Python (contextvars — dropped)
                let options = LoadModulesOptions {
                    update_module,
                    install_modules: install_modules.clone(),
                    upgrade_modules: upgrade_modules.clone(),
                    reinit_modules: reinit_modules.clone(),
                    new_db_demo: Some(new_db_demo),
                };
                let loader = module_loader()?;
                match loader.load_modules(&mut registry, &cr, &options) {
                    Ok(()) => cr.commit().await?,
                    Err(err) => {
                        cr.rollback().await?;
                        reset_modules_state(&cr).await?;
                        cr.commit().await?;
                        return Err(err);
                    }
                }
                if registry.loaded {
                    loaded = true;
                    break;
                }
                // the Python loading replaces the registry
                // (`registry = object.__new__(cls); registry.init(...)`) when
                // modules were uninstalled
                let models_to_check = registry.models_to_check.iter().cloned().collect();
                registry = Registry::init(&db_name, models_to_check);
                registry.setup_signaling().await?;
                Registry::registries().insert(
                    db_name.clone(),
                    Arc::new(Registry::init(&db_name, Vec::new())),
                );
                // rebind the transaction to the new registry: Python calls
                // `cr.transaction.reset()`; the port's transaction carries a
                // snapshot registry installed by the module loader (see
                // porting/status/modules-loading.md), rebinding it is left to
                // the integrator
                upgrade_modules = Vec::new();
                install_modules = Vec::new();
                reinit_modules = Vec::new();
            }
            if !loaded {
                return Err(OdooError::internal(format!(
                    "Failed to load registry after {retries} attempts"
                )));
            }

            registry.ready = true;
            Ok(registry)
            }
        }
        .await;

        match result {
            Ok(registry) => {
                registry.last_used.lock().expect("last_used lock").clone_from(&Instant::now());
                let registry = Arc::new(registry);
                Registry::registries().insert(db_name, Arc::clone(&registry));
                log::info!("Registry loaded in {:.3}s", t0.elapsed().as_secs_f64());
                Registry::drop_idle();
                Ok(registry)
            }
            Err(err) => {
                Registry::registries().pop(&db_name);
                // Python logs at ERROR, or WARNING while acquiring the locks
                log::error!("Failed to load registry");
                Err(err)
            }
        }
    }

    /// The database capability checks of `init` (registry.py:351-355):
    /// `db.has_unaccent(cr)`, `db.has_trigram(cr)`,
    /// `db.has_bytewise_collation(cr)`; `unaccent`/`unaccent_python` follow
    /// from `has_unaccent`.
    pub async fn init_db_bookkeeping(&mut self) -> OdooResult<()> {
        let cr = self.cursor(false).await?;
        let _ = &cr;
        todo!("TODO(port): registry.py:353 uses odoo_modules::db::has_unaccent/has_trigram/has_bytewise_collation (unit modules-db)")
    }

    /// `post_init(func, *args, **kwargs)` (registry.py:786): register a
    /// function to call at the end of [`Registry::init_models`]. Python binds
    /// the arguments with `partial`; the port takes the bound closure.
    pub fn post_init(&self, func: PostInitFn) {
        self.post_init_queue().push_back(func);
    }

    /// `post_constraint(cr, func, key)` (registry.py:790): call the given
    /// function, and delay it if it fails during an upgrade.
    pub async fn post_constraint(&self, cr: &Cursor, func: ConstraintFn, key: &str) -> OdooResult<()> {
        let queued = self.constraint_queue().contains_key(key);
        if !queued {
            // Module A may try to apply a constraint and fail but another
            // module B inheriting from Module A may try to reapply the same
            // constraint and succeed; the constraint would already be in the
            // queue and would be executed again at the end of the registry
            // cycle and fail, therefore a constraint should only be applied
            // if it's not already marked as "to be applied"
            let attempt = cr.in_savepoint(|cr| func(cr)).await;
            if let Err(err) = attempt {
                if self.is_install() {
                    log::error!(target: "odoo.schema", "Constraint not added: {err}");
                } else {
                    log::info!(target: "odoo.schema", "Constraint not added: {err}");
                    self.constraint_queue().insert(key.to_string(), func);
                }
            }
            Ok(())
        } else {
            self.constraint_queue().insert(key.to_string(), func);
            Ok(())
        }
    }

    /// `finalize_constraints(cr)` (registry.py:811): call the delayed
    /// functions from [`Registry::post_constraint`].
    pub async fn finalize_constraints(&self, cr: &Cursor) -> OdooResult<()> {
        let funcs: Vec<ConstraintFn> = self.constraint_queue().values().cloned().collect();
        for func in funcs {
            let attempt = cr.in_savepoint(|cr| func(cr)).await;
            if let Err(err) = attempt {
                // warn only, this is not a deployment showstopper, and can
                // sometimes be a transient error
                log::warn!(target: "odoo.schema", "Constraint not added during finalize: {err}");
            }
        }
        self.constraint_queue().clear();
        Ok(())
    }

    /// `init_models(cr, model_names, context, install=True)` (registry.py:823):
    /// initialize a list of models (given by their name). Call methods
    /// ``_auto_init`` and ``init`` on each model to create or update the
    /// database tables supporting the models.
    ///
    /// The ``context`` may contain the following items:
    /// - ``module``: the name of the module being installed/updated, if any;
    /// - ``update_custom_fields``: whether custom fields should be updated.
    pub async fn init_models(
        &mut self,
        cr: &Cursor,
        model_names: &[String],
        context: &Object,
        install: bool,
    ) -> OdooResult<()> {
        if model_names.is_empty() {
            return Ok(());
        }

        if let Some(module) = context.get("module") {
            log::info!("module {}: creating or updating database tables", module.to_string());
        } else if context.get("models_to_check").map(Value::is_truthy).unwrap_or(false) {
            log::info!("verifying fields for every extended model");
        }

        // Python: `Environment(cr, SUPERUSER_ID, context)` over this very
        // registry; the port takes the transaction's snapshot registry when a
        // transaction is installed (see modules-loading), a fresh one
        // otherwise
        let registry_arc = Transaction::current(cr)
            .map(|transaction| transaction.registry())
            .unwrap_or_else(|| {
                Arc::new(Registry::init(&self.db_name, self.models_to_check.iter().cloned().collect()))
            });
        let env = Environment::new(cr.clone(), SUPERUSER_ID, context.clone(), false, registry_arc)?;
        if let Some(transaction) = Transaction::current(cr) {
            transaction.will_change_registry();
        }

        // (table1, column1) -> (table2, column2, ondelete, model, module)
        *self.post_init_queue() = VecDeque::new();
        *self.foreign_keys() = IndexMap::new();
        self.set_is_install(install);

        let result = async {
            for model_name in model_names {
                let model = env.model(model_name);
                model.call("_auto_init", &[], &Object::new()).await?;
                model.call("init", &[], &Object::new()).await?;
            }

            for (model, method) in [
                ("ir.model", "_reflect_models"),
                ("ir.model.fields", "_reflect_fields"),
                ("ir.model.fields.selection", "_reflect_selections"),
                ("ir.model.constraint", "_reflect_constraints"),
                ("ir.model.inherit", "_reflect_inherits"),
            ] {
                let args = vec![Value::from_vec(model_names.iter().map(|name| Value::from(name.as_str())))];
                env.model(model).call(method, &args, &Object::new()).await?;
            }

            *self.ordinary_tables() = None;

            while let Some(func) = self.post_init_queue().pop_front() {
                func().await?;
            }

            self.check_indexes(cr, model_names).await?;
            self.check_foreign_keys(cr).await?;

            env.flush_all().await?;

            // make sure all tables are present
            self.check_tables_exist(cr).await?;
            OdooResult::Ok(())
        }
        .await;

        // Python deletes the bookkeeping attributes in a `finally`; the port
        // empties them
        *self.post_init_queue() = VecDeque::new();
        *self.foreign_keys() = IndexMap::new();
        result
    }

    /// `check_null_constraints(cr)` (registry.py:880): check that all
    /// not-null constraints are set.
    pub async fn check_null_constraints(&mut self, cr: &Cursor) -> OdooResult<()> {
        cr.execute(
            r#"
            SELECT c.relname, a.attname
            FROM pg_attribute a
            JOIN pg_class c ON a.attrelid = c.oid
            WHERE c.relnamespace = current_schema::regnamespace
            AND a.attnotnull = true
            AND a.attnum > 0
            AND a.attname != 'id';
        "#,
            &[],
        )
        .await?;
        let not_null_columns: Vec<(String, String)> = cr
            .fetchall()
            .await?
            .into_iter()
            .filter_map(|row| match (row.first(), row.get(1)) {
                (Some(table), Some(column)) => Some((table.as_str()?.to_string(), column.as_str()?.to_string())),
                _ => None,
            })
            .collect();

        self.not_null_fields.clear();
        for (model_name, model) in self.models.iter() {
            if model.is_auto() && !model.is_abstract() {
                for (field_name, field) in &model.fields {
                    if field_name == "id" {
                        self.not_null_fields.insert(field_key(model_name, field_name));
                    } else if field.required == Some(true) && field.column_type().is_some() {
                        if field.store == Some(true) {
                            if not_null_columns.contains(&(model.table(), field_name.clone())) {
                                self.not_null_fields.insert(field_key(model_name, field_name));
                            } else if sql::column_exists(cr, &model.table(), field_name).await? {
                                log::warn!(target: "odoo.schema", "Missing not-null constraint on {}", field.display_name());
                            }
                        } else if field.compute.is_some() {
                            // Python: `field.compute_sql`, not ported yet;
                            // the compute marker is the closest equivalent
                            self.not_null_fields.insert(field_key(model_name, field_name));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// `check_indexes(cr, model_names)` (registry.py:908): create or drop
    /// column indexes for the given models.
    pub async fn check_indexes(&self, cr: &Cursor, model_names: &[String]) -> OdooResult<()> {
        let mut expected: Vec<(String, String, FieldDef)> = Vec::new();
        for model_name in model_names {
            let Some(model) = self.get(model_name) else { continue };
            if !(model.is_auto() && !model.is_abstract()) {
                continue;
            }
            for field in model.fields.values() {
                if field.column_type().is_some() && field.store == Some(true) {
                    expected.push((sql::make_index_name(&model.table(), &field.name), model.table(), field.clone()));
                }
            }
        }
        if expected.is_empty() {
            return Ok(());
        }

        // retrieve existing indexes with their table and access method
        let index_names: Vec<Value> = expected.iter().map(|(name, _, _)| Value::from(name.as_str())).collect();
        cr.execute(
            r#"
            SELECT idx.relname, tbl.relname, am.amname, ix.indpred IS NOT NULL
              FROM pg_index ix
              JOIN pg_class idx ON idx.oid = ix.indexrelid
              JOIN pg_class tbl ON tbl.oid = ix.indrelid
              JOIN pg_am am ON am.oid = idx.relam
             WHERE idx.relname IN %s
               AND idx.relnamespace = current_schema::regnamespace
        "#,
            &[Value::Tuple(index_names)],
        )
        .await?;
        let mut existing: IndexMap<String, (String, String, bool)> = IndexMap::new();
        for row in cr.fetchall().await? {
            let name = row.first().and_then(Value::as_str).unwrap_or_default().to_string();
            let table = row.get(1).and_then(Value::as_str).unwrap_or_default().to_string();
            let method = row.get(2).and_then(Value::as_str).unwrap_or_default().to_string();
            let partial = row.get(3).map(Value::is_truthy).unwrap_or(false);
            existing.insert(name, (table, method, partial));
        }

        use crate::fields::IndexSpec;
        for (indexname, tablename, field) in &expected {
            let index = field.index.clone().unwrap_or(IndexSpec::None);
            let translated = field.is_translated();
            if !matches!(index, IndexSpec::None)
                && translated
                && !matches!(index, IndexSpec::Trigram)
            {
                log::warn!(target: "odoo.schema", "Index attribute on {} ignored, only trigram index is supported for translated fields", field.display_name());
                continue;
            }

            // whether the field should be backed by an index, and the access
            // method (gin for trigram, btree otherwise) it is expected to use
            let has_index = !matches!(index, IndexSpec::None);
            let mut will_index = has_index
                && ((!translated && !matches!(index, IndexSpec::Trigram))
                    || (matches!(index, IndexSpec::Trigram) && self.has_trigram));
            let stale;
            if let Some((_, method, partial)) = existing.get(indexname) {
                // The index exists, check if it is stale.
                let expected_method = if matches!(index, IndexSpec::Trigram) { "gin" } else { "btree" };
                let mut is_stale = method != expected_method;
                if expected_method == "btree" {
                    is_stale |= *partial != matches!(index, IndexSpec::BTreeNotNull);
                }
                stale = is_stale;
                will_index &= stale; // create only when stale
            } else {
                stale = false;
            }

            if will_index {
                let mut column_expression = format!("\"{}\"", field.name);
                let expression;
                let method;
                let where_clause;
                if matches!(index, IndexSpec::Trigram) {
                    if translated {
                        column_expression = format!("(jsonb_path_query_array({column_expression}, '$.*')::text)");
                    }
                    // add `unaccent` to the trigram index only because the
                    // trigram indexes are mainly used for (=)ilike search;
                    // the port collapses the `FunctionStatus` tri-state of
                    // `has_unaccent` to the boolean the registry carries
                    if self.has_unaccent {
                        column_expression = match self.unaccent(column_expression.clone()).into_sql() {
                            Ok(sql) => sql.into_parts().0,
                            Err(_) => column_expression,
                        };
                    }
                    expression = format!("{column_expression} gin_trgm_ops");
                    method = "gin";
                    where_clause = String::new();
                } else if matches!(index, IndexSpec::BTreeNotNull) && field.company_dependent {
                    // company dependent condition will use extra
                    // `AND col IS NOT NULL` to use the index.
                    expression = format!("({column_expression} IS NOT NULL)");
                    method = "btree";
                    where_clause = format!("{column_expression} IS NOT NULL");
                } else {
                    // index in ['btree', 'btree_not_null', True]
                    expression = column_expression.clone();
                    method = "btree";
                    where_clause = if matches!(index, IndexSpec::BTreeNotNull) {
                        format!("{column_expression} IS NOT NULL")
                    } else {
                        String::new()
                    };
                }
                let (indexname, tablename) = (indexname.clone(), tablename.clone());
                cr.in_savepoint(|cr| {
                    let (indexname, tablename, expression, method, where_clause, stale) = (
                        indexname.clone(),
                        tablename.clone(),
                        expression.clone(),
                        method.to_string(),
                        where_clause.clone(),
                        stale,
                    );
                    Box::pin(async move {
                        if stale {
                            sql::drop_index(&cr, &indexname, &tablename).await?;
                        }
                        sql::create_index(&cr, &indexname, &tablename, &[expression.as_str()], &method, &where_clause, None, false).await?;
                        Ok(())
                    })
                })
                .await
                .inspect_err(|err| {
                    // Python catches psycopg2.OperationalError only; the
                    // port logs every failure the same way
                    log::error!(target: "odoo.schema", "Unable to add index {indexname:?} for {tablename:?}: {err}");
                })
                .ok();
            } else if !has_index && existing.get(indexname).map(|(table, _, _)| table == tablename).unwrap_or(false) {
                log::info!(target: "odoo.schema", "Keep unexpected index {indexname} on table {tablename}");
            }
        }
        Ok(())
    }

    /// `add_foreign_key(table1, column1, table2, column2, ondelete, model,
    /// module, force=True)` (registry.py:1002): specify an expected foreign
    /// key.
    pub fn add_foreign_key(
        &self,
        table1: &str,
        column1: &str,
        table2: &str,
        column2: &str,
        ondelete: &str,
        model: &str,
        module: &str,
        force: bool,
    ) {
        let key = (table1.to_string(), column1.to_string());
        let val = ForeignKeySpec {
            table2: table2.to_string(),
            column2: column2.to_string(),
            ondelete: ondelete.to_string(),
            model: model.to_string(),
            module: module.to_string(),
        };
        if force {
            self.foreign_keys().insert(key, val);
        } else {
            self.foreign_keys().entry(key).or_insert(val);
        }
    }

    /// `check_foreign_keys(cr)` (registry.py:1015): create or update the
    /// expected foreign keys.
    pub async fn check_foreign_keys(&self, cr: &Cursor) -> OdooResult<()> {
        let foreign_keys = self.foreign_keys().clone();
        if foreign_keys.is_empty() {
            return Ok(());
        }

        // determine existing foreign keys on the tables
        let tables: Vec<Value> = foreign_keys
            .keys()
            .map(|(table, _)| Value::from(table.as_str()))
            .collect();
        cr.execute(
            r#"
            SELECT fk.conname, c1.relname, a1.attname, c2.relname, a2.attname, fk.confdeltype
            FROM pg_constraint AS fk
            JOIN pg_class AS c1 ON fk.conrelid = c1.oid
            JOIN pg_class AS c2 ON fk.confrelid = c2.oid
            JOIN pg_attribute AS a1 ON a1.attrelid = c1.oid AND fk.conkey[1] = a1.attnum
            JOIN pg_attribute AS a2 ON a2.attrelid = c2.oid AND fk.confkey[1] = a2.attnum
            WHERE fk.contype = 'f' AND c1.relname IN %s
            AND c1.relnamespace = current_schema::regnamespace
        "#,
            &[Value::Tuple(tables)],
        )
        .await?;
        let mut existing: IndexMap<(String, String), (String, String, String, String)> = IndexMap::new();
        for row in cr.fetchall().await? {
            let name = row.first().and_then(Value::as_str).unwrap_or_default().to_string();
            let table1 = row.get(1).and_then(Value::as_str).unwrap_or_default().to_string();
            let column1 = row.get(2).and_then(Value::as_str).unwrap_or_default().to_string();
            let table2 = row.get(3).and_then(Value::as_str).unwrap_or_default().to_string();
            let column2 = row.get(4).and_then(Value::as_str).unwrap_or_default().to_string();
            let deltype = row.get(5).and_then(Value::as_str).unwrap_or_default().to_string();
            existing.insert((table1, column1), (name, table2, column2, deltype));
        }

        // create or update foreign keys
        for ((table1, column1), spec) in &foreign_keys {
            let Some(deltype) = _confdeltypes(&spec.ondelete) else {
                return Err(OdooError::internal(format!("Unknown ondelete policy {:?}", spec.ondelete)));
            };
            let key = (table1.clone(), column1.clone());
            match existing.get(&key) {
                None => {
                    sql::add_foreign_key(cr, table1, column1, &spec.table2, &spec.column2, &spec.ondelete).await?;
                    let conname = sql::get_foreign_keys(cr, table1, column1, &spec.table2, &spec.column2, &spec.ondelete)
                        .await?
                        .first()
                        .cloned()
                        .unwrap_or_default();
                    self.reflect_constraint(&spec.model, &conname, "f", None, &spec.module).await?;
                }
                Some((conname, current_table2, current_column2, current_deltype))
                    if (current_table2.as_str(), current_column2.as_str(), current_deltype.as_str())
                        != (spec.table2.as_str(), spec.column2.as_str(), deltype) =>
                {
                    sql::drop_constraint(cr, table1, conname).await?;
                    sql::add_foreign_key(cr, table1, column1, &spec.table2, &spec.column2, &spec.ondelete).await?;
                    let conname = sql::get_foreign_keys(cr, table1, column1, &spec.table2, &spec.column2, &spec.ondelete)
                        .await?
                        .first()
                        .cloned()
                        .unwrap_or_default();
                    self.reflect_constraint(&spec.model, &conname, "f", None, &spec.module).await?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// `model.env['ir.model.constraint']._reflect_constraint(...)` of
    /// `check_foreign_keys` (registry.py:1046): the ir.model.constraint unit
    /// owns the reflection.
    async fn reflect_constraint(
        &self,
        _model: &str,
        _name: &str,
        _definition: &str,
        _constraint_type: Option<&str>,
        _module: &str,
    ) -> OdooResult<()> {
        todo!("TODO(port): registry.py:1046 uses ir.model.constraint._reflect_constraint (unit base-ir-model)")
    }

    /// `check_tables_exist(cr)` (registry.py:1053): verify that all tables
    /// are present and try to initialize those that are missing.
    pub async fn check_tables_exist(&self, cr: &Cursor) -> OdooResult<()> {
        let registry_arc = Transaction::current(cr)
            .map(|transaction| transaction.registry())
            .unwrap_or_else(|| {
                Arc::new(Registry::init(&self.db_name, self.models_to_check.iter().cloned().collect()))
            });
        let env = Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), false, registry_arc)?;
        let mut table2model: IndexMap<String, String> = IndexMap::new();
        for (name, model) in self.models.iter() {
            if !model.is_abstract() {
                table2model.insert(model.table(), name.clone());
            }
        }
        let table_names: Vec<&str> = table2model.keys().map(String::as_str).collect();
        let existing = sql::existing_tables(cr, &table_names).await?;
        let missing_tables: Vec<String> = table2model
            .keys()
            .filter(|table| !existing.contains(*table))
            .cloned()
            .collect();

        if !missing_tables.is_empty() {
            let missing_models: Vec<String> = missing_tables
                .iter()
                .filter_map(|table| table2model.get(table).cloned())
                .collect();
            log::info!("Models have no table: {}.", missing_models.join(", "));
            // recreate missing tables
            for name in &missing_models {
                log::info!("Recreate table of model {name}.");
                env.model(name).call("init", &[], &Object::new()).await?;
            }
            env.flush_all().await?;
            // check again, and log errors if tables are still missing
            let existing = sql::existing_tables(cr, &table_names).await?;
            for table in &missing_tables {
                if !existing.contains(table) {
                    let model = table2model.get(table).cloned().unwrap_or_default();
                    log::error!("Model {model} has no table.");
                }
            }
        }
        Ok(())
    }

    /// `is_an_ordinary_table(model)` (registry.py:1080): return whether the
    /// given model has an ordinary table. The port takes the table name (the
    /// Python argument is the model class).
    pub async fn is_an_ordinary_table(&self, cr: &Cursor, table: &str) -> OdooResult<bool> {
        {
            let ordinary_tables = self.ordinary_tables();
            if let Some(tables) = &*ordinary_tables {
                return Ok(tables.contains(table));
            }
        }
        let tables: Vec<Value> = self.models.values().map(|model| Value::from(model.table())).collect();
        cr.execute(
            r#"
            SELECT c.relname
              FROM pg_class c
             WHERE c.relname IN %s
               AND c.relkind = 'r'
               AND c.relnamespace = current_schema::regnamespace
        "#,
            &[Value::Tuple(tables)],
        )
        .await?;
        let ordinary: std::collections::BTreeSet<String> = cr
            .fetchall()
            .await?
            .into_iter()
            .filter_map(|mut row| row.drain(..).next())
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect();
        let result = ordinary.contains(table);
        *self.ordinary_tables() = Some(ordinary);
        Ok(result)
    }
}

/// `_is_an_ordinary_table()` (models.py:629): the `BaseModel` method, calling
/// the registry. The port keeps it as a free function over the recordset
/// (`Records` belongs to the orm-records unit).
pub async fn _is_an_ordinary_table(recs: &Records) -> OdooResult<bool> {
    let registry = recs.env().registry();
    registry.is_an_ordinary_table(recs.env().cr(), &recs.class().table()).await
}

/// `odoo.modules.db.is_initialized(cr)` (unit modules-db).
async fn db_is_initialized(cr: &Cursor) -> OdooResult<bool> {
    let _ = cr;
    todo!("TODO(port): registry.py:190 uses odoo_modules::db::is_initialized (unit modules-db)")
}

/// `Manifest.for_addon(name, display_warning=False).get('installable')`
/// (unit modules-graph).
async fn manifest_installable(_name: &str) -> OdooResult<bool> {
    todo!("TODO(port): registry.py:205 uses modules_graph Manifest::for_addon (unit modules-graph)")
}

/// `odoo.modules.loading.MAX_REMOVED_MODULES` (unit modules-loading).
async fn max_removed_modules() -> OdooResult<i64> {
    todo!("TODO(port): registry.py:226 uses odoo_modules::loading::MAX_REMOVED_MODULES (unit modules-loading)")
}

/// `odoo.modules.loading.reset_modules_state(cr)` (unit modules-loading).
async fn reset_modules_state(cr: &Cursor) -> OdooResult<()> {
    let _ = cr;
    todo!("TODO(port): registry.py:252 uses odoo_modules::loading::reset_modules_state (unit modules-loading)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_confdeltypes() {
        assert_eq!(_confdeltypes("cascade"), Some("c"));
        assert_eq!(_confdeltypes("RESTRICT"), Some("r"));
        assert_eq!(_confdeltypes("Set Null"), Some("n"));
        assert_eq!(_confdeltypes("set default"), Some("d"));
        assert_eq!(_confdeltypes("no action"), Some("a"));
        assert_eq!(_confdeltypes("unknown"), None);
    }

    /// `add_foreign_key` bookkeeping (without a database: only the map).
    #[test]
    fn test_foreign_keys_bookkeeping() {
        let registry = Registry::init("test_db", Vec::new());
        registry.add_foreign_key("a", "b_id", "b", "id", "cascade", "a", "module_a", true);
        registry.add_foreign_key("a", "b_id", "b", "id", "restrict", "a", "module_b", true);
        // force overwrites
        assert_eq!(
            registry
                .foreign_keys()
                .get(&("a".to_string(), "b_id".to_string()))
                .map(|spec| spec.ondelete.as_str()),
            Some("restrict")
        );
        registry.add_foreign_key("a", "c_id", "c", "id", "set null", "a", "module_c", false);
        assert_eq!(registry.foreign_keys().len(), 2);
        // no force keeps the first
        registry.add_foreign_key("a", "c_id", "d", "id", "cascade", "a", "module_d", false);
        assert_eq!(
            registry
                .foreign_keys()
                .get(&("a".to_string(), "c_id".to_string()))
                .map(|spec| spec.table2.as_str()),
            Some("c")
        );
    }

    /// The post-init queue: post_init registers, init_models consumes (the
    /// queue handling only — the DB steps of init_models need a database).
    #[test]
    fn test_post_init_queue() {
        let registry = Registry::init("test_db", Vec::new());
        let called = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let func: PostInitFn = {
            let counter = Arc::clone(&called);
            Arc::new(move || {
                let counter = Arc::clone(&counter);
                Box::pin(async move {
                    counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                })
            })
        };
        registry.post_init(Arc::clone(&func));
        registry.post_init(func);
        assert_eq!(registry.post_init_queue().len(), 2);
        // drain like init_models does
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        runtime
            .block_on(async {
                while let Some(func) = registry.post_init_queue().pop_front() {
                    func().await?;
                }
                OdooResult::Ok(())
            })
            .unwrap();
        assert_eq!(called.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(registry.post_init_queue().is_empty());
    }

    /// The constraint queue bookkeeping (post_constraint with a savepoint
    /// needs a cursor; the DB-less test exercises the queue only).
    #[test]
    fn test_constraint_queue() {
        let registry = Registry::init("test_db", Vec::new());
        let failing: ConstraintFn = Arc::new(|_cr| Box::pin(async { Err(OdooError::internal("nope")) }));
        registry.constraint_queue().insert("k".to_string(), failing);
        assert!(registry.constraint_queue().contains_key("k"));
        registry.constraint_queue().clear();
        assert!(registry.constraint_queue().is_empty());
    }
}
