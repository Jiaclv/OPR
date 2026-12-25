# account-mdl-partner
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/partner.py
- Status: complete (two `todo!()`: the `get_company_dependent_fallback` pair)

## Ported
- partner.rs: entry module — shared dynamic-call helpers (`db_id`, `rec_ids_value`,
  `id_or_false`, `into_value`, `ret_value`, `ret_object`, ...), the module constants
  (`SQL_OPERATORS` as `sql_operator()`, local transcriptions of
  `BYPASS_LOCK_CHECK` and of the base `_ref_vat` table), `AccountFiscalPosition`
  (`account.fiscal.position`: meta, all 22 fields incl. the explicit m2m relation and
  the no-comodel related field, all 22 methods registered with their decorators),
  `AccountFiscalPositionAccount` (`account.fiscal.position.account`: meta + sql
  constraint + 4 fields, no methods), the `ResPartner` pure extension
  (`_inherit = 'res.partner'`: all 44 fields of the range incl. the `tracking`/
  `compute_sql`/lambda-selection/lambda-domain slots, all 53 Python methods +
  `_selection_qr_code_method`), `defs()` and 17 tests (meta/defs/decorations,
  `context_order`, `ref_vat`, `sql_operator`, plus behaviour tests on a null-cursor
  fixture: `_convert_zip_values`, `_check_zip`, `map_tax` / `map_account`,
  `_get_fpos_validation_functions`).
- partner/fiscal_position.rs: the 22 methods of `AccountFiscalPosition` (computes,
  foreign-vat constraints, `map_tax` / `map_account`, the zip conversion, the
  auto-apply cache, `_get_first_matching_fpos` + the five partner validators,
  `_get_fiscal_position` with the per-request `cr.cache` memo, the two actions).
- partner/computes.rs: the 26 compute / SQL methods of the partner extension
  (`_compute_fiscal_country_codes`, `_credit_debit_get` with the raw SQL over the
  `account.move.line._search` query token, `_asset_difference_search` /
  `_credit_search` / `_debit_search`, `_invoice_total`, `_compute_days_sales_outstanding`,
  `_get_company_currency` + the `compute_sql` hook `_get_company_currency_sql`
  through `TableSQL::from_token` / `get_path_sql`, the GLN pair, the three counts,
  the EDI-format pair, the application-statistics hook, `_compute_partner_vat_placeholder`,
  `_compute_duplicate_bank_partner_ids`, `_compute_account_move_count`).
- partner/methods.rs: `_find_accounting_partner`, `_commercial_fields` (super),
  `action_view_partner_invoices`, `_has_invoice`, `_can_edit_country` /
  `_has_confirmed_documents` (super), `_check_identifier_combination`
  (odoo_tools::partner_identifiers), `_get_portal_additional_identifiers_whitelist`,
  `write` (the parent-change move-line rewiring + `add_to_compute`), `create`,
  `_unlink_if_partner_in_account_move`, `_increase_rank` (postcommit hook with a
  fresh registry cursor), `_get_frontend_writable_fields`, `_get_vat_required_valid`,
  `get_partner_localisation_fields_required_to_invoice`, `action_open_business_doc`,
  `_selection_qr_code_method`.
- partner/edi.rs: the `_import_retrieve_customer_from_*` plan family,
  `_import_retrieve_customer`, `_retrieve_partner`, `_clear_removed_edi_formats`
  (the UPDATE runs verbatim through `cr.execute`).

## Not ported (todo!() in code)
- `_compute_use_partner_credit_limit` / `_inverse_use_partner_credit_limit` — the
  body needs `Field.get_company_dependent_fallback(self)` (partner.py:752, 757),
  which the ORM port has not implemented yet (its own company-dependent to_sql is
  still `todo!` in orm field_sql.rs); signature and registration are in place.
- `_order` `@property` (partner.py:392) — the port's `ModelMeta.order` is a static
  string; there is no context-dependent order hook. The logic is exposed as the
  helper `context_order()` in partner.rs for the integrator, with tests.

## Dropped (no Rust equivalent needed)
- `_check_company_domain = models.check_company_domain_parent_of` on both fiscal
  position classes (partner.py:38, 339) — restates the `BaseModel` default; the
  port's `_check_company` already behaves that way.
- The `_lt` lazy translations of the local `_ref_vat` transcription are kept as
  their English source text (the convention of the base `res_partner_2` unit).

## Deviations from the Python behaviour
- `tax_map` / `account_map` (Json fields) use string id keys (`"7": [9]`) instead
  of Python int keys — the Json round-trip stringifies them anyway, and
  `map_tax` / `map_account` already look the values up with `str(tax.id)`.
- `map_tax` / `map_account` read a Json field with string keys; a falsy `tax_map`
  reads as an empty map (`self.tax_map or {}`).
- `_get_fpos_validation_functions` returns the five validator *markers*
  (`"vat_required"`, `"zip"`, `"state"`, `"country"`, `"country_group"`) instead of
  closures; `_get_first_matching_fpos` dispatches on them. The closure list cannot
  travel through the dynamic-call convention.
- The `auto_apply_fpos` cache entry is keyed by the company db id inside one
  `cr.cache` entry (`cr.cache['auto_apply_fpos'][company_id] = ids`) instead of a
  dict keyed by company recordsets (`Value` maps need string keys; semantics
  unchanged, the whole entry is still popped by `_clear_auto_apply_cache`).
- `_import_retrieve_customer` returns the updated `customer_values_list` instead of
  `None` — Python mutates the dicts in place, but values travel by copy through the
  dynamic-call convention; `_retrieve_partner` reads the customer back from the
  return value.
- The `search_method` closures of the criteria are stored as markers plus captured
  values: `{'search_method': 'vat_regex', 'vat_prefix_regex': ..., 'vat_only_numeric': ...}`
  and `{'search_method': 'additional_identifiers', 'conditions': [[sql, params], ...]}`;
  `_import_retrieve_customer` (same unit) dispatches on the marker. The inline
  domain lambda of `_retrieve_partner`'s plan is kept as a precomputed plan dict
  `{'criteria': [{'domain': domain}]}` in the same slot.
- `str(domain)` as the criteria cache key is the JSON serialization of the domain
  value (any deterministic string works; the cache is internal).
- `search_vat_regex` returns an empty recordset instead of `None` when the regex
  finds 0 or 2+ rows — same falsy behaviour at the call site.
- `_compute_fiscal_country_codes` / `_compute_fiscal_country_group_codes` dedupe
  preserving first-occurrence order instead of Python's unordered `set` (Python's
  set order is arbitrary; only membership matters for the callers).
- `_convert_zip_values` uses `char::is_numeric` for `str.isdigit` (Unicode digits);
  ASCII zip codes behave identically.
- `country_prefix` regex `^[a-zA-Z]{2}|^` uses the `regex` crate (same leftmost
  match); `re.sub(r'^\D{2}', '')` likewise.
- `int(...)` of the stripped VAT parses `i64` (Python `int()` also accepts
  underscores in literals — irrelevant for VAT strings coming from input).
- `_increase_rank` keeps the pending rank increases in `cr.cache` under
  `account.res.partner.increase_rank.<field>` instead of `cr.postcommit.data`
  (the port's `Callbacks` has no data bag); the postcommit hook reads and clears
  the cache entry at commit, so the accumulation-then-flush behaviour is the same.
- `except pgerrors.OperationalError` matches the SQLSTATE classes psycopg2 maps to
  `OperationalError` (08, 40, 53, 54, 55, 57, 58) on `OdooError::Sql`.
- `_logger.debug('Cannot update partner ranks.')` goes through
  `odoo::logging::Logger::new("odoo.addons.account.models.partner")` — the crate
  manifest has no `log` dependency (see Dependencies added).
- The Python `id` of a multi recordset raises; the port's `single_id_or_false`
  helper (used by `_can_edit_country`) reproduces `False` for empty and the
  ensure-one error for multi.
- `_get_portal_additional_identifiers_whitelist` returns a list (`[]`) instead of a
  `set()`; `_get_frontend_writable_fields` returns a list instead of a set (the
  base unit's convention for Python sets of names).
- `_compute_days_sales_outstanding` keys the `_read_group` result by the
  commercial-partner id string instead of a recordset-keyed dict.
- Test fixtures use a null-cursor registry with `account.fiscal.position`,
  `account.tax` (with the real m2m relation) and `account.account` classes; the
  production code calls the real models dynamically.

## Dependencies added
- none (uses `regex`, `chrono`, `serde_json`, `odoo-tools`, `odoo-orm`, `odoo`
  already in the crate manifest; logging goes through `odoo::logging::Logger`
  because `log` is not a direct dependency of this crate — if the integrator
  prefers `log::debug!`, add `log = { workspace = true }` to the crate manifest).

## For the integrator
- Replace the `todo!()` in `computes.rs::_compute_use_partner_credit_limit` /
  `_inverse_use_partner_credit_limit` once `Field.get_company_dependent_fallback`
  exists (orm company-dependent machinery); the rest of both bodies is written
  (partner.credit_limit != company_limit / credit_limit = company_limit).
- `context_order()` in partner.rs ports the context-dependent `@property _order`
  (partner.py:392): wire it into the search-order resolution when the ORM grows a
  dynamic-order hook (`res_partner_search_mode` context key → `{customer,supplier}_rank DESC` prefix).
- `BYPASS_LOCK_CHECK()` and `ref_vat()` in partner.rs are local transcriptions of
  `account_move.rs`'s `BYPASS_LOCK_CHECK` and the base `res_partner_2` unit's
  `_ref_vat` table — point them back at those once the units are merged.
- `_import_retrieve_customer`'s return-shape change (returns the updated
  `customer_values_list`) must be kept consistent with future ported callers
  (`account_import`, l10n EDI importers) that in Python rely on in-place mutation.
- The two registered method names that have no Python `def` (port of inline
  lambdas, the same convention as the `account_move_2` port):
  `_selection_qr_code_method` (the `selection=` lambda of `qr_code_method`) and the
  criteria markers `"vat_regex"` / `"additional_identifiers"` understood by
  `_import_retrieve_customer`.
- Everything cross-model goes through dynamic `recs.model(..).call(..)`
  (`res.partner`, `res.company`, `res.users`, `res.country`, `res.country.group`,
  `res.partner.bank`, `account.tax`, `account.account`, `account.move`,
  `account.move.line`, `account.chart.template`, `account.payment.method.line`,
  `ir.actions.actions`, `ir.module.module`, `ir.model.data` via `env.ref_`,
  plus the base-partner helpers `_run_vat_checks`, `_get_additional_identifier`,
  `_set_additional_identifier`, `_is_individual_identifier`, `_is_company_identifier`,
  `_get_identifier_label`, `_get_country_specific_vat_variants`,
  `_compute_commercial_partner`, `_message_log`, `_get_records_action`,
  `_check_company_domain`, `get_available_qr_methods_in_sequence`); no static
  dependency on another unit's module. `_can_edit_country` /
  `_get_frontend_writable_fields` call `cx.call_super` — the base/portal overrides
  must exist in the merged chain exactly as in the Python MRO.
## Integration pass (account-integration, 2026-12-23)
- `BYPASS_LOCK_CHECK` is a re-export of `account_move.rs` (partner.py:14 imports
  it from account_move.py). `_ref_vat` stays local until the base-res-partner_2
  unit lands the table. The credit-limit computes were already wired to
  `get_company_dependent_fallback`.
