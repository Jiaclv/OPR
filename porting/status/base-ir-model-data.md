# base-ir-model-data
- Crate: odoo_addon_base (`crates/addons/base`)
- Source: odoo/addons/base/models/ir_model.py L2303-2823 (`IrModelData`);
  ir_config_parameter.py; ir_default.py; decimal_precision.py
- Status: complete (all classes and methods ported; the gaps are the five
  `todo!()`s listed below)

## Ported
- `ir_model_data.rs` (entry): `IrModelData` — the whole class: the fields
  (name, complete_name, model, module, res_id `many2one_reference` +
  `model_field`, noupdate, reference), the `_name_nospaces` Constraint as a
  `ModelMeta.sql_constraint`, `_allow_sudo_commands = False` on the meta, and
  the 20 methods in Python order: `_compute_complete_name`,
  `_compute_reference`, `_compute_display_name` (invalid records fall back on
  `complete_name`, per-model grouping of the valid ones, zip over the browsed
  targets with the try/except fallback), `_xmlid_lookup` (`@api.model` +
  `@api.ormcache('xmlid')`, the SQL kept verbatim, `ValueError` →
  `OdooError::internal`), `_xmlid_to_res_model_res_id` (returns the pair
  arrays `env.ref_` consumes; `(False, False)` when not found),
  `_xmlid_to_res_id`, `check_object_reference` (the search-based access
  check, the AccessError message), `copy_data` (random `%04x` suffix per
  record over `super().copy_data`), `create` (groups-cache invalidation),
  `write` / `unlink` (invalidate the whole ormcache before/after, the
  `res.groups` subset), `_lookup_xmlids` (prefix grouping + the LEFT JOIN
  query over `SQL.identifier(table)`, `split_every(IN_MAX, ...)`),
  `_update_xmlids` (OrderedSet rows, batched upsert, per-row
  `_xmlid_lookup.__cache__.add_value`, create_date != write_date
  invalidation, `_update_cache`), `_build_insert_xmlids_values`,
  `_build_update_xmlids_query` (the full
  `INSERT ... ON CONFLICT (module, name) DO UPDATE ... RETURNING ...` over
  `SQL`/`SqlArg`, the `AND NOT ir_model_data.noupdate` tail on update),
  `_load_xmlid`, `_module_data_uninstall` (the whole deletion order: records
  grouped by model, copied views, constraints, selections, fields, relations,
  models; the `delete(records)` closure as the recursive
  `delete_records` helper — other-module references, `__cloc_exclude__`,
  orphan ir.model.data, the LOG_ACCESS_COLUMNS filter, savepoint + halving
  retry, the final undeletable re-check with the savepoint
  ProgrammingError (SQLSTATE class 42) swallow), `_process_end_unlink_record`,
  `_process_end` (the full loop: loaded_xmlids skip, `_inherits_children`
  children-xid keep, the ir.model.fields
  `_is_field_defined_by_module` branch, other_imd_count, the
  `force_delete` unlink, `_create_all_specific_views`), `toggle_noupdate`.
  Also the shared helpers (`split_xmlid`, `complete_name_of`,
  `invalidate_all_ormcaches` = Python's no-argument
  `transaction.invalidate_ormcache()`, `xmlid_lookup_cache()`,
  `inherits_children` scanning the registry for `_inherits` children) and
  7 tests.
- `ir_model_data/ir_config_parameter.rs`: `IrConfigParameter` — fields
  (key, value), `_key_uniq`, rec_name/order, `_allow_sudo_commands = False`,
  and all 14 methods: `init` (the `_default_parameters` table as a
  `LazyLock<BTreeMap<&str, fn() -> Value>>`: database.secret = uuid4,
  database.uuid = uuid1 with the random-node fallback, database.create_date
  = `fields.Datetime.now`, web.base.url from `config.get('http_port')`,
  the two login-cooldown numbers; force/search/set_str flow),
  `set_bool` / `set_int` / `set_float` / `set_str` (virtual `recs.call("_set")`
  with Python's None/False → None conversions and the int()/float() errors),
  `_set` (create vs write, the old-value comparison, the type zero), the four
  `get_*` (`browse().check_access('read')`, default handling), `_get`
  (`@api.ormcache('key', 'type_', cache='stable')`; flush_model, the SELECT,
  the None / INVALID_VALUE / value states encoded as a tagged triple, the
  conversion warning), `_convert` (str2bool's word lists, int/float/str,
  "Invalid type"), `write` (the DEFAULT_PARAMETERS rename guard),
  `unlink_default_parameters` (`@api.ondelete(at_uninstall=False)`). Plus
  5 tests (conversion table, encode/decode roundtrip, old-value comparison,
  the defaults table shape, uuid shapes).
- `ir_model_data/ir_default.rs`: `IrDefault` — all fields
  (field_id/user_id/company_id many2one with ondelete='cascade' + index,
  condition, json_value), rec_name, `_allow_sudo_commands = False`, and all
  11 methods: `_check_json_format` (constrains; JSONDecodeError vs invalid
  value messages), `_check_accessible_field_id` (forbidden ir.attachment
  fields → AccessError, the su short-circuit, per-record
  `check_access('create')` + `check_field_access(.., 'write')`), `create` /
  `write` / `unlink` (env.invalidate_all(true) before/after, access checks),
  `set` (user/company True → uid/company.id, the model/field lookups, the
  KeyError → "Invalid field" and Exception → "Invalid value" branches, the
  date/datetime `field.to_string` conversion, the integer bounds
  ValidationError, the same-scope search + update-or-create), `_get`,
  `_get_model_defaults` (the JOIN query with the user/company/condition
  clauses, first-wins per field name), `discard_records` (json.dumps of the
  ids, the ttype/relation domain), `discard_values`,
  `_get_field_column_fallbacks` (ARRAY_AGG company ids,
  `with_user(SUPERUSER_ID).with_company(..)` defaults, convert_to_column,
  json.dumps keyed by company id), `_evaluate_condition_with_fallback`
  (parse_field_expr, the new-record filtered_domain evaluation, None on
  ValueError). Plus 4 tests (json roundtrip, the
  `_get_model_defaults` SQL with and without condition, the scope domain
  shape, company-id-of-empty).
- `ir_model_data/decimal_precision.rs`: `DecimalPrecision` — fields
  (name, digits default 2), `_name_uniq`, description, and both methods:
  `precision_get` (`@api.model` + `@api.ormcache('application',
  cache='stable')`, the query kept verbatim, default 2) and
  `_onchange_digits_warning` (the full warning dict, `self._origin.digits`
  through the record origin). Plus 2 tests.
- `defs()` lists the four classes in the task order (IrModelData,
  IrConfigParameter, IrDefault, DecimalPrecision); the three companion
  classes live in `ir_model_data/` declared from the entry file with
  `#[path]` (like web's controllers do).

## Not ported (todo!() in code)
- `_update_xmlids` bookkeeping — ir_model.py:2497
  `self.pool.loaded_xmlids.update(...)`: `Registry::loaded_xmlids` is a plain
  `BTreeSet` behind an `Arc`; model code cannot mutate it. (helper
  `update_loaded_xmlids`)
- `_load_xmlid` bookkeeping — ir_model.py:2541 `loaded_xmlids.add(xml_id)`:
  same reason. (helper `mark_xmlid_loaded`)
- `_process_end` bookkeeping — ir_model.py:2816 `loaded_xmlids.clear()`:
  same reason; it is the last step of the method, everything before it is
  ported. (helper `clear_loaded_xmlids`)
- `_module_data_uninstall` prefetch avoidance — ir_model.py:2590-2607: the
  block that flips `Field.prefetch`/`_shareable` on the registry's fields
  (and calls `reset_cached_properties`, which the port dropped). The port's
  fields are shared plain values, so a model cannot mutate them. (helper
  `disable_prefetch_of_deleted_fields`; everything before and after it is
  ported and unreachable at runtime until this lands, since the todo panics
  first.)
- `_evaluate_condition_with_fallback` fallback lookup — ir_default.py:251
  `field.get_company_dependent_fallback(model)`: the `Field` method does not
  exist in the ORM snapshot yet. (helper `company_dependent_fallback`; the
  rest of the method — convert_to_write, `new`, filtered_domain, the
  ValueError → None — is ported around it.)

## Declarations with no carrier (not ported, no call site to todo)
- ir_model.py:2330-2331 `_module_name_uniq_index =
  models.UniqueIndex('(module, name)')` and `_model_res_id_index =
  models.Index('(model, res_id)')`: `ModelMeta` has slots for
  `sql_constraints` only, no unique/plain index declarations yet. When the
  ORM grows a slot (e.g. `ModelMeta::unique_index`), add both.

## Dropped (no Rust equivalent needed)
- `@mute_logger('odoo.addons.base.models.ir_config_parameter')` on `init` —
  logging machinery.
- `exc_info=True` on the two `_logger.warning` calls of `delete_records` —
  `log::` macros have no traceback parameter (the messages are kept).
- The `typing` imports, `Type_ = Literal[...]` (the type string is checked at
  runtime exactly like Python), `INVALID_VALUE = object()` (encoded, see
  Deviations).
- Python `_logger` objects → `log::` macros with the Python logger names
  (`odoo.addons.base.models.ir_model`, `...ir_config_parameter`).

## Deviations from the Python behaviour
- `Value` cannot carry recordsets (docs/ORM_DESIGN.md §14), so three
  signatures take ids/names instead: `_update_xmlids` data_list entries carry
  `model` + `res_id` keys where Python carries a `record` key;
  `_process_end_unlink_record(record)` takes `model` + `res_id` (overrides in
  other addons must match); `_lookup_xmlids(xml_ids, model)` takes the model
  name instead of the model class (`model._table` is resolved from the
  registry).
- `_get` of ir.config_parameter returns `(value, id)` where value may be
  `None` or the `INVALID_VALUE` sentinel; the port encodes the pair as the
  tagged triple `["none"|"invalid"|"value", value, id]` (module docs in
  ir_config_parameter.rs). `_set` returns null where Python returned the
  sentinel (it cannot travel as a `Value`); the type zero on None is kept.
- `_get_model_defaults` is registered WITHOUT its
  `@api.ormcache('self.env.uid', 'self.env.company.id', 'model_name',
  'condition')`: the port's ormcache key evaluator does not resolve
  `self.env.company.id`, so registering it would shift the key onto the
  arguments — `default_get` (the ORM's external caller) would fail and a
  wrong key would share entries between companies. The body is faithful;
  internal callers (`_get_field_column_fallbacks`) use
  `get_model_defaults_impl` directly, as Python's cached call would. The
  other ormcache decorators are registered and reachable through the
  dispatcher's cache wrapper.
- `set` (ir.default) puts the model/field lookups before the try body:
  lookup failures produce the "Invalid field ..." ValidationError (Python's
  `except KeyError`), conversion/date/json failures the "Invalid value ..."
  one (Python's `except Exception`). A `KeyError` raised inside
  `convert_to_cache` would report the other message in Python.
- `uuid1` (database.uuid): the port cannot read a MAC address, so it always
  uses Python's `uuid.getnode()` fallback (random 48-bit multicast node id).
- json round-trips go through serde_json (`json.dumps(value,
  ensure_ascii=False)` keeps non-ASCII; `json.loads` errors are the port's
  internal errors, matching JSONDecodeError/ValueError). A raw
  datetime/list value on a non-date field would fail `json.dumps` in Python
  and serializes here — `set` converts date fields first, as Python does.
- The `write` guard of ir.config_parameter joins the illegal keys in
  DEFAULT_PARAMETERS order; Python's set intersection order is arbitrary.
- `by_module` grouping in `_lookup_xmlids` keeps the prefixes in first
  appearance order and the suffixes sorted; Python's `defaultdict(set)` order
  is arbitrary (the query has no ORDER BY either way).
- `unique(records_items)` and the consecutive-model grouping in
  `_module_data_uninstall` preserve first appearance order, like
  `odoo.tools.unique` + `itertools.groupby`.
- Python's `if records._name in 'ir.model'` (a substring test against the
  literal, kept as written) is reproduced as
  `"ir.model".contains(records.model_name())`.
- `_build_update_xmlids_query` returns the `tools.sql.SQL` object's
  `sql_tuple()` — the `(code, params)` pair — through the calling convention
  (a `SQL` object cannot travel as a `Value`); `_update_xmlids` uses the
  Rust helper directly.
- Error kinds: the "External ID not found" ValueError and the conversion
  ValueErrors of `_convert` surface as `OdooError::internal` (the port's
  ValueError); `_xmlid_to_res_model_res_id` catches exactly that variant,
  like Python's `except ValueError`; `check_object_reference` lets it
  propagate.
- `env._("...", args)` messages are the English format strings, without the
  translation call.

## Dependencies added
- none by this unit: `uuid`, `rand`, `log`, `serde_json`, `chrono`,
  `odoo-tools` were already in `crates/addons/base/Cargo.toml` (added by the
  integrator or the scaffold).

## For the integrator
- Give the port a way to mutate `Registry::loaded_xmlids` from model code
  (e.g. a Mutex field or a `Registry::with_loaded_xmlids` hook), then replace
  the three todo helpers `update_loaded_xmlids` / `mark_xmlid_loaded` /
  `clear_loaded_xmlids` (ir_model.py:2497, 2541, 2816) — they are the only
  bookkeeping `ir.model.data` still owes the module loader.
- Port the field-prefetch avoidance of `_module_data_uninstall`
  (ir_model.py:2590-2607) when per-registry field mutation exists (or decide
  the port does not need it), replacing `disable_prefetch_of_deleted_fields`.
- Replace `company_dependent_fallback` with `Field::get_company_dependent_
  fallback` once the ORM provides it (ir_default.py:251); until then
  `_evaluate_condition_with_fallback` panics with the port reason.
- Teach the ormcache key evaluator `self.env.company.id` (orm-core), then
  re-add the decorator on `_get_model_defaults` (see the comment in
  `IrDefault::methods`) and drop the `get_model_defaults_impl` bypass.
- Loader contract (tools/convert.py, modules-loading): `_update_xmlids`
  entries are `{xml_id, model, res_id, noupdate}` (no `record` key),
  `_lookup_xmlids` takes the model NAME, `_process_end_unlink_record` takes
  `{model, res_id}`; overrides of `_process_end_unlink_record` in other
  addons must use the same shape.
- The scratch manifest `porting/tmp/units/base-ir-model-data/Cargo.toml` got
  the generated `[dev-dependencies] tokio` block added by hand (the unit was
  generated before the generator started emitting it; the three lines are
  verbatim from the sibling base-ir-model manifest). A regeneration
  reproduces them.
