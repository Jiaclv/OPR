# account-rep-account_hash_integrity_templates
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/report/account_hash_integrity_templates.py (22), report/account_invoice_report.py (190), report/account_stock_valuation_report.py (193)
- Status: complete (one `todo!()`: the `sql_company_id` SQL-in-context value of `_select_list`)

## Ported
- account_hash_integrity_templates.rs: entry module — the module tables
  (`MOVE_TYPE_SELECTION`, a local copy of `PAYMENT_STATE_SELECTION` from
  account_move.py:51, `selection_static`, `move_type_values`), the
  dynamic-call plumbing (`db_id`, `f64_of`, `i64_of`, `req_key`,
  `ids_of_value`, `id_or_false`, `pair_items`, `ret_value`, `ret_object`,
  `currency_is_zero`, `amount_entry_add`), `defs()` (the five classes in
  Python file order) + tests.
- account_hash_integrity_templates/hash_integrity.rs:
  `ReportAccountReport_Hash_Integrity` (`report.account.report_hash_integrity`,
  AbstractModel) with `_get_report_values` (`@api.model`): the
  `data.update(company._check_hash_integrity())` / replace-falsy-data branch,
  `doc_ids` / `doc_model` / `data` / `docs` return dict + tests.
- account_hash_integrity_templates/invoice_report.rs:
  - `AccountInvoiceReport` (`account.invoice.report`): meta (`_auto=False`,
    `_rec_name='invoice_date'`, `_order='invoice_date desc'`), all 27 fields
    (the invoice/line groups, the six-value `move_type` selection,
    `payment_state` from `PAYMENT_STATE_SELECTION`, the seven monetary fields
    with their `currency_field` and `aggregator`), the `_table_sql` property
    as the `_table_sql(recs)` function (`fields.Date.context_today`,
    `account.move.line.check_access('read')`, the sudo
    `with_context(date_to=today)._search([...])` query taken back from its
    token, `add_where` of the cross-company equality on
    `move_id.company_id`, `subselect(_select_list(...))`), `_select_list`
    (the 28-column select list with `in_out_sign`, `uom_ratio`, `quantity`,
    the price/margin/inventory_value CASE SQL) and the `_read_group_select`
    override (the `price_average:avg_currency` quantity-weighted average,
    `super()` for every other spec, registered like the base form).
  - `ReportAccountReport_Invoice` (`report.account.report_invoice`) with
    `_get_report_values` (the `display_qr_code` walk,
    `_generate_qr_code(silent_errors=data['report_type'] == 'html')`,
    `qr_code_urls`).
  - `ReportAccountReport_Invoice_With_Payments`
    (`report.account.report_invoice_with_payments`, `_name` + `_inherit`)
    with `_get_report_values` (`super()` + `rslt['report_type'] =
    data.get('report_type') if data else ''`) + tests.
- account_hash_integrity_templates/stock_valuation_report.rs:
  `StockValuationReport` (`account.stock.valuation.report`, AbstractModel)
  with the seven methods — `get_report_values` (`@api.model`,
  `with_context(allowed_company_ids=env.company.ids)._get_report_data`),
  `_normalize_report_date` (string parse, today → False),
  `_get_report_data` (the inventory/accounting data keyed by account id, the
  `initial_balance`/`ending_stock` sections with their
  `lines_by_account_id` defaultdicts, the accrual round through
  `company._get_accrual_data(post=False)` + `_format_accrual_data`, the
  stock variation through
  `with_context(inventory_data=...)._get_stock_valuation_account_vals`, the
  `account.account.search_read` and the `accounts_by_id` object),
  `_get_balance_lines_by_account`, `_get_line_account_ids` (nested
  sublines), `_get_extra_stock_valuation_aml_vals` (the `[]` hook) and
  `_format_accrual_data` (the labels table, `_line_vals`,
  `_amount_by_account` with the `is_zero` skip, `_accrual_section_line`,
  the `(False, pending_cogs_vals)` / `(accrual_data, pending_cogs_vals)`
  pair) + tests.
- account_hash_integrity_templates/test_fixture.rs: the shared null-cursor
  fixture (the two report models of the unit over the base chains, stub
  `res.company` with `_check_hash_integrity`, `res.currency` with `is_zero`,
  `account.account`, `res.users`; `block_on` poll loop — no tokio needed).

## Not ported (todo!() in code)
- `AccountInvoiceReport._select_list`'s
  `table._with_model(table._model.with_context(sql_company_id=table.company_id))`
  (ported as `table_with_sql_company_id`) — the context carries an `SQL`
  object, which a `Value` cannot hold (contract §14), and the
  company-dependent `standard_price` it feeds is itself a todo in the ORM's
  `field_to_sql` (orm-search, fields.py:1378) (account_invoice_report.py:98).

## Dropped (no Rust equivalent needed)
- (none — every Python symbol is ported or listed above)

## Deviations from the Python behaviour
- The `_get_report_values` dicts carry `docs` as the record *ids* and
  `doc_model` as the model *name* (a recordset / a model class cannot travel
  in a `Value`, contract §14 — the same convention as ir.actions.report's
  `_get_rendering_context` of base-ir-actions-report). `data.update(...)`
  updates the port's copy: the caller's dict is not mutated (dicts travel by
  value).
- The `_table_sql` property and `_select_list` are Rust functions
  (`_table_sql(recs)`, `_select_list(&TableSQL)`), not registered methods:
  a `TableSQL` argument cannot travel through a call and `ModelMeta::table_sql`
  only carries static SQL text (see "For the integrator").
- `_read_group_select` is registered like the base form: it binds
  `aggregate_spec` and derives the FROM table from the recordset
  (`table_of`), and returns the SQL text — the real query table and the SQL
  parameters of the `super()` result cannot travel through the call
  convention.
- Python sets (`inventory_data.keys() | accounting_data.keys()`,
  `_get_line_account_ids`'s result) become insertion-ordered lists
  (deterministic order). The `_get_line_account_ids` recursion runs in the
  Rust helper, so a subclass override would apply only at the outermost call.
- Dicts keyed by record/id travel as objects keyed by the id string
  (`lines_by_account_id`, `qr_code_urls`, `accounts_by_id`, and the
  company-side `get_inventory_value` objects this unit consumes).
- Totals that Python leaves at the int `0` when nothing was added
  (`initial_balance['value']`, `stock_variation['value']`, the section
  `total` of a single-account section, the `debit`/`credit` zero arms) stay
  `Value::Int(0)`; accumulated values are `Value::Float`.
- `_format_accrual_data` returns its `(accrual, pending_cogs_vals)` pair as
  a two-element array value (a tuple is a `Value::Tuple`/array; the caller
  unpacks it with `pair_items`).
- `self.env._("...")` translation calls keep the English texts (the port's
  translations are data).

## Dependencies added
- none (uses `chrono`, `odoo-tools` (`sql::SQL`), `odoo-orm`
  (`query`, `fields_temporal`, `models_search`) already in the manifests).

## For the integrator
- Wire the dynamic `_table_sql` of `account.invoice.report`: the ORM's
  `Records::table_sql` / `ModelClass::table_sql` only read the static
  `meta.table_sql` text; once a dynamic hook exists, have it call
  `report::account_hash_integrity_templates::invoice_report::_table_sql(recs)`
  (which builds the subselect through `_select_list`). `ModelMeta::table_sql`
  is left unset for this model.
- Replace the one `todo!()` (`table_with_sql_company_id` in
  invoice_report.rs) when a `Value` can carry SQL (or the ORM's
  company-dependent `to_sql` lands, orm-search fields.py:1378): rebind the
  table with `table.with_model(model.with_context(sql_company_id=
  <SQL of table.company_id>))`.
- The ORM's typed `read_group` path calls the typed `_read_group_select`
  base directly (`models_read_group.rs:237/420`), bypassing the method
  chain; Python dispatches `self._read_group_select(...)` through the MRO —
  route those calls through `recs.call` so this override runs. Note the
  `price_average:avg_currency` arm calls super with
  `price_subtotal:sum_currency`, which lands on the ORM's `sum_currency`
  todo (`res.currency._current_rate_sql`, unit base-res-currency).
- `PAYMENT_STATE_SELECTION` is duplicated here from account_move.py:51
  (cross-unit); point `super::PAYMENT_STATE_SELECTION` at
  `crate::models::account_move::PAYMENT_STATE_SELECTION` (or its
  `payment_state_selection()` builder) once the units merge.
- All the other models are called dynamically (`recs.model(..).call(..)` /
  typed `Records` wrappers): `res.company._check_hash_integrity`
  (account-mdl-company_2), `account.move.display_qr_code` /
  `_generate_qr_code` (account-mdl-account_move_*), the four company stock
  methods (consumed as the id-keyed objects company_2 returns),
  `account.move.line.check_access/_search` and
  `account.account.search_read` (ORM base chains). No static dependency on
  another unit.
- The tests need no PostgreSQL (null-cursor fixture); nothing is
  `#[ignore]`.
## Integration pass (account-integration, 2026-12-23)
- `PAYMENT_STATE_SELECTION` is a re-export of `crate::models::account_move
  ::PAYMENT_STATE_SELECTION`.
- The dynamic `_table_sql` hook of `account.invoice.report` and the
  `sql_company_id` context branch keep their gaps (ORM-level).
