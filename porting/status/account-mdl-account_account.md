# account-mdl-account_account
- Crate: odoo_addon_account
- Source: account/models/account_account.py L1-1288 (class `AccountAccount`, module constants L16-22; `_action_unmerge` L1290-1560 belongs to account-mdl-account_account_2)
- Status: complete

## Ported
- account_account.rs: module constants (`ACCOUNT_REGEX`, `ACCOUNT_CODE_REGEX`, `ACCOUNT_CODE_NUMBER_REGEX`, `ACCOUNT_TYPE_TO_JOURNAL_TYPE` + lookup helper), the `account_type` / `internal_group` selection tables, the defining `ModelDef` of `AccountAccount` (36 fields in Python order; meta `_name`/`_inherit=['mail.thread','mail.activity.mixin']`/`_order`/`_parent_store`/`_check_company_auto`; `_check_company_domain = models.check_companies_domain_parent_of` registered as a method), `defs()`, and the unit tests (7).
- account_account/checks.rs: the seven `@api.constrains` methods (`_check_reconcile`, `_constrains_reconcile`, `_check_journal_consistency` with the three-branch UNION SQL, `_check_company_consistency`, `_check_account_type_sales_purchase_journal`, `_check_account_code`, `_check_account_is_bank_journal_bank_account`), `_check_company_domain`, and `_ensure_code_is_unique` (both duplicate checks).
- account_account/compute.rs: `_compute_code`, `_inverse_code`, `_compute_placeholder_code`, `_search_placeholder_code`, `_compute_parent_ids`, `_compute_field_path` (the `compute=lambda` closures of `code_path`/`name_path` call it through `MethodSpec::Closure`), `_compute_account_root`, `_search_account_root`, `_search_panel_domain_image`, `_compute_used`, `_search_new_account_code` (+ `search_new_account_code_impl` body), `_compute_current_balance` (via `_read_group`), `_compute_related_taxes_amount`, `_compute_company_currency_id`, `_compute_company_fiscal_country_code`, `_compute_opening_debit_credit`, `_compute_account_type`, `_compute_account_tags`, `_get_closest_parent_account` (+ impl with the bisect over codes), `_compute_include_initial_balance`, `_search_include_initial_balance`, `_get_internal_group`, `_compute_internal_group`, `_search_internal_group`, `_compute_reconcile`, `_should_display_asset_tag`, `_compute_display_name`, and the eight `compute_sql_*` free functions (see below).
- account_account/opening.rs: `_set_opening_debit`, `_set_opening_credit`, `_set_opening_balance`, `_set_opening_debit_credit` (precommit data), `_load_precommit_update_opening_move`.
- account_account/search.rs: `_get_most_frequent_accounts_for_partner` (+ impl with the grouped/count query), `_order_to_sql` (free function `order_to_sql_impl`), `_get_name_search_account_types`, `name_search` (move_type branch + super fallback), `_search_display_name`, `_search` (include_inactive_account_parents override).

## Not ported (todo!() in code)
- `_search_panel_domain_image` — the `root_id` branch's `code` SQL resolves now; the BaseModel fallback (`super()`) is still not ported in the ORM (unit orm-search). (account_account.py:476-491)

## Done by the lead on 2026-12-22 (the ORM gaps closed)
- `compute_sql_field_path` and `compute_sql_account_root`: the ancestor `code` / `name` and the `placeholder_code` resolve through their own `compute_sql` hooks.
- `_search_placeholder_code` (account_account.py:395): the placeholder code SQL comes from `TableSQL::get_field_sql` (through its hook, which joins the first company of the accounts) and the result `[('id', 'in', query)]` carries the query as a token (`Query::to_token`, unit orm-query) — the domain machinery reads it back (`Domain::new_internal`).

## The `compute_sql` hooks (wired 2026-12-22 by the lead)
- The eight `_compute_sql_*` methods are registered on the model and take their table back from a token (`TableSQL::from_token`): their bodies are the free functions `compute_sql_code`, `compute_sql_placeholder_code`, `compute_sql_field_path`, `compute_sql_account_root`, `compute_sql_used`, `compute_sql_related_taxes_amount`, `compute_sql_company_currency_id`, `compute_sql_internal_group` (compute.rs). The fields declare them with `FieldDef::compute_sql` (`code_path` / `name_path` through a closure calling `compute_sql_field_path`, like the Python lambdas).
- `_order_to_sql` is likewise the free function `order_to_sql_impl` (search.rs), calling the inherent base `Records::_order_to_sql` then applying the `preferred_account_type` / `preferred_account_ids` / `sort_by_non_trade` context reorderings.

## Dropped (no Rust equivalent needed)
- (none for `tracking` since 2026-12-22 — `tracking=True` is carried by `FieldDef::tracking` on `name`, `currency_id`, `code`, `active`, `account_type`, `reconcile`, `note`, `tag_ids`.)

## Deviations from the Python behaviour
- Python `cr.precommit.data` has no equivalent in the port (`odoo::sql_db::Callbacks` carries no data dict): the `import_account_opening_balance` data is kept in the request-scoped `cr.cache` under that key. After a rollback Python clears the data with the callbacks; the port clears the callback but the cache entry survives, so balances set before a rollback would not be applied in that transaction (the next call reuses the stale entry without re-registering the callback).
- `default=lambda self: self.env.company` (`company_ids`) returns the company ids (the m2many cache shape) instead of a recordset; `display_mapping_tab`'s default closure is a `MethodSpec::Default`.
- `_get_closest_parent_account(accounts_to_process, ...)`, `_merge_method(destination, source)`: the recordset parameters travel as ids through `call` (contract §13); the internal callers use the `*_impl` forms with real recordsets.
- `_load_precommit_update_opening_move` passes the opening-move updates to `res.company._update_opening_move` as an object `{account_id: [debit, credit]}` (Python: a dict keyed by recordsets) — the company unit must accept that shape.
- `name_search` with `domain=None` raises the same internal error Python's `Domain(None)` would (Domain.AND over a None item is a TypeError in Python too).
- Search methods that Python ends with `return NotImplemented` return `Ret::None`; the domain machinery turns that into the same final "Unsupported operator" `UserError` after the fallbacks (see `domains/condition.rs`).
- `_search_placeholder_code` with `in`: the value travels as it came (a list becomes the tuple parameter of `IN %s`, Python does `tuple(value)`); with `=ilike` it is the pattern parameter.
- `compute_sql_placeholder_code`: the authorized companies are a positional `%s` parameter of the subquery (Python: the named `%(authorized_company_ids)s`); a company without root gives the key `0` (Python: the repr of a falsy NewId), which no `code_store` JSON holds either; the `'account_first_company' not in query._joins` test is `Query::has_join` (the port's `join_kind` errors on an unknown alias).
- `Search` values: the `any`/domain-shaped search values arrive in their legacy list form through `call` (`CondValue::to_legacy`), so `_search_account_root` parses the `('display_name', 'in', ids)` domain with `Domain::new_internal` + `Domain::is_condition` instead of reading `value.field_expr` directly (the condition fields are crate-private).
- The registered `_search` returns its `Query` as a token (`Query::to_token`), like the base registered form; a caller takes it back with `Query::from_token`.

## Dependencies added
- none (only `regex`, already in the crate manifest).

## For the integrator
- (done 2026-12-22) The `compute_sql=` parameter is carried by `FieldDef` (orm) and a `Query` travels as a token: the eight `compute_sql_*` functions are wired into the field machinery, `_field_to_sql` on `code`, `placeholder_code`, `code_path`, `name_path`, `root_id`, ... resolves (so does the default `_order` "code_path, account_type, name_path, id"), `_search_placeholder_code` is complete and the two `todo!()`s of `compute_sql_field_path` / `compute_sql_account_root` are gone. Still open: the `super()` fallback of `_search_panel_domain_image`.
- (done 2026-12-22) The `_search` override runs for the high-level searches: the ORM's `search`/`search_fetch` go through the method chain when the class has an `_search` override (`Records::search_query`). `_order_to_sql` (`order_to_sql_impl`) is still called directly by no one but the registered form — wire it when `_order_to_sql` dispatch goes through the chain.
- `_load_precommit_update_opening_move` expects `res.company._update_opening_move` (unit account-mdl-company_2) to take the values object `{account_id: [debit, credit]}` per company (see Deviations).
- `action_unmerge` calls `_action_unmerge` dynamically — it is ported by unit account-mdl-account_account_2; nothing to replace (dynamic by design).
- Cross-model calls (`account.journal`, `account.move.line`, `account.tax`, `account.root`, `res.company`, `ir.actions.actions`, `mail.*`...) are all dynamic `recs.model(...).call(...)` — no static unit dependencies.

## Verification
- `u.cmd account-mdl-account_account check` — 0 errors, 0 warnings.
- `u.cmd account-mdl-account_account test` — 9 passed / 0 failed (meta + field order + constants, `_split_code_name` regex split, `ACCOUNT_CODE_NUMBER_REGEX` groups, `ACCOUNT_CODE_REGEX` shapes, `_get_internal_group` / `_get_name_search_account_types`, `_search_display_name` domain shapes, `test_compute_sql_hooks_through_the_orm`: the nine fields declare their hook and the registered `_compute_sql_code` / `_compute_sql_root_id` produce the expected SQL through a token, `test_search_placeholder_code`: the `in` / `=ilike` filters on the placeholder code SQL of a token query, the other operators give `None`).
## Integration pass (account-integration, 2026-12-23)
- Nothing to rewire: the cross-model calls are dynamic by design and the
  `compute_sql` hooks were wired by the lead earlier. The `super()` fallback of
  `_search_panel_domain_image` (web's `Base._search_panel_domain_image`) is still
  absent from the web crate, so that fallback stays unreachable here.
