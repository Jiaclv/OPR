# orm-integration-c
- Crate: odoo-orm (integration pass C — the access/onchange/import-export,
  registry* and recordset-side files)
- Source: odoo/orm/models.py, odoo/orm/registry.py, odoo/orm/model_classes.py,
  odoo/orm/models_cached.py (via the port files below)
- Status: partial — every todo in this pass's files whose waiter has landed is
  wired; the rest are documented gaps (base addons, odoo-modules, the ormcache
  dispatcher, two `Field._update_inverse` implementations)

## Ported
Call sites wired (file → what is now called):

- registry.rs:285 `Registry::new` → `Registry::new_registry`
  (registry_init.rs, unit orm-registry) — Python drives the async loading from
  the synchronous `Registry.new`, so the port blocks on it through
  `block_on_registry` (the same bridge as odoo-modules' `block_on_loading`).
- registry.rs:449 `Registry::descendants` →
  `model_classes::descendants_of` (unit orm-registry).
- registry.rs:458 `Registry::load` → the model definitions now come from the
  port's `MODULE_TO_MODELS` map (the `models.MetaModel._module_to_models__`
  stand-in, registry.py:435 / models.py:232) and are handed to
  `Registry::load_module` (registry_setup.rs). The map is filled by the new
  public `register_module_models(module, defs)` (read back with
  `module_model_defs`), which the addon-import layer must call — see For the
  integrator.
- registry.rs:467 `Registry::setup_models` →
  `Registry::_setup_models` (registry_setup.rs, async) blocked through
  `block_on_registry` (odoo-modules' loading calls the sync signature).
- models_access.rs:378 `__check_access_fill_cache` — the MissingError fallback
  now runs `records.exists()` (unit orm-search) and re-raises only when the
  missing ids intersect the initial ones (models.py:3557-3567), then
  re-filters the existing records.
- models_access.rs:491 `_access_domain` — the `ir.access` block is now
  dynamic model calls (models.py:3632-3647):
  `env.try_model("ir.access")` (the Python `self.env['ir.access']` KeyError
  semantics), `env.user().call("_get_group_ids", …)` (wire shape: list of
  group ids; `False` stands as `false`/`null`), `ir_access.call("_get_all_access", …)`
  (wire shape: `{model_name: [[id, group_id, operation, domain], …]}`, the
  domain either the legacy list of the pre-evaluated `Domain` or the raw
  string, evaluated with `odoo_tools::safe_eval::safe_eval` over
  `_eval_context()`'s returned `Object`), and the
  `Domain::or_all(permissions).and_(Domain::and_all(restrictions))` tail.
- models_access.rs:579 `_make_access_error_message` — dynamic calls
  `ir.access.call("_make_model_access_error", [model_name, operation])` and
  `ir.access.call("_make_record_access_error", [model_name, ids, operation])`
  (Python passes the recordset; the wire carries model name + ids). Both
  return the message string, wrapped in `OdooError::access` — see Deviations.
- models_onchange.rs:33 `_has_onchange` →
  `Registry::get_dependent_fields` (unit orm-registry) over the base field
  key; the `Field.base_field` walk (fields.py:905) is the local
  `base_field_key` helper over the `_inherits` delegation (`FieldDef` cannot
  gain methods from this pass).
- models_recompute.rs `modified` / `_modified` / `_modified_triggers`
  (models.py:6277-6446) — fully ported now: the merged trigger trees
  (`Registry::get_trigger_tree` with the cache-aware `select`), the backwards
  traversal (`Registry::field_inverses`, the many2one_reference walk, the
  search/cache fallback of the `for/else`), the marked/tomark bookkeeping
  (before/after), the recursive-field record-by-record branch, and the
  `_recompute_field` tail → `field_recompute`.
- models_recompute.rs:340 `_recompute_field` → `field_recompute`
  (the port of `Field.recompute`, fields.py:2037, with
  `apply_except_missing` / `ComputeMode::Recursive` / the `expand_ids`+`IN_MAX`
  batching and the AccessError single-record fallback) and
  `field_compute_value` (fields.py:2084: `field_computed` group, the
  remove-before/re-add-after compute bookkeeping, `env.protecting`).
  Both are `pub(crate)` free functions in models_recompute.rs whose bodies
  sit behind `dyn` futures to cut the async type cycle
  (`get` → `recompute` → `_compute_field_value` → `filtered_field` → `get`).
- models_misc.rs:75 `ensure_xml_id` — the ordinary-table check
  (`registry_init::_is_an_ordinary_table`, models.py:644) and the rest of the
  Python body: the `ir_model_data` lookup, the missing-xid creation
  (`__export__` + `table_id_XXXXXXXX`), the bulk insert (a regular multi-row
  INSERT instead of psycopg2's COPY FROM — the port has no COPY, see
  Deviations) and the `ir.model.data.invalidate_model` call.
- models_recordset.rs `field_get` (fields.py:1816-1990) — the full `__get__`:
  `check_field_access(field, "read")` (unit orm-access/fields_access), the
  pending-computation branch → `field_recompute`, the real-record fetch →
  `to_prefetch` + `_fetch_field` (unit orm-read) with the AccessError
  single-record fallback and the MissingError tail, the new-with-origin
  branch (origin reads + `Cache::set`), the compute branch
  (`field_compute_value`, the exists/`_filtered_access` retry ladder — the
  private method is reached by name, cutting the async type cycle — and the
  missing-records null fallback), the delegate-parent branch
  (`new_record` + `field_inverses`) and the default branch
  (`default_get`, unit orm-defaults).
- models_recordset.rs `update_cache` inverse bookkeeping (models.py:5566-5573)
  — the comodel new-id recordset is built from `convert_to_record` and the
  per-inverse call stays a narrow todo (see Not ported).
- models_recordset.rs `field_set` (fields.py:2005-2031) — the new-record
  branch protects `field_computed`'s group (`env.protecting` over
  `field_computed_group`), runs `modified(before=True)` / `field_write` /
  `modified` for relational fields, and the inherited special case assigns
  the new parent records; the real-record branch converts to write values and
  calls `Records::write` (unit orm-write).
- models_recordset.rs `_flush` (models.py:5870) — pops the transaction's
  `field_dirty` per model field, sorts the dirty ids by their dirty-field
  bitmask, and writes the batches through `_write_multi` (unit orm-write)
  with `convert_to_column(validate=false)` standing in for
  `Field.get_column_update` (see Deviations).
- models_recordset.rs `_invalidate_cache` (models.py:6265-6278) — the inverse
  fields come from `Registry::field_inverses` (unit orm-registry), each is
  flushed by name (`flush_model`) and invalidated through `Cache::invalidate`.
- models_recordset.rs `update_cache`'s `Cache::set` keeps a clone of the
  cache value for the `convert_to_record` of the inverse bookkeeping.
- models_cached.rs `_cached_data` (models_cached.py:49) — builds the Python
  mapping shape (`{'id': ids, fname: values}`) from the `search_fetch`
  recordset (unit orm-search) by reading the field cache back
  (`Cache::get`, `CacheMiss` like the missing `field_cache[...]`); the
  previous stub returned the raw dispatcher value (`null` for a
  `Ret::Records`).
- models_cached.rs `_fetch_field` fast path (models_cached.py:75-87) —
  `check_field_access(field, "read")`, `_cached_data()`, the
  `prefetch_langs` re-context of translated fields, the setdefault-shaped
  cache fill (`insert_cache`, the port of `Field._insert_cache`
  fields.py:1789) and the all-records-covered `check_access("read")` early
  return.
- models_import_export.rs `_extract_records` property definitions
  (models.py:1160-1175) → `Records::get_property_definition` (unit orm-crud),
  with the `ValueError("Property … doesn't have any definition …")` guard.
- models_import_export.rs `_load_records` SQL error path (models.py:1045-1054)
  → `Records::_sql_error_to_message` (unit orm-crud) +
  `get_columns_from_sql_diagnostics(check_registry=True)` and the `field`
  key when a single column is identified.
- models_import_export.rs `_export_rows` — `fill_properties_cache`
  (models.py:729-764) now runs `Records::read` and fills the per-property
  cache (`{type, by_id, comodel}`; m2o/m2m values are comodel ids browsed in
  the main line — contract §6; the tags/selection value conversions follow
  the Python), and `fetch_fields` (models.py:766-800) runs
  `with_context(prefetch_langs=True).fetch(translated)` + `fetch(fnames)`
  (unit orm-read) and recurses into relational/property subrecords with
  `path[1:] or ['display_name']`.

## Not ported (todo!() in code)
Kept deliberately, each verified against its status-file list:
- models_import_export.rs:66 `to_record_ids` non-id value — Python iterates
  any iterable (a string would iterate to characters); no Rust equivalent
  that is not invented behaviour (models.py:159).
- models_import_export.rs:927 `IrFieldsConverter.for_model` — the base-addon
  method *returns a callable* consuming a log callback and a savepoint; it
  cannot travel through a dynamic `Ret` (models.py:1256). Needs the
  base-ir-fields-converter unit to provide a Rust-side channel (see
  porting/status/orm-access.md).
- registry_setup.rs:1060 `add_manual_models` — `ir.model._instanciate_attrs`
  (unit base-ir-model) (model_classes.py:586).
- registry_setup.rs:1069 `_add_manual_fields` —
  `ir.model.fields._get_manual_field_data` (unit base-ir-model-fields)
  (model_classes.py:614).
- registry_init.rs:291 `init_db_bookkeeping` —
  `odoo_modules::db::has_unaccent/has_trigram/has_bytewise_collation`
  (unit modules-db) (registry.py:353).
- registry_init.rs:739 `check_foreign_keys` —
  `ir.model.constraint._reflect_constraint` (unit base-ir-model)
  (registry.py:1046).
- registry_init.rs:835 `db_is_initialized` — `odoo_modules::db::is_initialized`
  (unit modules-db) (registry.py:190).
- registry_init.rs:841 `manifest_installable` — `Manifest.for_addon`
  (unit modules-graph) (registry.py:205).
- registry_init.rs:846 `max_removed_modules` — `loading.MAX_REMOVED_MODULES`
  (unit modules-loading) (registry.py:226).
- registry_init.rs:852 `reset_modules_state` — `loading.reset_modules_state`
  (unit modules-loading) (registry.py:252).
- models_cached.rs:213 `exists` fast path — the ormcache `get_value` of
  `_cached_data` (the dispatcher wiring of cache.rs/decorators.rs, unit
  orm-core) (models_cached.py:94); until then the method falls back on the
  base implementation (same result, one query more).
- models_recordset.rs:382 and :659 — `Field._update_inverse` of the inverse
  fields (models.py:5573, fields.py:1970): the surrounding recordsets are
  built (`convert_to_record` + `Registry::field_inverses`), the call itself
  waits for `one2many_update_inverse`/`many2many_update_inverse`/
  `many2one_update_inverse` in fields_relational.rs (unit orm-fields-2; only
  `integer_update_inverse` exists today).

## Dropped (no Rust equivalent needed)
- `Registry.new`'s `cls.registries[db_name]` re-read after the loading — the
  hook cannot replace the loading registry (documented by orm-registry).
- psycopg2's wait-callback dance around the COPY FROM of `ensure_xml_id` —
  no COPY in the port (the rows go through a regular multi-row INSERT).

## Deviations from the Python behaviour
- `Registry::new` / `Registry::setup_models` block on their async bodies
  (`block_on_registry`): on a multi-thread runtime the current handle blocks
  with `block_in_place`; without a runtime a temporary current-thread one
  drives the future. Same bridge as odoo-modules' `block_on_loading`.
- `Registry::load` reads the definitions from the in-crate
  `MODULE_TO_MODELS` map instead of Python's metaclass attribute
  (`models.MetaModel._module_to_models__`); Python accumulates per import,
  the port replaces per `register_module_models` call.
- `_make_access_error_message`: Python returns an `AccessError` object that
  may carry a `context` (the suggested-company hint of
  `_make_record_access_error`); the wire contract carries the message string
  only, wrapped in `OdooError::access`. The base-ir-access unit may extend
  the shape (e.g. `[message, context]`) when the web layer needs it.
- `_access_domain`'s `_get_all_access` wire shape is
  `{model_name: [[id, group_id, operation, domain], …]}` with the group id
  as `false`/`null` when unset — the base-ir-access unit must implement
  `_get_all_access`/`_eval_context`/`res.users._get_group_ids` to it.
- `ensure_xml_id` inserts the missing xml ids with one multi-row INSERT
  instead of psycopg2 `copy_from` (no COPY support in the port); the rows,
  columns and the following `invalidate_model` are the same.
- `_flush` converts the cached value with `convert_to_column(validate=false)`
  instead of `Field.get_column_update` (fields.py:1148): the company-dependent
  context-merging and the context-dependent first-set-value walk of
  `get_column_update` are not reproduced (the plain stored-column case is).
  `FieldDef::get_column_update` belongs to fields.rs (unit orm-fields-1).
- `Field._to_prefetch` (fields.py:1762) is the ids-without-a-cache-value
  subset of the recordset's own ids — the port keeps no prefetch sequence on
  recordsets (documented deviation of `with_prefetch`), so the prefetch-group
  expansion of Python is not reproduced.
- The export properties cache is keyed `"{model}.{fname}"` with
  `{prop: {"type", "by_id", "comodel"}}` entries and stores m2o/m2m values as
  comodel ids (Python stores recordsets in `cache_properties`); the main line
  browses them where Python uses the recordset directly.

## Dependencies added
- none (uses `uuid`, already in the crate's Cargo.toml, for the
  `__export__` xml id suffixes).

## For the integrator
- **Addon import layer** (modules-integration): call
  `odoo_orm::registry::register_module_models(module_name, addon.models())`
  where Python's import machinery fills `MetaModel._module_to_models__`
  (models.py:291) — `Registry::load` (odoo-modules/loading.rs:477) then
  finds the definitions. Registering twice replaces, like a re-import.
- **decorators.rs / cache dispatcher** (unit orm-core): wire the ormcache
  flag to `cache.rs::OrmCache` so registered methods read/write the cache
  (`Records::call` dispatch); `CachedModel.exists`'s fast path
  (models_cached.rs:213, models_cached.py:94) needs
  `OrmCache::get_value` reachable through the registered `_cached_data`
  method (ormcache flag `'stable'`, no keys).
- **fields_relational.rs** (unit orm-fields-2): provide
  `<type>_update_inverse(field, records, value)` for One2many/Many2many and
  Many2one, then close the two narrow todos of models_recordset.rs
  (models.py:5573 and fields.py:1970 — the recordsets to pass are already
  built there).
- **fields.rs** (unit orm-fields-1): a `FieldDef::get_column_update(record)`
  (fields.py:1148) would let `_flush` (models_recordset.rs) drop its
  `convert_to_column` stand-in (company-dependent and context-dependent
  fields).
- **environments.rs** (unit orm-core): the ignored test
  `test_invalidate_all_flush_pops_dirty` can now reach a real `_flush`, but
  without a database the flush fails in `_write_multi` — un-ignore it only
  with a DB-aware fixture (or keep it ignored with an updated reason).
- **base addons**: `ir.access`
  (`_get_all_access`/`_eval_context`/`_make_model_access_error`/
  `_make_record_access_error`, `res.users._get_group_ids` — wire shapes in
  Ported above), `ir.model._instanciate_attrs`,
  `ir.model.fields._get_manual_field_data`,
  `ir.model.constraint._reflect_constraint`,
  `ir.fields.converter.for_model` (needs a Rust-side channel for the
  callable + savepoint + log callback).
- **odoo-modules**: `db.is_initialized`/`has_unaccent`/`has_trigram`/
  `has_bytewise_collation` (modules-db), `Manifest.for_addon`
  (modules-graph), `loading.MAX_REMOVED_MODULES`/`reset_modules_state`
  (modules-loading) — the stub call sites in registry_init.rs document each
  need in place; odoo-orm must not depend on odoo-modules (cycle), so these
  stay hook-shaped.

## Verification
- `c.cmd check -p odoo-orm`: this pass's twelve files compile with zero
  errors and zero new warnings (checked repeatedly while other integration
  passes were mid-flight in their own files).
- `c.cmd test -p odoo-orm --no-fail-fast`: see the final numbers in the pass
  report (baseline before this pass: 484 passed / 0 failed / 6 ignored).
