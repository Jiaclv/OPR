# base-partner-merge
- Crate: odoo_addon_base (`crates/addons/base`)
- Source: `addons/base/wizard/base_partner_merge.py` (all 820 lines)
- Status: complete

## Ported
- `partner_merge.rs` (entry): the two model definitions — `BasePartnerMergeLine`
  (`base.partner.merge.line`, `_order = 'min_id asc'`, fields `wizard_id` / `min_id` /
  `aggr_ids`) and `BasePartnerMergeAutomaticWizard` (`base.partner.merge.automatic.wizard`,
  all 14 fields: the five `group_by_*` booleans, `state` selection with default `'option'`,
  `number_group`, `current_line_id`, `line_ids`, `partner_ids` many2many with
  `context={'active_test': False}`, `dst_partner_id`, `exclude_contact`,
  `exclude_journal_item`, `maximum_group`) and the registration of all 26 methods;
  shared helpers — `command_set` / `command_link` (the `Command.set`/`Command.link`
  triples of `orm/commands.py`), `sql_eq_str` (Python's always-false `SQL.__eq__` against
  a non-SQL value), `ret_value` / `ret_records` / `ret_object` / `ret_bool`, `ids_value` /
  `id_value`.
- `partner_merge/update.rs`: `_get_fk_on` (the `pg_constraint` query, lines 79-101),
  `_has_check_or_unique_constraint` (103-116), `_update_foreign_keys_generic` (119-205 —
  the `SELECT FROM %s WHERE %s IN %s LIMIT 1` probe, the unique-key
  `UPDATE ... NOT EXISTS` form, the plain UPDATE, the savepoint + `except psycopg2.Error`
  → DELETE branch, the `_clear_cache_name`/`_clear_cache_on_fields` ormcache
  invalidation), `_update_reference_fields_generic` (208-341 — the nested
  `update_records` on ir.attachment / mail.followers / mail.activity / mail.message /
  ir.model.data, the additional_update_records loop, the `ir.model.fields` reference
  fields loop, the company-dependent many2one SQL rewrites, the `ir_default` fallback
  rewrite, the company-dependent fields of the merged records), `_update_foreign_keys`
  (344-349), `_update_reference_fields` (352-358); helpers `sql_format_named` (the
  `%(name)s` → `%s` composition for named SQL arguments, mirroring
  `named_to_positional_printf`) and `fk_on_relations` (the parsed `_get_fk_on` result).
- `partner_merge/merge.rs`: `_get_summable_fields` (360-363), `_merge_values` (366-412),
  `_update_values` (415-435), `_merge_bank_accounts` (438-456), `_merge` (458-519 — the
  ≤2 / >3 guards, the child/parent `child_of` check, the >1 user check, the equal-email
  check, the dst selection, the user company sync, bank accounts, the three update
  steps, `add_to_compute('res.partner.partner_share')`, the log, the source unlink),
  `_log_merge_operation` (521-522); helpers `value_add` / `sum_values` (Python `+=` /
  `sum()` on numbers).
- `partner_merge/query.rs`: `_generate_query` (529-566) + the pure body
  `generate_query(fields, maximum_group)`, `_compute_selected_groupby` (569-584),
  `_partner_use_in` (587-595), `_get_ordered_partner` (598-605 — the
  `(not active, create_date or epoch)` sort key with `reverse=True` through
  `Records::sorted_by`), `_compute_models` (607-614).
- `partner_merge/actions.rs`: `default_get` (40-50, via `cx.call_super`),
  `action_skip` (620-624), `_action_next_screen` (626-659), `_process_query` (661-694),
  `action_start_manual_process` (696-708), `action_start_automatic_process`
  (710-732), `parent_migration_process_cb` (734-787), `action_update_all_process`
  (789-798), `action_merge` (800-819); helpers `literal_eval` (`ast.literal_eval` of the
  stringified `aggr_ids` through `odoo_tools::safe_eval::expr_eval`) and
  `act_window_action` (the `ir.actions.act_window` dict, used by the three buttons that
  return the shorter shape).
- `partner_merge/tests.rs`: 21 database-free tests — the rendered SQL of
  `_generate_query` (email / no-limit / several fields, including the assertion that no
  `lower()` / `replace(...)` is applied, which is what the Python source builds), the
  always-false `sql_eq_str`, `_compute_selected_groupby` (one criterion, several in
  `_fields` order, the `UserError` without criteria), `_compute_models` (with and
  without `account.move.line` in the registry), `_get_ordered_partner` (distinct dates,
  the equal-create_date situation of `test_merge_partner_archived`, the falsy
  create_date → epoch fallback), the `literal_eval` round trip of `aggr_ids`, the
  command triples, `sql_format_named` (identifiers + values, repeated placeholders,
  missing name), and `default_get` (the active_ids branch through a chain with a fake
  super: `state` → 'selection', `partner_ids` → `[Command.set(ids)]`,
  `dst_partner_id` → the last ordered partner).

## Not ported (todo!() in code)
- none — every symbol of the Python file is ported.

## Dropped (no Rust equivalent needed)
- nothing from the Python file; note however that
  `addons/base/tests/test_wizard_base_partner_merge.py` is a `TransactionCase` suite
  (every case creates partners / bank accounts in PostgreSQL), so none of its cases
  could be ported database-free — its expectations are covered by the `_get_ordered_partner`
  ordering tests above and left to a future DB-backed test unit.

## Deviations from the Python behaviour
- Recordset parameters cross the dynamic-call boundary as **ids** (`Records` cannot
  travel inside a `Value`, contract §13): the registered `_merge`, `_merge_bank_accounts`,
  `_update_foreign_keys`(+`_generic`), `_update_reference_fields`(+`_generic`),
  `_update_values`, `_merge_values`, `_log_merge_operation` take id lists / an id and
  browse them inside (`dst_partner` additionally treats `0`/`False` as "none", which is
  Python's falsy-recordset test).
- `_generate_query` returns the **rendered SQL text** (`mogrify`) instead of the `SQL`
  object, and `_process_query` takes that text back: a `SQL` object cannot cross a
  `Value`. `parent_migration_process_cb` renders its own query the same way.
- `_merge_values` keys `values_by_company` by company **id** (string keys) instead of
  the company recordsets; `_update_values` browses `res.company` by that id.
- `_generate_query`'s comparisons `SQL.identifier(field) in ['email', 'name']` /
  `in ['vat']` are **always False in the Python source** (`SQL.__eq__` returns `False`
  for non-SQL values), so no `lower()` / space-removal is applied there; the port
  reproduces this through `sql_eq_str` (verified with the Python semantics) instead of
  "fixing" it. The `IS NOT NULL` criteria loop compares plain strings and works as
  written.
- `_update_reference_fields_generic` passes the **last** source record to the
  `additional_update_records` calls, because the Python source reuses the leftover
  `record` loop variable of the previous loop; reproduced (an empty `src_records` with
  a non-empty `additional_update_records` raises the `UnboundLocalError` equivalent).
- The `_clear_cache_name` / `_clear_cache_on_fields` class attributes map onto
  `odoo_orm::models_cached::{cached_spec, CachedSpec::clear_cache_on_fields,
  CLEAR_CACHE_NAME}` (the port's stand-in for the `CachedModel` class attributes).
- `except psycopg2.Error` becomes `Err(OdooError::Sql(_))` after the
  `odoo_tools::misc::mute_logger(&["odoo.sql_db"])` + `cr.in_savepoint(...)` block
  (which rolls back on any error, like `cr.savepoint()`); non-SQL errors propagate.
- `_update_values` logs the parent **id** in the "Skip recursive partner hierarchies"
  line where Python logs the recordset repr; `_update_foreign_keys_generic` /
  `_update_reference_fields_generic` / `_update_values` / `_log_merge_operation` /
  `_process_query` log the same `%s` / `%r` payloads through `Value` display.
- `write_serializer(item)` is the identity on values: the port's relational field reads
  already yield ids (contract §6), which is what the serializer extracts in Python.
- `_merge_values`' `values[column] += ...` and the `sum(...)` of company-dependent
  summable fields go through `value_add` / `sum_values` (Python `+` on numbers: int
  stays int, mixing float gives float, anything else raises).

## Dependencies added
- none — `odoo-tools` (`sql`, `misc::mute_logger`, `safe_eval::expr_eval`), `chrono`,
  `odoo::sql_db::mogrify` and `log` are all already available to the crate.

## For the integrator
- Every method is registered on `base.partner.merge.automatic.wizard`, so the addon
  overrides plug into the chains by name: `account` overrides `_get_summable_fields` and
  `_update_reference_fields`, `mail` overrides `_log_merge_operation` and
  `_action_next_screen`, `website` / `website_slides` / `loyalty` override
  `_update_foreign_keys`, `account_reports` overrides `_merge`. The wizard's own methods
  call each other through `recs.call(...)` for exactly that reason.
- The registered `_generate_query` / `_process_query` exchange the **rendered SQL
  string** (see Deviations); if a future unit overrides either, keep that convention.
- `_merge_values`' `values_by_company` is keyed by company id — align any override
  (`data_cleaning` reads `["values"]` only, which is unaffected).
- The submodules carry explicit `#[path]` attributes (`partner_merge/update.rs`, …): the
  unit crate includes `partner_merge.rs` through a `#[path]` on the aggregator, which
  makes implicit submodule resolution look next to the *including* file. With the
  explicit paths the real crate (`src/models.rs` doing a plain
  `pub mod partner_merge;`) resolves the same files.
- The tests run on `Cursor::null` / `Environment::new(Cursor::null(...))` fixtures (no
  PostgreSQL); the cache-only records rely on the same fixture pattern as
  `res_partner/tests.rs`.
