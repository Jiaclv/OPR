# orm-core
- Crate: odoo-orm (`crates/core/odoo-orm`)
- Source: odoo/orm/environments.py, odoo/orm/cache.py, odoo/orm/registry.py (Registry type + signaling), odoo/orm/decorators.py, odoo/orm/models.py (recordset part), odoo/orm/fields.py (base class), odoo/modules/module.py (metadata part); method.rs / records.rs / model_class.rs are Rust-only per docs/ORM_DESIGN.md
- Status: partial (step 1 + step 2 done for my files; remaining todos are call sites into units that have not landed yet)

## Ported
- decorators.rs (step 1): `MethodFlags` with the decorator builders (`model`, `create_multi`, `readonly`, `private`, `onchange`, `constrains`, `ondelete`, `autovacuum`, `depends`, `depends_context`, `ormcache`, `returns`), `attrsetter` (`MethodAttr`/`FlagValue`), `validate_depends`/`validate_ondelete`, `check_constrains`/`check_onchange` (models.py:569-612)
- method.rs (step 1): `BoxedMethod`, `MethodFn`, `Method` (+ builders), `Ret`(+From), `MethodCtx.call_super`, `Params` (Python binding: get/opt/remaining/done), `method!` macro matching the contract signature literally
- model_class.rs (step 1): `ModelClass`, `MethodChain`, `MethodName`, `ModelMeta`, `SqlConstraint`, accessors with the Python default rules
- records.rs (step 1): `Records` type, equality, `IntoIds`/`IntoContext`, operators `+|-|&|-` + concat/union/intersect/difference, browse/sudo/with_env/with_context/new_record, Display; field get/set/recs and the dispatcher were handed to unit orm-records in step 2 (they now call `field_get`/`field_set`/`update_cache` from models_recordset.rs)
- registry.rs: `_REGISTRY_CACHES`, `_CACHES_BY_KEY`, `_unaccent`, the `Registry` type (models mapping, `registry_sequence` as AtomicI64, `registry_caches` behind a Mutex with `(seq, Arc<CacheData>)` LRU data), Mapping accessors, class-level registries LRU + delete/delete_all/drop_idle, `init`; **step 2**: `setup_signaling` (creates the `orm_signaling_*` tables), `get_sequences`, `signal_changes`, `cursor` (replica-then-primary), unaccent helpers
- environments.rs (+ environments/cache.rs, environments/transaction.rs, environments/http.rs): full `Environment`/`Transaction`/`TransactionState`/`TransactionInner`/`TransactionData`; implemented — `new` (transaction reuse by cursor-hooks identity + cache priming), `derived` (Python `__call__`), Mapping accessors, `user`/`company`/`companies`/`website`/`tz`/`tz_of_record`/`lang` (validated against res.lang)/`technical_lang`/`is_admin`/`is_system`/`ref_` (via ir.model.data), `update_env`/`update_context`/`replace_context` (environments/http.rs), `invalidate_all`/`recompute_all`/`flush_all`, the to-compute bookkeeping (`fields_to_compute`/`records_to_compute`/`is_to_compute`/`not_to_compute`/`add_to_compute`/`remove_to_compute`), `cache_key` (company/uid/lang/active_test special cases), the protected map (`is_protected`/`protected`/`protecting` with `odoo_tools::misc::StackMap`), `field_dirty`/`field_depends_context`/field-access memo, `execute_query`/`execute_query_dict` (via `CursorSqlExt`); `Transaction::lookup_env`/`add_env`/`compactify_envs`/`envs`/`default_env`, `check_signaling` (full ready-branch: registry reload + cache invalidation through `_CACHES_BY_KEY`), `prime_registry_caches` (sync half called by `Environment::new`), `will_change_registry`/`reset_registry_change`/`invalidate_ormcache`/`invalidate_access_cache`/`invalidate_field_data`/`clear`/`reset`/`committing`/`rollbacking`/`free_resources`/`save_state`/`merge_state`/`restore_state`/`savepoint`/`flush`, `CursorHooks` impl (flush/save_state/restore_state/merge_state) installed on the cursor; `CacheLayer` (layered LRU, savepoint-aliased parents via `Arc<Mutex<..>>`), `Cache` (contains/get/set+dirty/update/update_raw/remove/get_values/get_fields/get_records/get_missing_ids/invalidate/clear/check — `check` compares cache vs database with `FieldCache` layouts), `FieldCache` (plain/contextual layouts, Python `Field._get_cache_impl`), `Starred`; `clean_context` and `StackMap` now come from `odoo_tools::misc`
- cache.rs (step 2, `odoo/orm/cache.py`): `OrmcacheCounter` (hit/miss/err/gen_time/tx_* + ratio/tx_ratio/tx_calls), the global `_COUNTERS` map keyed (db name, method), `OrmCache` bound to a method from `OrmcacheSpec` — `key` (evaluates the key expressions: `self._name`, `self._uid`, `self.env.su`, `self.env.cr.dbname`, `self.env.lang`, else keyword-then-positional arguments), `lookup` (hit/miss counters, tx-first-lookup bookkeeping in `cr.cache['_ormcache_lookups']`, generate-on-miss, refuses recordsets), `get_value`, `add_value`, `set`, `invalidate`, `clear`, `get_cache_key_counter`, `log_ormcache_stats` (signal/threading machinery dropped — logs directly), `get_cache_size` (JSON-size estimate)
- fields.rs (step 1 base; the per-type convert_to_*/update_db branches belong to orm-fields-1/2): `FieldDef`, `FieldType`, `FieldArgs`, builders, `setup_attrs`, `valid_field_parameter`, `get_depends`, `column_type`
- addon.rs (step 1): `Manifest` (+ normalization), `AddonDef`, `ModelDef`, `RouteDef` placeholder, `ModuleLoader` hook
- lib.rs: only the `prelude` module

## Not ported (todo!() in code)
- environments/transaction.rs: `reset_registry_change` tail — calls `registry._setup_models__` (environments.py:832, unit orm-registry)
- environments.rs: `translate` (`env._`) — needs `odoo.tools.translate` (unit odoo-modules); `tz` context-only, `tz_of_record` for the user.tz half
- environments/http.rs: `bearer_readonly`, `best_lang`, `default_context`, `default_lang`, `get_http_params`, `get_json_data`, `cookies`, `csrf_token`, `validate_csrf`, `make_response`, `make_json_response`, `not_found`, `redirect`, `render`, `reroute` — unit http-core (see Deviations)
- registry.rs: `new`, `descendants`, `load`, `setup_models` — unit orm-registry

## Dropped (no Rust equivalent needed)
- `log_ormcache_stats` signal/threading machinery (SIGUSR1/USR2) — direct logging
- `get_cache_size` object-graph walk — JSON-size estimate
- Python weakref bookkeeping — Rust `Weak<EnvironmentInner>`
- `Transaction.compactify_envs` GC heuristics
- `Transaction.cache` deprecated property
- `Registry` `_db`/`_db_readonly` connection bookkeeping and replica cooldown — connect on demand through the pool
- `reset_cached_properties` (odoo-tools/func.rs drops it) — cached values are explicit fields

## Deviations from the Python behaviour
- `Environment::new` runs only the synchronous half of `_check_signaling` (cache priming); the database half is `Transaction::check_signaling(cr).await`, awaited at the start of a request (the async boundary Python does not have). Documented at the call site.
- `Transaction::committing(body)` / `rollbacking(body)` take the actual `cr.commit()`/`cr.rollback()` as the body closure (Python: context manager with the commit inside the `with`).
- The ormcache registry locks (`Registry._lock`, `registry_cache_lock`) collapse into the `registry_caches` mutex (single-writer signaling).
- `cr._closing` / `cr.postrollback` are approximated with `Cursor::is_closed()` (no closing/postrollback accessors on the port's Cursor).
- `env.tz` is synchronous, context-only; `tz_of_record` covers the `user.tz` fallback (field reads are async).
- `env.lang` validates against res.lang → returns `OdooResult<Option<String>>` and is async.
- `env._field_dirty` returns an owned snapshot (`field_dirty()`), the live map is behind the transaction mutex.
- `Cache` methods that may need the environment's cache key are `async` (they may resolve `env.company`, a field read in the port).
- `env._field_cache_memo` has no equivalent — the cache is looked up in the transaction each time; `_field_access_memo` is `field_access_memo` with `is_field_access_memoized`/`memoize_field_access`.
- `ormcache.determine_key` (unsafe_eval of a lambda built from the method signature) — key expressions are evaluated against a fixed set of `self.*` attributes plus keyword-then-positional call arguments.
- ormcache refuses recordset results with an internal error (Python relies on discipline).
- `FieldCache` keyed by `FieldKey` (model, field) + `CacheKey` (canonical JSON of the cache key tuple).
- Step-1 deviations still apply (Records ordered equality, bool setters, `new_record`/`ref_`/`difference` names, `Params` no multiple-values error, `parent_store: bool`, `FieldType::Image`, `_`/lang signature notes).

## Dependencies added
- none (odoo-tools, chrono-tz, once_cell already present)

## For the integrator
- `u.cmd orm-core check` currently fails with **52 errors, none in my files**: `fields.rs` (orm-fields-1/2) dispatch now references `crate::fields_textual/fields_misc/fields_numeric/fields_selection/fields_temporal/fields_reference`, and `records.rs` (orm-records) calls `Records::update_cache/field_get/field_set` (defined in `models_recordset.rs`) — neither group of modules is in the unit scratch crate's generated `lib.rs`. Adding the `fields_*` and `models_*` modules to `porting/tmp/units/orm-core/src/lib.rs` (generated file) fixes the unit build; the real odoo-orm crate has them but is blocked by a handful of other in-flight errors (listed by `c.cmd check -p odoo-orm`, all in fields_*/models_* files).
- `u.cmd orm-core test` therefore cannot run yet for anyone; my tests (27 across environments.rs/environments/*/cache.rs/registry.rs) are written and the lib part of my files compiles with zero errors/zero warnings. Once the scratch crate includes the missing modules, `u.cmd orm-core test` should run them as-is.
- orm-records calls `env.field_dirty()` — provided as an owned snapshot (`HashMap<FieldKey, OrderedSet<Id>>`); the live map is `transaction().lock().field_dirty`.
- environments.rs now passes `Vec<Value>` of the field name to `_recompute_field` (models.py passes the field object; the port passes its name — coordinate with unit orm-records when porting `models_recompute.rs`).
- `Transaction::check_signaling(cr).await` must be awaited at request start (see Deviations); `Environment::new` only primes the caches.
- The temporary probe harness at `porting/tmp/probe` (not part of the build) was used in step 1; it is stale and can be deleted.
