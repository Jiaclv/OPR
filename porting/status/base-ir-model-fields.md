# base-ir-model-fields
- Crate: odoo_addon_base
- Source: addons/base/models/ir_model.py lines 579-1648 (`IrModelFields`), 1736-2084 (`IrModelFieldsSelection`); constants FIELD_TYPES/FIELD_INDEX_TYPES (570-576)
- Status: partial (all symbols ported; runtime-completing stubs remain, see below)
## Ported
- ir_model_fields.rs (entry): `IrModelFields` + `IrModelFieldsSelection` structs, their `ModelDef` impls (meta with `_order`/`_rec_name`/`_allow_sudo_commands(false)`/`_sql_constraints` from the `models.Constraint` declarations, all 44 + 4 fields, all 47 + 11 method registrations with their decorator flags), `FIELD_TYPES` / `FIELD_INDEX_TYPES` (written as their import-time results), `defs()`
- ir_model_fields/checks.rs: `_compute_relation_field_id`, `_compute_related_field_id`, `_compute_selection`, `_inverse_selection`, `_compute_copied`, `_get_allowed_index_types`, `_compute_allowed_index_types`, `_onchange_index`, `_check_index`, `_in_modules`, `_check_domain`, `_check_name`, `_related_field`, `_check_related`, `_onchange_related`, `_onchange_relation`, `_check_relation`, `_check_depends`, `_onchange_compute`, `_check_relation_table`, `_check_relation_field`, `_check_currency_field`, `_custom_many2many_names`, `_onchange_ttype`, `_onchange_relation_table`, `_check_on_delete_required_m2o`
- ir_model_fields/crud.rs: `_get`, `_get_ids` (ormcache 'stable'), `_drop_column`, `_prepare_update`, `unlink`, `create` (create_multi; index/translate normalization, model_id/model consistency, one2many inverse check), `_get_writable_properties`, `write` (column rename with ALTER TABLE/ALTER INDEX SQL, base-field protection)
- ir_model_fields/reflect.rs: `_compute_display_name`, `_reflect_field_params`, `_reflect_fields`, `_is_field_defined_by_module` (reads `models_meta`'s `_original_module`/`_inherit_module` bookkeeping), `_reflect_field_groups` (UNNEST insert/delete SQL), `_all_manual_field_data` (ormcache 'stable'), `_get_manual_field_data`, `_instanciate_attrs`, `_is_manual_name`, `get_field_string`, `get_field_help`, `get_field_selection`, `_get_fields_cached` (ormcache 'stable' with `model_name` + `self.env.lang` keys)
- ir_model_fields/selection.rs: `_get_selection`, `_get_selection_data`, `_reflect_selections`, `_update_selection`, `_existing_selection_data`, `create`, `write` (UPDATE ... SET value SQL with identifiers), `_unlink_if_manual` (ondelete(false)), `unlink`, `_process_ondelete` (set null / set default / set <value> / cascade, company-dependent envs via with_company, savepoint-wrapped `safe_write`), `_get_records` (jsonb `->>` variant included)
- Tests (15, no database): `_custom_many2many_names`, `field_searchable`, `translate_to_column`, `_reflect_field_params` (many2one/manual char), `_instanciate_attrs` (char + many2one), `_is_manual_name`, `unique_values`/`unique_strings`, `field_display`, `_get` falsy short-circuit, `defs()` (names, order, rec_name, constraints, `_allow_sudo_commands`), field-order tables — fixtures built with `Registry::init` + `Environment::detached`, async ones polled with a local noop-waker `block_on` (the unit crate has no tokio dev-dependency)
## Not ported (todo!() in code)
Stubs are single-`todo!()` helper functions at the bottom of each file; the call flow around them is complete:
- `pop_field` (ir_model.py:1014, 1090) — needs `&mut Registry`, the Arc-shared registry has no mutation handoff yet (unit orm-registry) — crud.rs `pop_field_stub`
- `env._field_dirty.pop(field)` (ir_model.py:1088) — Transaction-internal map, no public API (unit orm-core) — crud.rs `field_dirty_pop_stub`
- `registry._setup_models__` (ir_model.py:1112, 1308, 1914, 1955, 1982) and `registry.init_models` (1158, 1213, 1313) + `registry._discard_fields` (1134) — same `&mut Registry` question (unit orm-registry) — crud.rs `setup_models_stub` / `setup_models_with_names_stub` / `setup_models_and_init_models_stub` / `discard_fields_stub` / `init_models_stub`; selection.rs `setup_models_stub`
- module-level helpers `select_en` / `upsert_en` / `mark_modified` via `pool.post_init` / `field_xmlid` (inlined) / `selection_xmlid` / `query_insert` / `query_update` / `make_compute` (ir_model.py:1394, 1401, 1404, 1810, 1811, 1831, 1868, 1874, 1582) — defined in lines 54-203 owned by unit base-ir-model — reflect.rs `select_en_stub` / `upsert_en_stub` / `post_init_mark_modified_stub` / `make_compute_stub`; selection.rs `upsert_en_stub` / `post_init_mark_modified_stub` / `selection_xmlid_stub` / `query_insert_stub` / `query_update_stub`
- `Field._selection_modules` (ir_model.py:1829; orm/fields_selection.py:183) — unit orm-fields-1 — selection.rs `selection_modules_stub`
- `Field.convert_to_column_insert` (ir_model.py:2007) — unit orm-fields-1 — selection.rs `convert_to_column_insert_bypass_stub`
## Dropped (no Rust equivalent needed)
- `callable(ondelete)` policies of `_process_ondelete` — the port's Selection `ondelete` parameter carries `{value: string}` only; callable policies are not representable
- the ValidationError on non-str selection labels in `_reflect_selections` — `SelectionSpec::Static` cannot hold non-str values/labels
- Python `literal_eval` of `_inverse_selection` — the port evaluates with `expr_eval` (odoo_tools::safe_eval), which accepts the same literals
## Deviations from the Python behaviour
- `_reflect_field_params(field, model_id)` as an RPC method receives `field` as its Python string form `"model.field"` (a `FieldDef` cannot travel in a `Value`, contract §14); the impl helper takes `&FieldDef` and is what `_reflect_fields` calls
- `_instanciate_attrs` returns `(attrs, Option<MethodSpec>)` — Python's returned dict carries the compute *function* under `'compute'`; a function cannot travel in a `Value`, so the spec is returned side by side
- `_reflect_fields` duplicate-label warning logs the model's defining modules instead of `field._module` (the port's FieldDef carries no defining module)
- `_related_field`'s searchable check covers `store`/`search` only — the Python `_description_searchable` also counts `compute_sql`, which the port's FieldDef does not model
- `_update_selection` iterates the new selection keys first, then the current ones (Python iterates an unordered set union); result is order-independent
- `_drop_column` collects only resolved relation-table names (Python may add a falsy name to the drop set, which would crash the DROP later)
- `write` uses an empty table name when the renamed field's model is absent from the registry (Python would raise AttributeError on `obj._table`)
- `get_field_string`/`get_field_help`/`get_field_selection`/`_get_fields_cached` call the local implementation directly instead of dispatching `self._get_fields_cached` through the MRO (avoids the ormcache dispatcher path in-unit); every cross-model call stays dynamic (`recs.model(..).call(..)`)
- `_is_field_defined_by_module` derives `field._modules` by scanning the composition's `defs` for a definition of that module introducing a field of that name
## Dependencies added
- none (odoo, odoo-tools, odoo-orm only)
## For the integrator
- Replace the stubs listed above; all are single `todo!()` lines in functions named `*_stub` at the bottom of crud.rs / reflect.rs / selection.rs
- `select_en` / `upsert_en` / `mark_modified` / `field_xmlid` / `selection_xmlid` / `query_insert` / `query_update` / `make_compute` are module-level functions of ir_model.py lines 54-203 owned by unit base-ir-model — once that unit lands them somewhere reachable, point the stubs at them (they are also called by `Registry::init_models` → `_reflect_fields` / `_reflect_selections`)
- `_get_ids`, `_all_manual_field_data`, `_get_fields_cached` are ormcache'd ('stable'); the dispatcher's ormcache wrapper must be live before other units' calls to them work (the ORM's models_write.rs already calls `env.model("ir.model.fields").call("_get_ids", ...)`)
- pop_field / _setup_models__ / init_models / _discard_fields mutate the registry; the port holds it behind `Arc<Registry>` while these take `&mut Registry` — same handoff question the transaction's `reset_registry_change` already carries (unit orm-registry)
- `env._field_dirty.pop(field)` needs a Transaction/Environment API (unit orm-core); `Field._selection_modules` and `Field.convert_to_column_insert` need porting (unit orm-fields-1)
- Verification: `u.cmd base-ir-model-fields check` clean (0 errors, 0 warnings); `u.cmd base-ir-model-fields test` = 15 passed, 0 failed, 0 ignored


## Integration pass (base-integration)
Integration pass: `get_field_string` / `get_field_help` / `get_field_selection` dispatch `_get_fields_cached` through `Records::call` (the ormcache resolves `env.lang`).
