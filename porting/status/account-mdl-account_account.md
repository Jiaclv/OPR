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
- `_search_placeholder_code` — body needs `self.env['account.account']._field_to_sql('placeholder_code', ...)`: the field carries an explicit `compute_sql=` the port's `FieldDef` does not represent (ORM contract gap), and the result `[('id', 'in', query)]` cannot travel through `Ret` (a `Query` value is not serializable in the calling convention). The operator check is ported. (account_account.py:395)
- `compute_sql_field_path` — the join setup is ported; the return `path_table[f'{fname}_path']` is the expression of a non-stored computed field (`code_path`/`name_path`), unreachable until `compute_sql=` is carried by `FieldDef` (orm/query.py:330 / fields.py:689). (account_account.py:419)
- `compute_sql_account_root` — needs `table.placeholder_code` (non-stored computed field, `compute_sql=` gap). (account_account.py:451)
- `_search_panel_domain_image` — the `root_id` branch needs `_field_to_sql('account_account', 'code', ...)` (`compute_sql=` gap); the BaseModel fallback (`super()`) is not ported in the ORM (unit orm-search). (account_account.py:476-491)

## Not registered as methods (free functions, awaiting ORM wiring)
- The Python `_compute_sql_*` field hooks take a `TableSQL`, which cannot travel through the `call` convention; the port keeps them as the free functions `compute_sql_code`, `compute_sql_placeholder_code`, `compute_sql_field_path`, `compute_sql_account_root`, `compute_sql_used`, `compute_sql_related_taxes_amount`, `compute_sql_company_currency_id`, `compute_sql_internal_group` (compute.rs) — the same shape the ORM uses for `compute_sql_related` (`models_search/field_sql.rs`). Five of them are fully ported; three carry `todo!()` (above). They carry `#[allow(dead_code)]` until the integrator wires the `compute_sql=` parameter into `FieldDef`.
- `_order_to_sql` is likewise the free function `order_to_sql_impl` (search.rs), calling the inherent base `Records::_order_to_sql` then applying the `preferred_account_type` / `preferred_account_ids` / `sort_by_non_trade` context reorderings.

## Dropped (no Rust equivalent needed)
- `tracking=True` on the fields `name`, `currency_id`, `code`, `active`, `account_type`, `reconcile`, `note`, `tag_ids` — `FieldDef` has no `tracking` parameter (the mail.thread field-tracking machinery is not ported); the attribute is not representable, nothing was invented in its place.

## Deviations from the Python behaviour
- Python `cr.precommit.data` has no equivalent in the port (`odoo::sql_db::Callbacks` carries no data dict): the `import_account_opening_balance` data is kept in the request-scoped `cr.cache` under that key. After a rollback Python clears the data with the callbacks; the port clears the callback but the cache entry survives, so balances set before a rollback would not be applied in that transaction (the next call reuses the stale entry without re-registering the callback).
- `default=lambda self: self.env.company` (`company_ids`) returns the company ids (the m2many cache shape) instead of a recordset; `display_mapping_tab`'s default closure is a `MethodSpec::Default`.
- `_get_closest_parent_account(accounts_to_process, ...)`, `_merge_method(destination, source)`: the recordset parameters travel as ids through `call` (contract §13); the internal callers use the `*_impl` forms with real recordsets.
- `_load_precommit_update_opening_move` passes the opening-move updates to `res.company._update_opening_move` as an object `{account_id: [debit, credit]}` (Python: a dict keyed by recordsets) — the company unit must accept that shape.
- `name_search` with `domain=None` raises the same internal error Python's `Domain(None)` would (Domain.AND over a None item is a TypeError in Python too).
- Search methods that Python ends with `return NotImplemented` return `Ret::None`; the domain machinery turns that into the same final "Unsupported operator" `UserError` after the fallbacks (see `domains/condition.rs`).
- `Search` values: the `any`/domain-shaped search values arrive in their legacy list form through `call` (`CondValue::to_legacy`), so `_search_account_root` parses the `('display_name', 'in', ids)` domain with `Domain::new_internal` + `Domain::is_condition` instead of reading `value.field_expr` directly (the condition fields are crate-private).
- The registered `_search` returns the SQL code of its select, like the base registered form (the `Query` cannot travel through `Ret`).

## Dependencies added
- none (only `regex`, already in the crate manifest).

## For the integrator
- ORM contract gap: `FieldDef` does not carry the explicit `compute_sql=` parameter (fields.py:689; see `domains/condition.rs::field_has_sql`). Until it does, (a) the eight `compute_sql_*` functions of compute.rs are not wired into the field machinery, (b) `_field_to_sql` on `code`, `placeholder_code`, `code_path`, `name_path` (and hence `_search_placeholder_code`, `_search_panel_domain_image`, `compute_sql_field_path`, `compute_sql_account_root`) raises/errors, and (c) the model's default `_order` ("code_path, account_type, name_path, id") cannot be turned into SQL — every default-order search on account.account fails. When the gap closes: wire the free functions into the field machinery / `_search` dispatch and replace the three `todo!()`s.
- The `_search` override is registered but the ORM's `search`/`search_fetch` call the inherent `Records::_search`, which does not dispatch through the method chain — the include_inactive_account_parents logic only runs for dynamic `call("_search", ...)` calls today. Same for `_order_to_sql` (`order_to_sql_impl`): wire them when the dispatch goes through the chain.
- `_load_precommit_update_opening_move` expects `res.company._update_opening_move` (unit account-mdl-company_2) to take the values object `{account_id: [debit, credit]}` per company (see Deviations).
- `action_unmerge` calls `_action_unmerge` dynamically — it is ported by unit account-mdl-account_account_2; nothing to replace (dynamic by design).
- Cross-model calls (`account.journal`, `account.move.line`, `account.tax`, `account.root`, `res.company`, `ir.actions.actions`, `mail.*`...) are all dynamic `recs.model(...).call(...)` — no static unit dependencies.

## Verification
- `u.cmd account-mdl-account_account check` — 0 errors, 0 warnings.
- `u.cmd account-mdl-account_account test` — 7 passed / 0 failed (meta + field order + constants, `_split_code_name` regex split, `ACCOUNT_CODE_NUMBER_REGEX` groups, `ACCOUNT_CODE_REGEX` shapes, `_get_internal_group` / `_get_name_search_account_types`, `_search_display_name` domain shapes).
