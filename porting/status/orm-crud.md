# orm-crud
- Crate: odoo-orm
- Source: odoo/orm/models.py (lines 3660-4087, 4090-4732, 4965-5045, 531-549, 2396-2674)
- Status: complete
## Ported
- models_write.rs: `unlink`, `write`, `_write`, `_write_multi` (inherent methods + `method!` registrations); the constants `LOG_ACCESS_COLUMNS` / `MAGIC_COLUMNS` (models.py:325-326) and `UPDATE_BATCH_SIZE` (models.py:111); the UPDATE/VALUES SQL builder of `_write_multi`
- models_create.rs: `create`, `_prepare_create_values`, `_add_precomputed_values`, `_create` (INSERT with `DEFAULT` cells + cache fills + parent_store), `_compute_field_value`, `_parent_store_create/_update_prepare/_update`, `_clean_properties`, the four properties-definition hooks, `_load_records_write/_create/_load_records`; `INSERT_BATCH_SIZE` (models.py:110)
- models_copy.rs: `copy_data` (blacklist, seen-map, per-field copy rules), `copy`
- models_schema.rs: `_table_sql`, `get_property_definition`, `_parent_store_compute`, `_check_removed_columns`, `_init_column`, `_table_has_rows`, `_auto_init`, `init`, `_check_parent_path`, `_add_sql_constraints`, `_sql_error_to_message`, `_sql_error_to_message_generic`, `get_columns_from_sql_diagnostics` (models.py:6604)
## Not ported (todo!() in code)
Stubs live at the bottom of models_write.rs (`pub(crate)`) and models_create.rs; tests pin each one's panic message:
- `check_access` (models_write.rs) — unit orm-access (models.py:3669/3851/4119/4451)
- `check_field_access` — unit orm-read (models.py:3854/4134)
- `is_modifying_relations` — Registry table, unit orm-registry (models.py:3889)
- `field_computed_of` (Registry::field_computed) — unit orm-registry (models.py:3902/4169/4322/4459)
- `cache_missing_ids` — Field::_cache_missing_ids, units orm-fields-1/2 (models.py:3964)
- `determine_inverse` with a closure inverse — units orm-fields-1/2 (models.py:3969/4220); the *named*-inverse form is implemented (call through the chain)
- `clear_cache_name` / `clear_cache_on_fields` — ModelClass::_clear_cache_name, unit orm-registry / models_cached.py (models.py:3799/3982/4227)
- `check_company_auto` / `check_company` — unit orm-search (models.py:3991/3992/4234)
- `search_records` (base `search`) — unit orm-search (models.py:3718)
- `add_missing_default_values` (Records::_add_missing_default_values) — unit orm-read (models.py:4287)
- `field_inverses_of` (Registry::field_inverses) — unit orm-registry (models.py:4421)
- `Field::convert_to_column_insert` with ir.default fallbacks (company-dependent columns) — needs `env['ir.default']._get_model_defaults` (models.py:4372, fields.py:1143)
- `Properties.create` — unit orm-fields-2 (models.py:4440)
- `existing_module_names` (base `search`) — unit orm-search (models.py:4703)
- `filtered_access_read` (Records::_filtered_access) — unit orm-access (models.py:5018)
- `translated_copy_value` (Records::_get_stored_translations + normalize/translated) — unit orm-read (models.py:5020)
- `unlink` ondelete-module check: cannot determine a method's defining module — unit orm-registry/model_classes (models.py:3678)
- `_add_sql_constraints` — ModelClass::_table_objects, unit orm-registry (models.py:2603)
- `table_object` lookup for `_sql_error_to_message` — ModelClass::_table_objects, unit orm-registry (models.py:2612)
- `_table_sql` traversal — ModelClass `_depends` metadata does not exist in the port yet (models.py:536-549); the early-return identifier form is implemented
## Dropped (no Rust equivalent needed)
- `update` (models.py:5829-5833) — already ported AND registered by models_recordset.rs (unit orm-records owns those lines); a second registration would duplicate a base method (models.rs's test forbids duplicates)
- `_sql_error_to_message` translation calls (`env._`) — the port ships English messages (contract: translations are data)
- RestrViolation detection in `_sql_error_to_message_generic` — the port's `SqlErrorKind` has no variant for SQLSTATE 23001 (maps to `Other`); only ForeignKeyViolation (23P01/23503 family) is matched
- `format_list` translation nuances — plain quoted, comma-joined list
## Deviations from the Python behaviour
- `create`'s `__precomputed__` set carries field *names* (Python keeps Field objects)
- `_add_missing_default_values`-related: `cr.now()` is read once per `_prepare_create_values` call instead of per vals (the cursor caches the transaction timestamp; same value)
- `copy_data`'s seen map: Python mutates a `defaultdict(set)` stored in the context in place; the port's contexts are immutable, so the updated map is threaded to recursive calls with `with_context('__copy_data_seen': ...)` — same semantics for the recursion, not shared with unrelated copy_data calls
- `copy_data` drops records already seen as `None` (as Python); `copy` flattens them before `create` (they cannot occur inside one recordset: ids are unique)
- `field.copy` is a bool in the port; Python's callable `copy=` has no equivalent (fields.rs carries no callable copy)
- `_init_column` / `_table_has_rows` log the 20.0 deprecation warning (Python warns through `tools.func.deprecated`)
- `RANDOM_SERIAL` (odoo/modules/db.py:46) is re-declared in models_schema.rs reading the same env vars (ODOO_RUNBOT / ODOO_TEST) — odoo-modules sits above odoo-orm and can never be a dependency
- `get_property_definition` passes the model *name* where Python passes the recordset to `_lookup_xmlids`; `_update_xmlids` / `_load_records` imd entries carry the record *id* under `record` (a recordset cannot travel in a `Value`, contract 13)
- `_validate_properties_definition` receives the field *name* (a FieldDef cannot travel in a `Value`)
- `_write_multi` INSERT/UPDATE rows carry the `DEFAULT` keyword as inline SQL text (Python's `psycopg2.extensions.AsIs` parameter), producing the same statement text
- registered `_parent_store_update_prepare` returns record ids (Python returns a recordset)
## Dependencies added
- none (odoo, odoo-tools, indexmap, serde_json, log already in crates/core/odoo-orm/Cargo.toml)
## For the integrator
- Replace the `todo!()` stubs listed under "Not ported": `check_access`/`check_field_access`/`add_missing_default_values`/`filtered_access_read`/`translated_copy_value` (orm-access/orm-read), `search_records`/`check_company*` (orm-search), `is_modifying_relations`/`field_computed_of`/`field_inverses_of`/`clear_cache_name(s)`/`_table_objects` lookups (orm-registry), `cache_missing_ids`/`Properties.create`/closure `determine_inverse` (orm-fields-1/2). All stub bodies are single `todo!(...)` lines; the call flow around them is complete.
- ModelClass needs `_table_objects` (TableObject map), `_depends` (per-model depends declarations), `_clear_cache_name`/`_clear_cache_on_fields` and per-method defining modules for the unlink ondelete filter — owned by orm-registry/model_classes; `_table_sql` and `_add_sql_constraints`/`_sql_error_to_message` complete once they exist.
- The generated unit crate `porting/tmp/units/orm-crud/src/lib.rs` was patched (like orm-records and orm-registry before): it now declares the sibling skeleton modules models_read/models_defaults/models_display_name/models_translations/models_fields_access/models_search/models_read_group/models_company/models_access/models_onchange/models_import_export (models.rs::base_model_methods references them) and model_classes/registry_setup/registry_init (registry.rs imports them). A regeneration of the unit crates must keep those declarations or the same errors come back.
- Verification (final state of the unit crate, siblings integrated enough): `u.cmd orm-crud check` clean for the four files of this unit; `u.cmd orm-crud test` = 477 passed, 0 failed, 6 ignored (all six `#[ignore]` belong to other units: environments, models_company, models_defaults, models_import_export, models_read_group, models_search - "needs PostgreSQL"/first-wave todos).
