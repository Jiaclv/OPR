# account-mdl-account_bank_statement_line
- Crate: odoo-addon-account (`crates/addons/account`)
- Source: addons/account/models/account_bank_statement_line.py (whole file, L1-899)
- Status: complete

## Ported
- `models/account_bank_statement_line.rs`: the `AccountBankStatementLine` `ModelDef`
  (meta `_name`/`_description`/`_order`/`_inherits`/`_check_company_auto`, all 27 fields in
  Python order, all 28 methods registered with their decorators) plus the `AccountMove`
  `_inherit` extension adding `statement_line_ids`, the shared dynamic-call helpers
  (`ids_of_value`, `rec_ids_value_of`, `ids_list_value_of`, `m2o_id_value`, `origin_id_of`,
  `ret_records`, `ret_value`, `MAXINT`) and the unit tests.
- `models/account_bank_statement_line/computes.rs`: `_compute_amount_currency`,
  `_compute_currency_id`, `_compute_running_balance` (the raw SQL kept verbatim, the
  `extra_clause` `SQL` spliced through `SQL::format` + `execute_sql`),
  `_compute_internal_index` (`date%Y%m%d` + `MAXINT-sequence`:0>10 + `_origin.id`:0>10),
  `_compute_is_reconciled`, `_compute_sanitized_account_number`,
  `_compute_sql_sanitized_account_number`, `_search_account_number`,
  `_check_amounts_currencies`; tests for `_search_account_number` and the SQL term.
- `models/account_bank_statement_line/crud.rs`: `default_get`, `new`, `create` (`@api.model_create_multi`,
  journal-from-statement, foreign-currency reset, `move_type='entry'`, `counterpart_account_id`
  pop, `{'name': False, **vals}` super create, move write under `env.protecting`,
  `account.move.line` create, add/remove_to_compute of `name`/`narration`, `action_post`
  unless `from_statement_view`, `with_env` return), `write` (`skip_readonly_check` +
  `_synchronize_to_moves(set(vals.keys()))`), `unlink`, `formatted_read_group`
  (`__extra_domain + domain` + `running_balance or 0.0`), `action_undo_reconciliation`,
  `_check_allow_unlink`; tests for the vals-list shapes and the inlined
  `_get_protected_vals` logic.
- `models/account_bank_statement_line/helpers.rs`: `currency_convert` / `currency_round` /
  `currency_is_zero` dynamic-call shorthands, `sum_of`, `_find_or_create_bank_account`,
  `_get_default_amls_matching_domain` (incl. the `Domain.OR` prefix form),
  `_get_default_journal`, `_get_default_statement`, `_get_statement_line_residual_amounts`,
  `_get_accounting_amounts_and_currencies`,
  `_prepare_counterpart_amounts_using_st_line_rate`, `_prepare_move_line_default_vals`,
  `_seek_for_lines` (typed `*_impl` bodies + registered wrappers; tuple returns carry
  currency ids).
- `models/account_bank_statement_line/sync.rs`: `_synchronize_from_moves`,
  `_synchronize_to_moves` (the `(1, id, vals)` / `(0, 0, vals)` / `(2, id)` commands built
  as `Value::Tuple`s, `journal_currency` as `Option<Records>` standing for Python's
  `False`).

## Not ported (todo!() in code)
- (none — every symbol of the Python file has a ported body)

## Dropped (no Rust equivalent needed)
- `from xmlrpc.client import MAXINT` — ported as the `MAXINT` constant.
- Python `_order = "internal_index desc"`, `_inherits`, `_check_company_auto` — carried by
  `ModelMeta` (order / inherits / check_company_auto).

## Deviations from the Python behaviour
- `create`: `account.move._get_protected_vals(vals, st_line)` is called dynamically in
  Python; its result (pairs of *field objects* + recordsets) cannot travel through a
  dynamic call, so its registry logic (`inverse or (compute and not readonly)` →
  `pool.field_computed`) is inlined as `protected_vals()` at the call site, feeding
  `Environment::protecting`. Same computation, same `tax_totals` skip.
- `_synchronize_from_moves` / `_synchronize_to_moves` call
  `account.move._cleanup_write_orm_values(move, vals)` dynamically; the cleaned dict comes
  back as a `Value` (the ported method must return it that way — see For the integrator).
- Methods whose Python result contains recordsets inside a tuple/dict
  (`_get_statement_line_residual_amounts` — floats only, unaffected;
  `_get_accounting_amounts_and_currencies`, `_seek_for_lines`) return the currencies as
  ids in their dynamic-call form (`False`/`None` when empty), per the RPC convention;
  the typed `*_impl` functions keep the recordset shapes for the callers inside this unit.
- `_compute_sql_sanitized_account_number(table)` takes the table (alias) *name* as a
  string and returns the SQL code as a `Value` (Python takes a `SQL`-like table object
  and returns a `SQL` object; neither travels through `Ret`).
- `_check_allow_unlink`'s `filtered(...)` predicate and `unlink`'s
  `company_id.restrictive_audit_trail` check read the fields one record at a time
  (`filtered`), as the port has no sync multi-record field read.
- `formatted_read_group` raises an internal "keyError" error when a group dict lacks
  `__extra_domain` (Python would raise `KeyError` the same way).
- The `journal_id`/`company_id` fields are declared as stored related fields
  (`related("move_id.journal_id")` etc.); Python additionally tags them `inherited=True`,
  which `FieldDef` has no slot for.

## Dependencies added
- (none — everything used is already in the crate/unit manifest: odoo, odoo-tools, chrono)

## For the integrator
- `FieldDef` has no `inherited` parameter (`fields.py:283`) and no `compute_sql` parameter:
  if the ORM adds them, tag `journal_id`/`company_id` with `inherited` and wire
  `_compute_sql_sanitized_account_number` into `sanitized_account_number`'s `compute_sql`.
- `ModelMeta` has no slot for class-level `models.Index` objects: the three indexes of the
  Python class (`_unreconciled_idx = models.Index("(journal_id, company_id, internal_index)
  WHERE is_reconciled IS NOT TRUE")`, `_orphan_idx = models.Index("(journal_id, company_id,
  internal_index) WHERE statement_id IS NULL")`, `_main_idx = models.Index("(journal_id,
  company_id, internal_index)")`, L159-161) are not registered anywhere yet.
- `create` inlines `account.move._get_protected_vals` (see Deviations); if the account_move
  unit later exposes it through a dynamic call, replace the inline with the call.
- `_cleanup_write_orm_values` (account.move unit) is invoked dynamically with
  `(move_ids, vals_dict)` and must return the cleaned vals dict as `Ret::Value`.
- `formatted_read_group` calls `super()` (the `web` addon's `Base.formatted_read_group`,
  unit web-base-1/2); the group dicts must carry `__extra_domain` and `running_balance` is
  added per group when the context key `show_running_balance_latest` is truthy.
- The placeholder header of this unit previously mentioned `account_cash_rounding.py` and
  `account_code_mapping.py`; the task and the generated unit crate
  (`porting/tmp/units/account-mdl-account_bank_statement_line/src/lib.rs`) cover only
  `account_bank_statement_line.py`, so those two files are not ported here.
## Integration pass (account-integration, 2026-12-23)
- The three class-level `models.Index` attributes (account_bank_statement_line.py
  :159-161) are registered on the meta (`ModelMeta::index`, names without the
  leading underscore).
- `sanitized_account_number` now carries `.compute_sql("_compute_sql_sanitized_account_number")`
  (the registered method of this unit; account_bank_statement_line.py:325).
- Still missing: a `FieldDef::inherited` slot (fields.py:283) for
  `journal_id`/`company_id` (ORM gap, unchanged).
