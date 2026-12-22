# base-ir-misc
- Crate: `crates/addons/base` (odoo_addon_base) — file `src/models/ir_misc.rs` + submodules under `src/models/ir_misc/`
- Source: `addons/base/models/ir_sequence.py`, `ir_exports.py`, `ir_filters.py`, `ir_ui_menu.py`, `ir_demo.py`, `ir_demo_failure.py`, `ir_logging.py`, `ir_autovacuum.py`
- Status: complete (one `todo!()`, listed below)

## Ported
- `ir_misc.rs`: entry — the 8 `#[path]` submodule declarations and the aggregated `defs()` (11 classes, in the Python file order).
- `ir_misc/ir_sequence.rs`: module helpers `_create_sequence`, `_drop_sequences`, `_alter_sequence`, `_select_nextval`, `_update_nogap`, `_predict_nextval`; `IrSequence` (fields + `_get_number_next_actual`, `_set_number_next_actual`, `_get_current_sequence`, `_onchange_prefix_suffix_ascii`, `create`, `unlink`, `write`, `_next_do`, `_get_prefix_suffix`, `get_next_char`, `_create_date_range_seq`, `_next`, `next_by_id`, `next_by_code`, `_default_company_id`); `IrSequenceDate_Range` (`_get_number_next_actual`, `_set_number_next_actual`, `default_get`, `_next`, `_alter_sequence`, `create`, `unlink`, `write`). The ORM-free core of the interpolation (`interpolation_dict`, `interpolate`, `interpolate_prefix_suffix`, `padded_number`, `date_range_bounds`) is factored into pure functions with 6 tests (expected values from `base/tests/test_ir_sequence.py` and Python `strftime`).
- `ir_misc/ir_exports.rs`: `IrExports` (`_get_property_fields`, `_get_fields_info`, `_graft_subfields` — the recursion is boxed) and `IrExportsLine` (fields only).
- `ir_misc/ir_filters.rs`: `IrFilters` (`_check_sort` constrains, `_sanitize_shared_context`, `_list_all_models`, `copy_data`, `create`, `write`, `_get_eval_domain`, `_get_action_domain`, `get_filters`, `create_filter`) + the two CHECK constraints; the `models.Index` declaration is dropped (see below).
- `ir_misc/ir_ui_menu.rs`: `IrUiMenu` (`_compute_complete_name`, `_get_full_name`, `_read_image`, `_visible_menu_ids`, `_filter_visible_menus`, `_compute_display_name`, `create`, `write`, `_compute_web_icon_data`, `unlink`, `copy`, `get_user_roots`, `_load_menus_blacklist`, `load_menus_root`, `load_menus`, `_get_menuitems_xmlids`); `_parent_store` and `_allow_sudo_commands = False` on the meta.
- `ir_misc/ir_demo.rs`: `IrDemo` (transient; `install_demo` is a `todo!()`).
- `ir_misc/ir_demo_failure.rs`: `IrDemo_Failure`, `IrDemo_FailureWizard` (`_compute_failures_count`, `done` — dynamic `ir.module.module.next()` call).
- `ir_misc/ir_logging.rs`: `IrLogging` (the manually declared `create_uid`/`create_date`/`write_uid`/`write_date` Integer/Datetime fields) + `init` dropping the legacy `ir_logging_write_uid_fkey`.
- `ir_misc/ir_autovacuum.rs`: `is_autovacuum` helper (over `MethodFlags::autovacuum`) and `IrAutovacuum` (`_run_vacuum_cleaner` scanning the registry for `@api.autovacuum` methods, `_gc_orm_signaling` over `registry::_CACHES_BY_KEY`).

## Not ported (todo!() in code)
- `IrDemo.install_demo` — `ir_demo.py:12` uses `ir_module.assert_log_admin_access` (unit base-ir-module) and `modules.loading.force_demo` (unit modules-loading). Signature and docstring kept.

## Dropped (no Rust equivalent needed)
- `_get_filters_index = models.Index('(model_id, action_id, embedded_action_id, embedded_parent_res_id)')` (ir_filters.py:31) — `ModelMeta` carries no table-index declaration in the port; the constraints of the same file ARE ported (`SqlConstraint`).
- `_allow_sudo_commands` on `ir.demo` / `ir.demo_failure` / `ir.demo_failure.wizard` / `ir.autovacuum` — the Python classes do not set it; only the models that set `_allow_sudo_commands = False` carry `.allow_sudo_commands(false)` (ir.sequence, ir.sequence.date_range, ir.ui.menu, ir.logging).

## Deviations from the Python behaviour
- `_select_nextval` returns the single `nextval` column as a number (Python passes the `fetchone()` tuple into the printf format).
- `_predict_nextval`: the `cr._cnx.server_version < 100000` fallback query is not ported — PostgreSQL 10+ is required by Odoo 20 and the port's `Cursor` does not expose the server version.
- `_get_property_fields` (ir_exports): Python ends with `target_model.search_fetch(domain_definition, ...)`; the port's `search_fetch` takes a legacy domain `Value` that cannot carry the `('id', 'in', subselect-SQL)` leaf, so the search runs through `_search` + `Query::get_result_ids` + `browse(ids)`; the `definition_record_field` / `display_name` values are fetched by the reads that follow (same access checks, no batch prefetch).
- Reference fields read as `"model,id"` strings (the documented `fields_reference.rs` deviation): `ir.ui.menu.action` navigation (`action._name` / `action.id`) goes through `reference_parse`.
- `_read_image`: Python catches `FileNotFoundError` only; the port's `file_open` reports missing files as an internal error starting with `File not found`, which is the case mapped to `False`.
- `load_menus` / `_get_menuitems_xmlids`: Python dicts keyed by int menu ids; the port uses a `HashMap<i64, _>` internally and the registered `_get_menuitems_xmlids` / `load_menus` return `Object`s with the ids as (JSON) string keys.
- `_run_vacuum_cleaner`: `_logger.exception` becomes `log::error!` with the error message (no traceback).
- `ir.sequence.write` reads `vals` once and passes it unchanged to `super()`; the Python dict semantics (`.get` with default, `in`, truthiness) are mirrored with `Value` operations.
- `_onchange_prefix_suffix_ascii` / validation messages: the English text of the Python `_()` calls, formatted directly.

## Dependencies added
- None (all crates used — `odoo`, `odoo-tools`, `odoo-orm`, `odoo-http`, `serde_json`, `chrono`, `regex`, `base64`, `rand`, `log` — are already in the unit crate's dependency table).

## For the integrator
- `IrDemo.install_demo` is a `todo!()`: replace the body with the admin-access check from `ir_module.assert_log_admin_access` (unit base-ir-module) and `modules.loading.force_demo(env)` (unit modules-loading), then return `{'type': 'ir.actions.act_url', 'target': 'self', 'url': '/odoo'}`.
- `_visible_menu_ids` registers the ormcache keys verbatim (`"frozenset(self.env.user._get_group_ids())"`, `"debug"`). `OrmCache::evaluate` (odoo-orm `cache.rs`) treats unknown expressions as call arguments, so until the evaluator supports that expression, dispatched calls to `ir.ui.menu._visible_menu_ids` fail with "no corresponding argument". Either extend `OrmCache::evaluate` (Python builds the key from `self.env.user._get_group_ids()`) or temporarily drop the `.ormcache(...)` flag on that method.
- The `models.Index` declaration of `ir.filters` needs a table-object/index slot on `ModelMeta` if the schema machinery is to create it.
- Dynamic model calls resolve at runtime once the sibling units are integrated: `res.users._get_group_ids` / `._is_regular` / `.context_get` (unit base-res-users), `ir.model.data._xmlid_to_res_id` (unit base-ir-model-data), `ir.cron._commit_progress` / `._rollback_progress` (unit base-ir-cron), `ir.module.module.next` (unit base-ir-module); `search_fetch`/`_search`/`_as_query`/`_order_to_sql`/`has_access`/`check_access`/`fields_get` are typed calls into the committed ORM (a18d038c).
- `web/controllers/export.py:367` calls `ir.exports._get_property_fields(fields, model, domain=domain)` (unit web-ctl-binary) — the `domain` parameter is implemented, including the `('id', 'in', subselect)` branch.


## Integration pass (base-integration)
Integration pass: `_visible_menu_ids` keeps its ormcache registration (the committed ORM evaluator resolves its key); no code change needed.
