# orm-access
- Crate: odoo-orm (files `src/models_access.rs`, `src/models_onchange.rs`,
  `src/models_import_export.rs`)
- Source: `orm/models.py` — module-level 118-159 (fix_import_export_id_paths,
  to_record_ids), 199-225 (get_public_method), 711-1297 (_export_rows,
  export_data, load, _extract_records, _convert_records), 3445-3658
  (check_access, has_access, _filtered_access, __check_access_fill_cache,
  _check_access, _access_domain, _make_access_error_message), 6494-6532
  (_has_onchange, _apply_onchange_methods, onchange, _get_placeholder_filename)
  and 6593-6627 (itemgetter_tuple, get_columns_from_sql_diagnostics — helpers
  the unit's functions call; the module-level functions of Python lines
  6593-6627 have no other unit)
- Status: partial — every symbol is ported with its control flow; the bodies
  stop at the base-addon (`ir.access`, `ir.fields.converter`, `res.users`) and
  other-unit call sites listed below.

## Ported
- models_access.rs: `get_public_method` (module-level; the canonical port of
  the RPC-layer check — signature identical to the local copy in
  `odoo-service/src/model.rs`), the read-access cache helpers
  (`access_context` = environments.py:210 + ir_access.py:308, `access_cache` /
  `set_access_cache` over `TransactionData.access_read`), `check_access`,
  `has_access` (su bypass, the read-cache path with
  `__check_access_fill_cache`, the model-access path with the async
  `'access'`-operator rewrite via `optimize_access_conditions`, the
  filtered_domain path compared by id sets), `_filtered_access` (both the
  read-cache and the domain paths, with the new-id handling),
  `__check_access_fill_cache` (ids-to-check selection, the MissingError
  branch attributed to `Records::exists`), `_check_access` (deprecated),
  `_access_domain` (operation assert against the reproduced `IN_SELECTION`
  table, the `_inherits` parent restrictions), `_make_access_error_message`;
  registered with `check_access` private, `_access_domain`
  `model + ormcache('default', ["operation", "self.env._access_context"])`.
- models_onchange.rs: `_has_onchange` (the `_onchange_methods` arm; the
  dependent-fields arm is a todo), `_apply_onchange_methods` (excluded
  methods, falsy results skipped, `value` assignments through `set` skipping
  `id` and unknown keys, the `warnings` set of `(title, message, type)`
  triples kept as a de-duplicated array, `KeyError` on a missing `'warnings'`
  key), `onchange` (NotImplementedError → internal error), and
  `_get_placeholder_filename` (False).
- models_import_export.rs: `fix_import_export_id_paths` (the two regex
  substitutions), `to_record_ids` (+ the recordset arm as
  `Records::to_record_ids`), `itemgetter_tuple`,
  `get_columns_from_sql_diagnostics`, `_export_rows` (the per-cursor
  properties cache, `fetch_fields`, `fill_properties_cache`, the
  column-by-column walk with `.id` / `id` tuples, translations
  (`check_translations` / `lang` context), `convert_to_export`, the
  import-compatible reference and many2many branches (subfield discovery of
  id/name/display_name, xid / display_name joins), the recursive sub-exports
  with first-line merging, the toplevel xid pass with `__ensure_xml_id`),
  `export_data` (the is_admin / `has_group('base.group_allow_export')` check,
  path fixing, `{'datas': rows}`), `load` (mode/current_module/noupdate
  context, `_import_current_module`, the outer savepoint, the o2m
  creatable-models walk, the `flush` closure as `load_flush` — batch
  `_load_records` in a savepoint, the InternalError / UserError / other
  error handling, the record-by-record retry with the outer-savepoint
  rollbacks, the 10-errors guard, the global message re-insertion —, the
  `import_skip_records` filter, the xid/module qualification, the final
  flush + rollback-on-error + `nextrow` computation), `_extract_records`
  (o2m / non-o2m index splits, `only_o2m_values` via `itemgetter_tuple`, the
  invalid-field-name ValueError, the properties-definition walk (todo at
  `get_property_definition`), the relational sub-record recursion with the
  `[None]` display_name placeholder — the port keys it `""` —, the record
  spans and `{'rows': {from, to}}` extras, the limit),
  `_convert_records` (field names + translated names via the dynamic
  `ir.model.fields.get_field_string` call; the converter is a todo);
  registered with `load` / `_convert_records` `@api.model`.

## Not ported (todo!() in code)
- `_access_domain` — models.py:3632: `IrAccess._get_all_access` /
  `_eval_context` and `res.users._get_group_ids` (base addon ir.access /
  res.users; the AccessInfo records carry `Domain` objects that cannot travel
  through a dynamic call). The `_inherits` parent restrictions before the
  lookup are ported.
- `_make_access_error_message` — models.py:3657/3658:
  `IrAccess._make_model_access_error` / `_make_record_access_error` (base
  addon ir.access; they return exception objects).
- `__check_access_fill_cache` — models.py:3561: `Records::exists` (unit
  orm-search), reached only on a MissingError.
- `has_access` / `check_access` / `_filtered_access` beyond the above —
  nothing else; the remaining control flow is real.
- `_has_onchange` — models.py:6500: `Registry::get_dependent_fields` and
  `Field::base_field` (unit orm-registry).
- `_apply_onchange_methods` — nothing; the `set` of a value needs
  `Registry::field_computed` (todo of units orm-fields-1/2 / orm-registry
  inside models_recordset.rs) at run time.
- `_export_rows` — models.py:781/782: `Records::fetch` (unit orm-read; the
  whole toplevel prefetch — so toplevel exports stop there), models.py:734:
  `Records::read` in `fill_properties_cache` (unit orm-read).
- `load` — models.py:1020/1038: `_load_records` is called dynamically
  (`recs.call("_load_records", ...)`, unit orm-crud); models.py:1048:
  `Records::_sql_error_to_message` (unit orm-crud, takes the exception
  object).
- `_extract_records` — models.py:1167: `Records::get_property_definition`
  (unit orm-crud); the property definitions / columns and the property value
  assembly stay empty until then.
- `_convert_records` — models.py:1256: `IrFieldsConverter.for_model` (base
  addon ir.fields.converter; it returns a callable). The xid / dbid handling
  before it needs `Records::search` (unit orm-search) — models.py:1287.
- `export_data` — nothing in itself; `env.is_admin()` calls
  `res.users._is_admin` dynamically (environments.rs, orm-core) and the
  `has_group` fallback is a dynamic call.

## Dropped (no Rust equivalent needed)
- `get_public_method`: the classmethod/staticmethod detection
  (`method == getattr(model, name, None)`) — the port's calling convention
  has no classmethod/staticmethod distinction (the same drop as the local
  copy in odoo-service). The `assert isinstance(model, BaseModel)` — the type
  system.
- `@typing.final` on `check_access` / `has_access` / `_filtered_access`,
  `@deprecated` on `_check_access` — decorators without run-time effect here.
- `psycopg2.Warning` arm of the per-record retry in `load` — the port has no
  SQL-warning error kind.
- The `import_flush` / `import_cache=LRU(10000)` context smuggling of `load`
  — a callable and an LRU cannot travel in a `Value` (contract §6); the
  extract/convert calls run on the context-adjusted recordset directly. The
  consumers (ir.fields.converter, `_load_records`) will need their own
  channel when they land.

## Deviations from the Python behaviour
- The access cache (`env._access_cache`) is copied out of the transaction and
  written back whole (`access_cache` / `set_access_cache`); Python mutates the
  shared dict in place.
- `origin is not self` is computed as "some id is not truthy" (Python's
  `_origin` returns `self` exactly then); `recordset ==` in `has_access`
  compares the id *sets* through `Records::py_cmp` (the port's `PartialEq` is
  stricter than Python's).
- `__check_access_fill_cache` chains only the recordset's own ids (the port
  keeps no separate prefetch sequence on recordsets — same deviation as
  models_recordset.rs); a missing access-cache entry counts as `False` where
  Python's `access.__getitem__` would raise KeyError.
- `_check_access` returns `Option<(Records, Domain)>` instead of Python's
  `(records, function)`: the port cannot return a callable; the caller builds
  the error with `make_access_error_message(operation, &domain)`. The
  registered form serializes `null` / `[forbidden_ids, domain]`; the
  registered `_access_domain` returns the domain's legacy list form (Python's
  Domain is a list subclass); the registered `_make_access_error_message`
  *raises* the error (the callers all do `raise`).
- `Domain.map_conditions` is async for `optimize_dynamic`, so the
  `'access'`-operator rewrite of `has_access` is a hand-written async
  traversal with the same shape (`optimize_access_conditions`).
- `fetch_fields` groups the field paths properly: Python's
  `dict(groupby(...))` keeps only the keys (the group iterators are exhausted
  once `dict` consumed the outer generator — verified on CPython), so
  Python's recursion below the first level prefetches nothing. Grouping
  properly only prefetches more; results are unchanged.
- The properties export cache is keyed `model.field` with
  `{"type", "comodel", "by_id"}` objects (Python keys it by the field object
  with `[property_type, {record_id: value}]` entries); the cached recordsets
  of the many2one/many2many properties are stored as ids and browsed at use
  (contract §6). The port browses them in the main loop where Python uses the
  cached recordsets directly.
- `isinstance(value, BaseModel)` of `_export_rows` is answered structurally:
  the relational fields and the Reference fields are the recordset-valued
  ones (the port keeps ids / `"model,id"` strings in the record format,
  contract §6); a falsy Reference exports `''` (Python would export
  `"{model},{id}"` of the empty recordset).
- `'.id'` on a new record exports `"False"` (Python's `str(record.id)` with
  `record.id == False`); `'id'` exports the `(model, False)` tuple the same
  way.
- The export `current` line is kept locally and written back to the record's
  line index (Python mutates the shared list); same order of lines.
- `_extract_records` / `_convert_records` collect Python's generators
  eagerly into lists; the `log` callbacks are `&mut (dyn FnMut(Object) +
  Send)`; the `[None]` display_name placeholder key is the empty string;
  `to_record_ids` refuses non-id values where Python would iterate them
  (a string would give its characters); `Records::to_record_ids` (the
  recordset arm) yields the origin database ids only.
- The registered `_extract_records` / `_convert_records` cannot take the log
  callback / savepoint object: they use a no-op log, and
  `_convert_records` opens a savepoint on the cursor. The registered `load`
  receives `fields` as the raw strings and re-runs
  `fix_import_export_id_paths` on them.
- `get_field_string` (models.py:1254) is called dynamically with the model
  name; a non-dict result is an internal error.
- `IN_SELECTION` / `CRUD_SELECTION` are reproduced as constants from the base
  addon's ir_access.py (they are plain data; the assert on `operation` runs
  before any base-addon model is needed), and `_get_access_context`
  (ir_access.py:308, one yield of the allowed company ids) is reproduced
  inline as the access-cache key.

## Dependencies added
- none (regex, once_cell, indexmap are already in the crate's list).

## For the integrator
- `odoo-service/src/model.rs` carries a local copy of `get_public_method`;
  replace it with `odoo_orm::models_access::get_public_method` (same
  signature: `(&Records, &str) -> OdooResult<Arc<Method>>`).
- Replace the todo call sites listed above when their units land:
  orm-search (`Records::exists`, `Records::search` in `_convert_records`),
  orm-read (`Records::read`, `Records::fetch` in `_export_rows`), orm-crud
  (`Records::get_property_definition`, `Records::_sql_error_to_message`,
  the dynamic `_load_records` calls already run through `Records::call`),
  orm-registry (`Registry::get_dependent_fields`, `Field::base_field`),
  base addons (`ir.access` `_get_all_access` / `_eval_context` /
  `_make_model_access_error` / `_make_record_access_error`, `res.users`
  `_get_group_ids`, `ir.fields.converter.for_model` — the last needs a
  channel for the savepoint and the log callback that `for_model` consumes).
- The `import_flush` / `import_cache` context keys of Python's `load` are not
  smuggled through the context; when the converter / `_load_records`
  integration needs them, give them a Rust-side channel instead of a
  context-placed callable.
- The unit crate `porting/tmp/units/orm-access/src/lib.rs` was extended with
  the skeleton modules `models.rs::base_model_methods()` references and the
  orm-registry modules `registry.rs` declares (same fix as the orm-records,
  orm-crud and orm-registry units applied to their generated lib.rs); the
  integrator regenerates the unit crates anyway.

## Verification (unit phase)
- `u.cmd orm-access check`: **passes — zero errors, zero warnings** for the
  whole scratch crate (2 output lines, `Finished dev profile`).
- `u.cmd orm-access test models_access::` — **8 passed, 0 failed**;
  `u.cmd orm-access test models_onchange::` — **13 passed, 0 failed**;
  `u.cmd orm-access test models_import_export::` — **17 passed, 0 failed,
  1 ignored** (`test_convert_records_needs_the_converter`, needs PostgreSQL
  for the savepoint and the base-addon `ir.fields.converter`).
- `u.cmd orm-access test` (whole crate): 475 passed, 9 failed, 6 ignored —
  the 9 failures are all in orm-registry's still-in-flight files
  (`model_classes.rs` / `registry_setup.rs`, their worker was mid-iteration
  at delivery); **none in models_access.rs / models_onchange.rs /
  models_import_export.rs**.
