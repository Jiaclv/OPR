# account-mdl-account_partial_reconcile
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/account_partial_reconcile.py (whole file, 748 lines)
- Status: complete

## Ported
- account_partial_reconcile.rs: the `ModelDef` of `AccountPartialReconcile`
  (`account.partial.reconcile`) — its 13 fields (the reconciliation fields, the
  Json `draft_caba_move_vals`, the stored related currencies, the monetary
  amounts, the computed `company_id`/`max_date`), the registration of all 19
  methods with their decorators (`@api.constrains`, `@api.depends`,
  `@api.model_create_multi`, `@api.model`), `defs()`, the shared helpers of the
  dynamic calls (`ret_value`, `into_recs`, `rec_ids_value_of`, `ids_of_value`,
  `ids_list_value_of`, `m2o_id_value`, `command_triple`, `val_f64`) and the
  insertion-ordered `OrderedIdMap<V>` standing for the Python dicts keyed by
  record ids.
- account_partial_reconcile/computes.rs: `_check_required_computed_currencies`,
  `_compute_max_date`, `_compute_company_id`, plus the `max_date_of` helper
  (Python `max()` over the two move-line dates, shared with the cash-basis
  move-date computation).
- account_partial_reconcile/crud.rs: `unlink` (payment detach map, CABA/exchange
  moves reversal, `super().unlink()`, full-reconcile unlink, matching-number
  refresh, payment reset), `create`, `_get_to_update_payments` (including the
  group-payment branch), `_update_matching_number` (the graph-numbering loop
  extracted as `matchings_number_graph`, and `execute_values_pages` rendering
  the `VALUES` pages of the UPDATE).
- account_partial_reconcile/cash_basis.rs: `_collect_tax_cash_basis_values`
  (typed impl + registered face), the four `_prepare_cash_basis_*` value
  builders, the four `_get_cash_basis_*_grouping_key*` helpers,
  `_get_draft_caba_move_vals` (JSON dump), `_set_draft_caba_move_vals`.
- account_partial_reconcile/create_moves.rs (submodule of `cash_basis`,
  split by topic to keep the files short): `_create_tax_cash_basis_moves` —
  line balance computation, grouping through the Python-equality `GroupedLines`
  map, counterpart items, `account.move.create` + `_post(soft=False)`,
  the reconciliation plan and the `exchange_account_per_move` remap.
- 18 `#[test]`/`#[tokio::test]`s: the field/method/def registrations, the
  `max()` semantics, the graph numbering (chain/merge/independent graphs), the
  `execute_values` page rendering against the null cursor's `last_query`,
  `_update_matching_number` end to end on a null cursor, the counterpart vals
  transforms, the four grouping-key helpers, the base-line vals assembly and
  the draft-CABA JSON dump/store (fixtures on `Registry::init` +
  `Cursor::null`, stubs for the other units' methods).

## Not ported (todo!() in code)
- (none — every Python symbol of the file is implemented; the calls to other
  units' models go through `recs.call(..)`, as the task convention requires)

## Dropped (no Rust equivalent needed)
- `from psycopg2 import sql` / `sql.SQL(...)`: the UPDATE template is a plain
  Rust string with the same text (no placeholders beyond the one `%s`).
- Python's in-place mutation of the `exchange_account_per_move` dict aliased
  in the context (account_partial_reconcile.py:707 + 723): the port's
  `Environment` context is shared and read-only, so the remap
  `exchange_account_per_move[moves[move_index]] = exchange_account_per_move.get(lines.move_id)`
  only reaches a local map. The read-back that consumed it
  (account_move_line.py:3416/3443, expenses flow) will not see the cash-basis
  remaps until a channel exists — see "For the integrator".

## Deviations from the Python behaviour
- `cr.execute_values(...)` does not exist in the port's `Cursor`: the
  `(number, ids)` rows are rendered with `odoo::sql_db::render_literal` (the
  psycopg2 literal renderer) into pages of 1000 rows, one statement per page —
  the same statements psycopg2's `execute_values` sends.
- The internal channel between `_collect_tax_cash_basis_values` and
  `_create_tax_cash_basis_moves` uses typed Rust structs
  (`MoveCashBasisValues`/`PartialCashBasisValues`) instead of the Python dicts,
  because recordsets cannot travel in a `Value` (ORM_DESIGN §14). The
  registered method face returns ids in place of the recordsets and string
  move-id keys, as JSON serialization would. The dict returned by
  `account.move._collect_tax_cash_basis_values()` is consumed under the same
  contract: its `move`/`to_process_lines`/`currency` record entries travel as
  ids and are browsed back (`MoveCashBasisValues::parse`).
- `number2lines`/`line2number` keep the Python dict insertion order
  (`OrderedIdMap`); `group_payments`, `amount_residual_per_tax_line` and
  `exchange_account_per_move` become `HashMap`s (their order is never
  observed).
- The grouping-key maps (`partial_lines_to_create`) do a linear lookup with
  Python equality (`Value` is not `Hash`), preserving dict order and
  dict-equality semantics (`GroupedLines`).
- `json.dumps` → `serde_json::to_string`: no spaces after `:`/`,` in the
  `draft_caba_move_vals` JSON text (the field is Json; parsing is identical).
- `max()` between a bool and a date raises `TypeError` in Python; the port
  raises the equivalent internal error (`max_date_of`). Bool-vs-bool still
  compares like Python (`max(False, False)` is `False`).
- `pending_cash_basis_lines` (account_partial_reconcile.py:558/671) is
  appended to but never read in Python; kept as `_pending_cash_basis_lines`
  for the correspondence.

## Dependencies added
- (none)

## For the integrator
- Dynamic calls this unit makes into other units (nothing to rewrite unless a
  signature differs): `account.move.line._all_reconciled_lines` /
  `matched_debit_ids` / `matched_credit_ids`
  (units account-mdl-account_move_line_2/_3), `account.move._collect_tax_cash_basis_values`
  / `is_invoice(include_receipts=…)` / `_affect_tax_report` /
  `_get_violated_lock_dates` / `_unlink_or_reverse` / `_post(soft=…)` /
  `_get_user_fiscal_lock_date` (unit account-mdl-account_move_5 and others),
  `account.full.reconcile.unlink` override dispatch,
  `res.currency.compare_amounts` / `is_zero` / `round` /
  `_get_conversion_rate` (unit account-mdl-res_currency),
  `account.payment` fields, `account.tax.flatten_taxes_hierarchy` /
  `get_tax_tags`, `account.move.line._reconcile_plan(plan)` (a list of
  recordsets passed as id lists), `account.move.create` on the model.
- Reconcile the shape of the dict returned by
  `account.move._collect_tax_cash_basis_values` with
  `MoveCashBasisValues::parse` (ids for `move` / `to_process_lines` lines /
  `currency`, scalars `total_balance`, `total_amount_currency`,
  `is_fully_paid`).
- Decide how the `exchange_account_per_move` context channel survives the port
  (see Dropped): the cash-basis creation no longer publishes the
  caba-move→exchange-account mapping to the later exchange-difference
  creation of `account.move.line`.
- The unit crate's odoo-orm shim predates the domain-optimizer fix; no test in
  this unit hit it (no regeneration was needed).
## Integration pass (account-integration, 2026-12-23)
- Nothing to rewire: every cross-unit call is dynamic with the documented
  shapes (the `_reconcile_plan` plan travels as id lists; the port of the
  callee now enters the moves' context managers itself).
