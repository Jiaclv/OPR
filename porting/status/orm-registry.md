# orm-registry
- Crate: odoo-orm (`crates/core/odoo-orm`)
- Source: odoo/orm/model_classes.py, odoo/orm/registry.py (split), odoo/orm/models_transient.py, odoo/orm/models_cached.py
- Status: partial (every symbol of the four Python files has a Rust home and
  the ported logic is complete; the `todo!()`s are call sites into units that
  do not exist in this unit's scratch crate — odoo-modules, ir.model/ir.model.fields,
  the ormcache dispatcher wiring; `u.cmd orm-registry check` is clean, and
  `u.cmd orm-registry test` runs the whole unit crate: **484 passed, 0 failed,
  6 ignored — all 6 are other units' PostgreSQL/dependency-gated tests**)

## Ported
- model_classes.rs: `add_to_registry` (model_classes.py:165 — the
  create-or-extend flow, `parent_names = _inherit + ['base']`, the
  `LastOrderedSet` override order over the parents' definitions,
  `_check_model_extension` before reuse, the `_inherit_module` /
  `_inherit_children` bookkeeping, `check_pg_name`, the TransientModel
  log_access check, marking the descendants for setup); `_check_model_extension`
  (:248), `_check_model_parent_extension` (:273, with the class attrs as
  parameters — the composed class may not be in the registry yet);
  `magic_base_fields` / `magic_log_access_fields` (the `id`/`display_name` of
  models.py:514 and the columns `MetaModel.__init__` adds, models.py:304-313);
  `merge_field_defs` (the `_base_fields__` consolidation of fields.py
  `_get_attrs`: parameter-by-parameter, most-derived wins, the
  `isinstance(field, type(self))` type-compat reset, mirroring the Python
  field class hierarchy Monetary/Integer/Reference/Image subtyping);
  `collect_definitions` (the `_setup` step 1 collection: magic fields first,
  defs least derived first, log columns on the defining definition);
  `collect_table_objects` (the `_setup` step 7); `add_field` (:628, with the
  `ir.model.fields._is_manual_name` check inlined and the BaseModel-mro
  `getattr` stand-in), `pop_field` (:655); `ModelComposition` (the per-model
  metaclass bookkeeping: `_base_classes__`, `_inherit_children`,
  `_inherits_children`, `_setup_done__`, `_original_module`,
  `_inherit_module`, `_custom`, `_table_objects`, `_depends`); `descendants_of`
  (registry.py:417); `init_model_class_attributes` (model_classes.py:281 —
  merged meta, `_log_access = _auto` rule, `_inherits`/`_depends` merge,
  parents' `_inherits_children`, recursion into `_inherit_children`, and the
  composition-time fields + `compose_methods`); `compose_methods` (the method
  chains: definitions most derived first, `base_model_methods()` +
  `_post_model_setup__` closing, the `@api.onchange`/`@api.constrains`/
  `@api.ondelete` maps); `_check_inherits` (:497), `_add_inherited_fields`
  (:512); `empty_records` (the `model_cls(env, (), ())` stand-in)
- registry_setup.rs: `Registry::_setup_models` (registry.py:467 — the
  transaction/env setup, the ready/not-ready ormcache invalidation and the
  `invalidated_in_setup` layer fixup, full vs incremental (`descendants`,
  many2many_relations pruning, the per-field re-setup marks — the port marks
  the models for full re-setup where Python restores `_base_fields__` in
  place), `field_depends`/`field_depends_context` computation, the
  `_register_hook` re-installation, `check_null_constraints`);
  `Registry::setup_model_classes` (model_classes.py:321), `_prepare_setup`
  (:353), `_setup_model` (:373 — the definition collection with the
  translated/company-dependent database patches, merge, manual fields hook,
  parent recursion, `_add_inherited_fields`, rec_name/active_name/table
  objects), `_setup_fields_model` (:543, the
  `many2one_company_dependents` bookkeeping), `add_manual_models` (:567 —
  the custom-model cleanup; the ir.model part is a todo),
  `_add_manual_fields` (:612, todo), `collect_field_definitions` (the DB
  patches around `collect_definitions`); the trigger structures: `TriggerTree`
  (registry.py:1192 — `increase`, `depth_first`, `merge` with `select`),
  `field_inverses` (:602, cached), `field_computed` (:611, cached, with the
  three consistency warnings), `_field_triggers` (:740, cached),
  `get_field_trigger_tree` (:690, transitive closure + the `concat`
  m2o/o2m collapse, cached), `get_trigger_tree` (:651),
  `get_dependent_fields` (:664), `is_modifying_relation` (:770),
  `discard_fields` (:672), `reset_cached_properties`,
  `resolve_depends` (fields.py:927, the chains the triggers need), the
  registered `_post_model_setup__` (models.py:525, left to this unit by
  orm-records), `Registry::load_module` (:435 — the body of the
  `Registry::load` stub; the definitions come from the caller, the port's
  `AddonDef.models`)
- registry_init.rs: `Registry::new_registry` (registry.py:119 — the full
  loading flow: the recursive-load guard over `Registry::registries`, the
  signaling setup, `SET SESSION lock_timeout`, the shared/exclusive advisory
  locks with the ConcurrencyError on deadlock, the force-update detection,
  the retry loop calling `module_loader().load_modules` and the registry
  replacement when modules were uninstalled, `ready = true`, `_drop_idle`);
  `init_db_bookkeeping` (the `init` capability checks, todo at the
  odoo-modules calls); `post_init` (:786), `post_constraint` (:790),
  `finalize_constraints` (:811); `init_models` (:823); `check_null_constraints`
  (:880); `check_indexes` (:908 — the stale-index re-creation, trigram/btree
  expression building, the savepoint-wrapped create); `add_foreign_key`
  (:1002), `check_foreign_keys` (:1015, with the `_CONFDELTYPES` mapping);
  `check_tables_exist` (:1053); `is_an_ordinary_table` (:1080) and
  `_is_an_ordinary_table(recs)` (models.py:629, the `Records`-shaped helper
  orm-records waits on); the types `PostInitFn` / `ConstraintFn` /
  `ForeignKeySpec`
- models_transient.rs: `transient_max_count` / `transient_max_hours` (the
  lazy classproperties, read from the config on every call), `GC_UNLINK_LIMIT`,
  `_transient_vacuum` (:29), `_transient_clean_old_rows` (:66),
  `_transient_clean_rows_older_than` (:74), `transient_model_methods()` (the
  `@api.autovacuum` registration the transient models list in their
  `ModelDef::methods()`)
- models_cached.rs: `CachedSpec` + `set_cached_spec`/`cached_spec` (the
  stand-in for the `_cached_data_domain` / `_cached_data_fields`
  class-attribute inheritance), `CLEAR_CACHE_NAME`, `use_cached_data` (:34),
  `_cached_data` (:49), `_fetch_field` (:75, the fallback structure),
  `exists` (:89, the fallback structure — the fast path needs the ormcache
  dispatcher), `get_all` (:99), `cached_model_methods()` (the ormcache
  'stable' registration, `@api.model @api.private` get_all)
- registry.rs (appended only): the fields `models_meta`,
  `field_triggers_cache`, `field_trigger_trees`, `field_inverses_cache`,
  `field_computed_cache`, `is_modifying_relations`, `ordinary_tables`,
  `post_init_queue`, `foreign_keys`, `is_install`, `constraint_queue`,
  `reinit_modules`, `force_upgrade_scripts`, `database_translated_fields`,
  `database_company_dependent_fields` (+ the initializer lines in
  `Registry::init` and the `registries()` accessor and the type imports — the
  stub types a concurrent batch had left in the file were flipped to the real
  module paths, as their own comment asked)

## Not ported (todo!() in code)
- Lead integration pass (2026-12-22): `models_cached.rs::exists` no longer `todo!()`s — it peeks `OrmCache::of_method(recs, "_cached_data").get_value(..)`; `_fetch_field` and `get_all` now call `self._cached_data()` through the dispatcher, so the `@api.ormcache(cache='stable')` wrapper serves warm calls (the direct `_cached_data` computation was re-run on every call before).
- `add_manual_models` — `ir.model._instanciate_attrs` (unit base-ir-model)
  (model_classes.py:586); the custom-model cleanup around it is complete
- `_add_manual_fields` — `ir.model.fields._get_manual_field_data` +
  `_instanciate_attrs` (unit base-ir-model-fields) (model_classes.py:614)
- `init_db_bookkeeping` — `odoo_modules::db::has_unaccent/has_trigram/
  has_bytewise_collation` (unit modules-db) (registry.py:353)
- `check_foreign_keys` — `ir.model.constraint._reflect_constraint` (unit
  base-ir-model) (registry.py:1046)
- `Registry::new_registry` — `odoo_modules::db::is_initialized` (unit
  modules-db) (registry.py:190), `Manifest.for_addon` (unit modules-graph)
  (registry.py:205), `loading.MAX_REMOVED_MODULES` (unit modules-loading)
  (registry.py:226), `loading.reset_modules_state` (unit modules-loading)
  (registry.py:252)
- `_fetch_field` fast path — `Records::check_field_access` (unit orm-read) +
  `Field::_insert_cache`/`_get_cache` (units orm-fields-1/2)
  (models_cached.py:77)
- `exists` fast path — the ormcache `get_value` of `_cached_data` (the
  dispatcher wiring of cache.rs, unit orm-core) (models_cached.py:94)

## Dropped (no Rust equivalent needed)
- `discardattr`, `is_model_definition`, `is_model_class` — Python attribute
  machinery; a `ModelDef` is always a definition, a `ModelClass` always a
  registry class
- the `_constraints` / legacy `_sql_constraints` warnings of
  `add_to_registry` (model_classes.py:172-177) — the port's `ModelDef` has no
  such attributes; the supported form is `meta.sql_constraints`
- `SHARED_FIELD_CACHE` / the `_shareable` flag (model_classes.py:34, 435-447)
  — memory optimization over shared Python objects; a `FieldDef` is a plain
  cloned value and every merged field is as cheap as a shared one (the
  `add_field` `shareable` parameter is kept for the call shape)
- `Field.__set_name__`'s `_args__` freeing and `_base_fields__` popping
  (fields.py:428-434) — value semantics
- `safe_checker.add_hook` / `reset_classes_tp_versions_used` /
  `gc.disabling_gc` / `contextvars.Context().run` (registry.py:244, 281, 233,
  239) — CPython optimisations
- `_fields_update_order__` (model_classes.py:346-349, registry.py:399) — the
  update order is computed by `Records::update_cache` in the port
- the `_active_name` explicit declaration and its validation
  (model_classes.py:476-485) — the port resolves it on access
  (`ModelClass::active_name`), as model_class.rs documents
- `Registry._db` / `_db_readonly` connection bookkeeping and the
  `_REPLICA_RETRY_TIME` cooldown (registry.py:318-322, 1177-1189) — the port
  pools connections by name; `Registry::cursor` (first wave) documents the
  deviation
- `registry.loaded_xmlids` etc. `del` bookkeeping (registry.py:271-274) — the
  port empties the collections instead of deleting the attributes

## Deviations from the Python behaviour
- **Pure extensions with several `_inherit` targets extend each of them in
  place** (contract §4: `meta.name == None` extends the models of
  `_inherit`). Python gives the class a `_name` derived from its own name and
  *creates* a new combined model; the port cannot synthesise a Python class
  name, so the def is added to every inherited model's composition. The
  single-target pure extension (the common case) behaves exactly like Python.
- The class flags (`_abstract`, `_transient`, `_auto`, `_log_access`) come
  from the *defining* definition; an extension meta carries them as "unset".
  `_log_access = _auto` (model_classes.py:287) with an explicit `_log_access =
  False` honoured; an explicit `True` is indistinguishable from the default
  in `ModelMeta` and ignored.
- `modules()` / `ModelClass.modules` list the modules in load order computed
  from the definition list (least derived first), `base` included; Python's
  per-class `_original_module`/`_inherit_module` are kept exactly in
  `ModelComposition`.
- The composition-time fields/methods are rebuilt on every composition change
  (`init_model_class_attributes`), like Python's mro-driven attribute
  resolution; the class `Arc` is replaced (`set_model`) rather than mutated in
  place, so a stale clone of a model class (an env snapshot taken before the
  change) does not see the new fields/methods — the known loading-snapshot
  behaviour of the port (see modules-loading).
- `_setup_models`'s incremental branch marks the impacted *models* for a full
  re-setup where Python restores a merged field in place through
  `field._base_fields__` (registry.py:543-556) — the port has no
  `_base_fields__` on fields; same effect, coarser invalidation.
- The deferred fields of `_inherits` exist only after the setup step
  (`_add_inherited_fields`), exactly as Python's `_setup`.
- `resolve_depends` logs the `recursive=True` / `precompute` warnings instead
  of mutating the shared field objects (fields.py:954-962).
- `check_indexes` collapses the `FunctionStatus` tri-state of `has_unaccent`
  to the boolean the first-wave registry carries, and logs every
  index-creation failure (Python catches only `psycopg2.OperationalError`).
- `check_indexes`'s `compute_sql` condition (registry.py:905) uses
  `field.compute.is_some()` — `compute_sql` is not in the port's `FieldDef`.
- `check_null_constraints`'s `compute_sql` branch (registry.py:905) is gated
  on `compute` for the same reason.
- `Registry::new_registry` publishes a placeholder in the registries map
  during the loading (the reentrancy guard of Python's
  `registries[db_name] = registry`) and works on an owned registry; the
  hook cannot replace the loading registry (`&mut Registry`), so the final
  `registry = cls.registries[db_name]` re-read is dropped.
- The `_setup_models` env is built from the transaction of the cursor (the
  snapshot registry of modules-loading); without a transaction the
  hook-calling steps are skipped with a debug log.
- `post_constraint`/`finalize_constraints` hand the constraint closures a
  cursor clone (a `Cursor` is a cheap handle) instead of a reference.
- `CachedModel`'s class attributes (`_cached_data_domain`,
  `_cached_data_fields`) are per-model data registered with `set_cached_spec`
  — the port's stand-in for the class-attribute inheritance; a model without
  a spec behaves like a plain model (`_cached_data_fields = ()`).
- `CachedModel._cached_data` returns the fetched values instead of reading
  them back out of the record cache (`Field._get_cache`, fields units); the
  mapping shape (`{'id': ids, fname: values}`) is the one the consumers need.
- `CachedModel.exists` falls back on the base implementation while the
  ormcache fast path is unwired — same result, one query more.
- `TransientModel._transient_max_count` / `_transient_max_hours` read the
  configuration on every call (Python memoizes per class; the config is
  effectively static at runtime).
- `_transient_clean_rows_older_than` accepts the `search` result as
  `Ret::Records` or ids (the dispatcher's return shape may differ until the
  orm-search unit is integrated).
- The failure log of `Registry::new_registry` is always at ERROR (Python logs
  WARNING while acquiring the locks).

## Dependencies added
- none (the unit crate already had odoo, odoo-tools, indexmap, once_cell,
  tokio; no new crate was needed)

## For the integrator
- **Re-point the four `todo!()` stubs of `registry.rs`** at the
  implementations of this unit (the stubs are kept verbatim):
  - `Registry::new(...)` (registry.rs) → `registry_init::Registry::new_registry`
    (async — make the stub async or block on it);
  - `Registry::load(&mut self, module)` (registry.rs) →
    `registry_init::Registry::load_module(&mut self, module, model_defs)` —
    the module loader passes the `AddonDef.models()` of the module;
  - `Registry::setup_models(&mut self, cr, model_names)` (registry.rs) →
    `registry_setup::Registry::_setup_models` (async);
  - `Registry::descendants(&self, model_names, kinds)` (registry.rs) →
    `model_classes::descendants_of(self, model_names, kinds)`.
- models_recompute.rs (unit orm-records): `Records::_modified` /
  `_modified_triggers` can now be written — the API is
  `Registry::get_trigger_tree(&self, fields: &[FieldDef], select: impl Fn(&FieldDef) -> bool)
  -> OdooResult<TriggerTree>` and `TriggerTree { root: IndexSet<FieldKey>,
  items(), depth_first() }`, plus `Registry::field_inverses() ->
  OdooResult<Arc<Collector<FieldKey, FieldKey>>>` (fields_relational.rs
  already provides the `*_setup_inverses` this fills).
- models_recordset.rs (unit orm-records): the `Registry::field_inverses`
  todo at models.py:6272 (`_invalidate_cache`) closes with
  `registry.field_inverses()?`; the one at fields.py:1960 uses the same
  accessor.
- models_misc.rs (unit orm-records): `Records::ensure_xml_id` (models.py:644)
  closes with `registry_init::_is_an_ordinary_table(recs)` (or
  `registry.is_an_ordinary_table(cr, table)`).
- models_recordset.rs (unit orm-records): the `Registry::field_computed` todo
  of `field_set` (fields.py:2015) closes with `registry.field_computed()?`
  (`FieldComputed = IndexMap<FieldKey, Vec<FieldKey>>`).
- fields_relational.rs / fields_reference.rs (unit orm-fields-2): the
  `registry.field_inverses` todos close with the same accessor.
- modules-loading (odoo-modules): move the `LoadingState` fields onto the
  registry (`registry.reinit_modules()`, `registry.force_upgrade_scripts()`,
  `registry.database_translated_fields()`,
  `registry.database_company_dependent_fields()` — all Mutex-guarded) and drop
  the `state` parameter; fill `registry.init_models(...)`,
  `registry.finalize_constraints(cr)`, `registry.check_null_constraints(cr)`
  (already wired to the real bodies through their stub call sites) and call
  `registry.load_module(module, addon.models())` in `load_module_graph`.
- The loading bookkeeping Python mutates through the shared registry
  (`loaded`, `ready`, `init_modules`, `updated_modules`, `models_to_check`,
  `loaded_xmlids`) is still plain (non-interior-mutable): converting them is
  what lets `loading_environment` hand the *real* registry to the
  environments — the existing first-wave fields need the `Mutex` treatment
  the appended ones already have.
- The ormcache dispatcher (orm-records' `Records::call` todo): wire the
  ormcache-flagged methods to `cache.rs::OrmCache`; `CachedModel.exists`'s
  fast path (models_cached.py:94) needs `OrmCache::get_value` reachable
  through the registered `_cached_data` method.
- An addon model deriving from `CachedModel` registers its spec with
  `models_cached::set_cached_spec(model_name, CachedSpec {..})` and lists
  `models_cached::cached_model_methods()` in its `ModelDef::methods()`; a
  transient model lists `models_transient::transient_model_methods()` and sets
  `ModelMeta::transient()`.
- The generated unit crate lib.rs had the 15 second-wave skeleton modules
  missing (`models.rs::base_model_methods` references them); the `#[path]`
  declarations were added by this unit (same fix as orm-records) — keep or
  regenerate.
