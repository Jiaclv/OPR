# account-mdl-account_payment_term
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/account_payment_term.py, addons/account/models/account_reconcile_model.py
- Status: complete (no `todo!()`; the `compute_sql` field parameter is wired since 2026-12-22)

## Ported
- account_payment_term.rs: entry module — shared helpers (dynamic-call plumbing, `currency.round`/`is_zero`/`compute_difference`, `get_lang`/`formatLang`/`format_date`), `AccountPaymentTerm` (`account.payment.term`: meta, all 18 fields, all 15 methods registered with their decorators), `defs()` and the meta/defs tests.
- account_payment_term/terms.rs: `_get_amount_due_after_discount`, `_get_amount_by_date`, `_compute_terms`, `_get_last_discount_date`, `_get_last_discount_date_formatted` + tests (percent/balance distribution, early discount, grouping by date, discount amount and dates, `_check_lines` constraints; fixtures: null-cursor env, fake `res.currency` (2-decimal `float_round`), `res.company`, `res.lang` (`en_US`), `decimal.precision`).
- account_payment_term/computes.rs: `_default_line_ids`, `_default_example_date`, `_compute_fiscal_country_codes`, `_compute_currency_id`, `_compute_sql_currency_id` (the SQL of `currency_id`: `table.company_id.currency_id` joined through the query, COALESced with the current company's currency), `_compute_discount_computation`, `_compute_example_invalid`, `_compute_example_preview` + a test of the produced SQL.
- account_payment_term/checks.rs: `_check_lines` (`@api.constrains`), `_unlink_except_referenced_terms` (`@api.ondelete(at_uninstall=False)`).
- account_payment_term/line.rs: `AccountPaymentTermLine` (`account.payment.term.line`: meta, all 7 fields, all 6 methods) + tests (`_get_due_date` for the four delay types incl. leap year / `day=` clamping / `int(False)==0` / `ValueError→1`, `_check_valid_char_value`, `_check_percent`, `_compute_days`, `_compute_value_amount`, `_compute_display_days_next_month`).
- account_payment_term/reconcile_model.rs: `AccountReconcileModelLine` (`account.reconcile.model.line`, `_inherit=['analytic.mixin']`) and `AccountReconcileModel` (`account.reconcile.model`, `_inherit=['mail.thread']`) — metas, all fields (incl. the two explicit-rel m2m and the `amount_string` help text), all methods (`_onchange_amount_type`, `_compute_float_amount`, `_validate_amount`, `_check_matching_rules`, `_check_match_label_param`, `_default_company`, `_compute_can_be_proposed`, `_compute_partner_mapping`, `_compute_trigger`, `action_set_manual`, `action_set_auto_reconcile`, `action_reconcile_stat`) + tests.

## Not ported (todo!() in code)
- (none — `_compute_sql_currency_id` was the last one; done 2026-12-22 by the lead on `FieldDef::compute_sql` + the table token of the ORM)

## Dropped (no Rust equivalent needed)
- `_check_company_domain = models.check_company_domain_parent_of` (account_payment_term.py:13) — restates the `BaseModel` default; the port's `_check_company` already behaves that way.
- (reconnected 2026-12-22 by the lead) `tracking=True` on the nine `account.reconcile.model` fields (`trigger`, `match_amount`, `match_amount_min`, `match_amount_max`, `match_label`, `match_label_param`, `payment_tolerance`, `payment_tolerance_type`, `matching_order`) is carried by `FieldDef::tracking(true)`.

## Deviations from the Python behaviour
- `_get_amount_by_date` keys its result by the canonical JSON of the date instead of a `frozendict({'date': ...})` (the port's `Value` dicts need string keys; the only Python caller iterates the values).
- `_default_company` (the `default=lambda self: self.env.company` of `company_id`) returns the company *id* `Value` — the port's default methods must return a `Value` (contract §13), Python returns a recordset.
- Regex validation (`_validate_amount`, `_check_match_label_param`) uses the `regex` crate: patterns valid for Python `re` but unsupported by `regex` (backreferences, lookbehind) raise `UserError("The regex is not valid")` where Python would accept them.
- `_check_valid_char_value` accepts only ASCII digits for the `int(days_next_month)` parse; Python `int()` also parses single Unicode numerals (e.g. `"٣"`) — those now take the `ValueError→1`/validation path.
- `_get_amount_by_date` / `_compute_terms` read `terms['line_ids']` etc. with explicit internal errors on missing keys, where Python would raise `KeyError`/`TypeError` — same failure, different exception type.
- Test fixtures use a fake `res.currency` (2-decimal `float_round` `round`/`is_zero`), a fake `res.lang` (`_get_data` → `en_US`) and a fake `decimal.precision` (`precision_get` → 2); the production code calls the real models dynamically.

## Dependencies added
- none (uses `regex` / `chrono` / `odoo-tools` / `odoo-orm` already in the crate manifest; no `indexmap` import — the unit crate does not list it, the grouping map is a `Vec<(String, Object)>`).

## For the integrator
- (done 2026-12-22) `_compute_sql_currency_id` and the `compute_sql` field parameter are wired (`FieldDef::compute_sql("_compute_sql_currency_id")`, the method binds its table token).
- The formatting helpers in account_payment_term.rs (`get_lang`, `currency_info`, `format_lang_with_currency`, `format_date_value`, `lang_info_of_data`) are a per-unit copy of the same helpers in account_move_6/util.rs and account_move_3/helpers.rs; consider deduplicating into a shared module.
- Everything cross-model goes through dynamic `recs.model(..).call(..)` (`res.company`, `res.currency`, `res.lang`, `res.partner`, `account.move`, `account.account`, `account.tax`, `account.cash.rounding`, `decimal.precision`, `ir.actions.actions`, `mail.activity.type`); no static dependency on another unit's module.
- `action_reconcile_stat` runs the SQL of account_reconcile_model.py:219-223 verbatim through `env.cr().execute` + `fetchone`; with no matching row the port raises an internal error where Python would raise `TypeError`/`IndexError` on `fetchone()[0]`.
## Integration pass (account-integration, 2026-12-23)
- Nothing to rewire. The per-unit formatting-helper copies
  (`get_lang`/`currency_info`/`format_lang_with_currency`) are left as they are
  (behaviour-identical transcriptions; the shared `odoo_orm::lang` port exists
  for new callers).
