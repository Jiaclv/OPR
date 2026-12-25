# account-mdl-company_3
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/company.py (lines 1543-1646: the tail of `ResCompany`)
- Status: complete (no `todo!()`)

## Ported
- company_3.rs: the tail of the `ResCompany` class as a pure extension
  `ResCompany3` (`ModelMeta::extending(&["res.company"])`, no fields in the
  range) with the eight methods of lines 1543-1646, in file order:
  `_get_continental_realtime_variation_vals` (the continental perpetual stock
  variation: fiscal-year period, the account union filter, the
  `account.move.line` `_read_group` of the existing balances, the
  `currency.is_zero` skip and the `_prepare_inventory_aml_vals` dynamic
  calls), `_prepare_inventory_aml_vals` (the two opposite lines),
  `use_stock_account` (False), `_get_closing_move_extra_aml_vals` ([]),
  `_get_closing_move_extra_vals` ({}), `_get_closing_date_field` ('date'),
  `_get_last_closing_move` (`search_fetch` with
  `order='{date_field} desc, id desc'`, limit 1) and `_get_last_closing_date`
  (`datetime.combine(value, time.max)` → 23:59:59.999999, a datetime passed
  through unchanged). `defs()` lists the single extension. 12 tests
  (`#[tokio::test]`, null-cursor fixtures with fake `_get_company_today` /
  `compute_fiscalyear_dates` / `get_inventory_accounting_value` /
  `_get_extra_balance` / `res.currency.is_zero` / `_get_last_closing_move` /
  `_get_closing_date_field`): meta/defs/methods shape, the variation
  computation end-to-end (100 - 10 - 60 + 0 = 30, credit 21 / debit 31), the
  `at_date` domain conjunction, `_prepare_inventory_aml_vals`, the four
  hooks, `ensure_one`, the no-closing `False`, the day-precision and the
  datetime passthrough of `_get_last_closing_date`.

## Not ported (todo!() in code)
- (none)

## Dropped (no Rust equivalent needed)
- (nothing in this range; the Python imports used by the tail — `datetime`,
  `time`, `odoo.fields.Domain`, `_` — resolve to `chrono::NaiveTime`,
  `Value` domains and the English source term)

## Deviations from the Python behaviour
- The account-keyed dicts (`extra_balance`, the two `inventory_accounting_value`
  maps, `existing_balance_by_account`) travel as objects keyed by account id
  (contract §13), so the key union dedupes by id in first-seen order instead
  of by recordset identity.
- `_get_continental_realtime_variation_vals` calls `_prepare_inventory_aml_vals`
  with the account *id* values the dynamic calls carry (Python passes
  recordsets and reads `.id`; the port's `_prepare_inventory_aml_vals` of this
  unit accepts ids, as the company_2 callers already do).
- `_('Closing: Stock Variation Over Period')` is the English source term —
  `env.translate` is a `todo!()` in the ORM snapshot, so the `_()` calls keep
  the literal (translations are data in the port).
- `compute_fiscalyear_dates(...)['date_from']` and the non-date branch of
  `_get_last_closing_date` raise `OdooError::internal` where Python raises
  `KeyError` / `TypeError` — same failure, different exception type.
- `_get_continental_realtime_variation_vals` has no `ensure_one` in Python;
  the port guards with one (the sibling stock methods do; on a multi-company
  recordset Python would read the first record's fields).

## Dependencies added
- none (uses `chrono`, `odoo`, `odoo-orm` already in the crate manifest; no
  `indexmap` import — the unit crate does not list it, the balance maps are
  `Object`s keyed by id string)

## For the integrator
- `company_3.rs` re-declares the small dynamic-call helpers (`ret_value`,
  `ret_records`, `currency_is_zero`) that `company_2/util.rs` and other
  account units carry per-unit copies of; consider deduplicating into a
  shared module once the crate compiles as a whole.
- The `res.company` extension of this unit and `company_2.rs`'s must compose
  into one method chain (`res.company` also inherits `mail.thread`, whose
  fields/methods come from the mail addon); the fixture fakes stand in for
  `_get_company_today` (`resource` addon) and the account_2 inventory methods.
- Cross-unit calls left dynamic on purpose (they resolve through the chain at
  run time): `_get_extra_balance` (company_2), `compute_fiscalyear_dates`
  (company_2, company.py:1271), `get_inventory_accounting_value` (company_2),
  `_get_company_today` (`resource`), `res.currency.is_zero` (base),
  `account.move.line._read_group` and `account.move.search_fetch` (ORM).
## Integration pass (account-integration, 2026-12-23)
- Nothing to rewire: the extension composes into the `res.company` chain and
  the cross-unit calls stay dynamic.
