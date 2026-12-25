# account-wiz-account_resequence
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: `addons/account/wizard/account_resequence.py` (168), `account_secure_entries_wizard.py` (272), `account_validate_account_move.py` (79), `accrued_orders.py` (335), `base_document_layout.py` (258), `base_partner_merge.py` (11), `setup_wizards.py` (201)
- Status: complete

## Ported
- `wizard/account_resequence.rs`: the unit entry — the module declarations, the
  `defs()` of the eight classes in Python file order, and the shared helpers of
  the submodules (`ret_value`, `ret_object`, `rec_ids_value`, `ids_of_value`,
  `call_recs`, `ids_list_value_of`, `m2o_id_value`, `m2o_value_id`, `command_set`,
  `command_link`, `command_create`, `py_or`, `id_key`, `json_loads`, `json_dumps`,
  and `py_format_str` — the `str.format` engine for the sequence templates
  `{prefix1}`, `{seq:0{seq_length}d}`, ... built by `_get_sequence_format_param`).
- `wizard/account_resequence/resequence.rs`: `AccountResequenceWizard`
  (`account.resequence.wizard`, TransientModel) — the 8 fields, `default_get`
  (the journal/refund/payment-sequence checks and the `(6, 0, ids)` default),
  `_compute_sequence_number_reset`, `_compute_first_name`,
  `_compute_preview_moves` (the descending sort, the ellipsis line
  `'... (%(nb_of_values)s other)'` and the year/year_range/month boundary
  checks), `_compute_new_values` (the `grouped(_get_move_key)` per-period
  renumbering, `seq_format.format(**values)`, the two zips by name and by date),
  `resequence` (the temporary `name = False` + flush and the rename loop), and
  the `_get_move_key` helper with `get_fiscal_year`.
- `wizard/account_resequence/secure_entries.rs`: `AccountSecureEntriesWizard`
  (`account.secure.entries.wizard`) — the 9 fields (`default=lambda self:
  self.env.company` registered as `_default_company_id`), `_compute_hash_date`,
  `_compute_max_hash_date` (the `MIN(date)` query through `_search` +
  `env.execute_query` and the `timedelta(days=1)`), `_get_chains_to_hash` (the
  `_read_group` walk and the `not_hashable_unlocked_moves` filter against
  `user_hard_lock_date`), `_compute_data`, `_compute_warnings` (the five
  warning entries, the `Domain.OR` of the gap domains and the views refs),
  `_get_unhashed_moves_in_hashed_period_domain` (`Domain.FALSE` /
  `Domain.AND([[...], domain or Domain.TRUE])`), `_get_draft_moves_in_hashed_period_domain`,
  `action_show_moves`, `action_show_draft_moves_in_hashed_period`,
  `action_secure_entries`.
- `wizard/account_resequence/validate_move.rs`: `ValidateAccountMove`
  (`validate.account.move`) — the 10 fields (the computed one2manys of
  `res.partner` built without an inverse, like Python's
  `fields.One2many('res.partner', compute=...)`), the five computes,
  `default_get` (the active-model domains and the two `UserError`s) and
  `validate_move` (the ignore/force switches, `_post(not self.force_post)` and
  the `_show_autopost_bills_wizard` / `ir.actions.act_window_close` return).
- `wizard/account_resequence/accrued_orders.rs`: the module-level `ellipsis`
  helper (used by the purchase/sale units) and `AccountAccruedOrdersWizard`
  (`account.accrued.orders.wizard`, `_check_company_auto`) — the 12 fields (the
  `_get_default_company` / `_get_default_date` default lambdas registered as
  methods), `_compute_display_amount`, `_compute_reversal_date`,
  `_compute_journal_id` (the `_check_company_domain` domain concat),
  `_compute_preview_data`, `_compute_duplicate_entry`, `_get_aml_vals`,
  `_merge_aml_vals` (the (account, currency) grouping, the balance-weighted
  analytic blending, the zeroed `amount_currency`), `_get_accrual_lines` (the
  intersect + `_get_accrual_domain` + `fields.Float.compare` != 0),
  `_compute_move_vals` (the manual-amount branch with `get_product_accounts`
  and `stock_valuation`, the accrual branch through the hooks, the counterpart
  distribution weighting, the `%(accrual_type)s entry as of %(date)s` ref and
  the currency choice), `_get_accrual_message_body`,
  `create_entries` (the create, `accrual_move_ids` link, `_reverse_moves` with
  the `auto_post: 'at_date'` reversal values, `_post`, the per-order
  `message_post` and the action), `open_duplicate`,
  `_get_accrual_main_line_vals` (base: `NotImplementedError`) and
  `_get_accrual_pending_cogs_vals` (base: `[], []`).
- `wizard/account_resequence/document_layout.rs`: `BaseDocumentLayout` (pure
  extension of `base.document.layout`) — the constant
  `ACCOUNT_DOCUMENT_LAYOUT_COMPANY_FIELDS`, the 6 fields, `_check_company_access`,
  `_get_accessible_preview_move`, `document_layout_save` (the onboarding step +
  the `dialog_size` rewrite), `_get_preview_template`, `_get_render_information`,
  `_is_account_layout_configurator`, `_compute_account_number`,
  `_compute_preview` (EXTENDS 'web': the filtered split and the two `super()`s
  on different recordsets through `cx.call_super(&subset, ..)`),
  `_compute_can_configure_later` (`depends_context`), `_inverse_account_number`
  (the `allow_out_payment` dance and `_find_or_create_bank_account`),
  `_extract_company_layout_vals` (the in-place pop, modelled as a mutable
  helper), `_onchange_company_id` (super on `self - account_wizards`, then on
  `account_wizards.sudo()`), `_get_asset_style` (`ir.qweb._render`), `create`
  (`@api.model_create_multi` — the sudo super-create and the per-company
  writes), `write`, `action_configure_later`.
- `wizard/account_resequence/partner_merge.rs`:
  `BasePartnerMergeAutomaticWizard` (pure extension of
  `base.partner.merge.automatic.wizard`) — `_get_summable_fields` =
  `super()._get_summable_fields() + ['customer_rank', 'supplier_rank']`.
- `wizard/account_resequence/setup_wizards.rs`: `AccountFinancialYearOp`
  (`account.financial.year.op`) — the 7 fields (the `MONTH_SELECTION` of
  `res.company` copied as the related selection), `_compute_opening_move_posted`,
  `_check_fiscalyear` (the 2020 leap-year date trial → `ValidationError`),
  `_company_fields_to_update`, `_update_company` (the wizard→company field map,
  the sudo branch on `has_group` and the opening-move date shift),
  `create` / `write` (the value move onto the company before the super call)
  and `action_save_onboarding_fiscal_year`; `AccountSetupBankManualConfig`
  (`account.setup.bank.manual.config`, `_inherits` res.partner.bank) — the 6
  fields with the three default lambdas registered as methods,
  `_number_unlinked_journal`, `_onchange_account_number`,
  `create` (the partner/new_journal_name injection), `_onchange_new_journal_related_data`,
  `_compute_linked_journal_id`, `default_linked_journal_id`
  (`search_fetch(['journal_id'])`), `set_linked_journal_id` (create-or-update of
  the journal), `validate`, `_compute_company_id`.
- `wizard/account_resequence/tests.rs`: 28 tests on no-database fixtures
  (`Registry::init` + `Environment::new(Cursor::null(..), SUPERUSER_ID, ..)` +
  cached values) with stand-ins for the cross-unit helpers
  (`account.move._deduce_sequence_number_reset` / `_get_sequence_format_param` /
  `_get_sequence_date_range`, `res.lang.get_installed` / `_get_data`, the base
  `default_get` / `create` of the chains): `ellipsis`, `py_format_str` (the
  monthly and year_range sequence shapes), the four `default_get` checks and
  the pass-through, `_compute_preview_moves` (the ellipsis), `_compute_new_values`
  (the renumbering by name and by date), the validate computes and the
  missing-active-model error, `_merge_aml_vals`, the two reversal-date branches,
  the two fiscal-year constraint cases, the two `_get_unhashed_moves_in_hashed_period_domain`
  shapes and the two `_compute_hash_date` branches, the bank-config create
  injection, and the partner-merge summable fields. One test is
  `#[ignore]`d (see below).

## Not ported (todo!() in code)
- None. Every Python symbol is expressed; the calls into other units go
  through `recs.call(...)` (see "For the integrator" for the contracts they
  rely on).

## Dropped (no Rust equivalent needed)
- `import json` — the port's `Value`/serde_json helpers (`json_loads` /
  `json_dumps`).
- `from odoo.fields import Command, Domain` (secure entries) — the port builds
  the command triples and `odoo_orm::domains::Domain` values directly.
- `from odoo.tools import SQL` — `odoo_tools::sql::SQL::new("MIN(date)")`.
- `_(...)` translation calls — the English texts (translations are data in the
  port); the named substitutions are rendered with `format!` (the
  `%(prefix_info)s` list with `py_repr()`, like Python's `str()`).

## Deviations from the Python behaviour
- Recordsets travelling through the dynamic calls (`recs.call`) are carried as
  ids (contract §14; `False` when empty). The models of those ids are recovered
  from the context where Python carried them in the recordset itself:
  `_get_accrual_lines` / `create_entries` derive the order-line and order
  models from `active_model` (purchase/sale are the only callers), and
  `_get_aml_vals` derives the order model from its `is_purchase` argument.
- The chain dicts of `account.move._get_chain_info` carry `moves`,
  `remaining_moves`, `last_move_hashed` and (as set by
  `_get_chains_to_hash`) `not_hashable_unlocked_moves` as ids and the
  `warnings` set as a list; the domains travel in their legacy list form.
- `_extract_company_layout_vals(vals)` pops the moved fields from the caller's
  dict in Python; the port models that with a mutable helper
  (`extract_company_layout_vals(recs, vals)`) used by `create`/`write`, and the
  registered method runs it on a copy (an override reached through `recs.call`
  cannot mutate the caller's dict).
- `_compute_display_amount` reads `self.preview_data` in Python (a list on a
  multi recordset, which `json.loads` would reject); the port reads it per
  record — identical on the singletons the wizard is used with.
- `list(set(...))` orders (the ignored sequence prefixes of `_compute_warnings`,
  the `move_types` set of `default_get`) keep the first-occurrence order — the
  Python set order is unspecified.
- `_get_unhashed_moves_in_hashed_period_domain` and
  `_get_draft_moves_in_hashed_period_domain` return the domain in its legacy
  list form through the dynamic calls (`Domain::new` reads it back); `Domain.FALSE`
  reads as `[(0, '=', 1)]`, like `list(Domain.FALSE)`.
- `_render_template` / `_render` / `message_post` kwargs carry
  `'o'`/`'company_ids'`/`'body'` as values/ids per the port's RPC conventions.
- The default lambdas without a Python-named method (`default=lambda self:
  self.env.company` and the `num_journals_without_account_*` /
  `new_journal_name` defaults) are registered as `_default_*` methods
  (ORM_DESIGN §13).
- The `MONTH_SELECTION` of `fiscalyear_last_month` is copied from
  `account/models/company.py` (the related field's selection is static there).

## Dependencies added
- None (odoo, odoo-orm, odoo-tools, serde_json, chrono are already in the unit
  crate's manifest; the insertion-ordered groups of `_merge_aml_vals` use a
  `Vec<(String, Vec<Object>)>` because the crate does not depend on `indexmap`).

## For the integrator
- Wire `crates/addons/account/src/wizard/account_resequence.rs` (with its
  `account_resequence/` submodule directory) into the crate's `wizard`
  aggregator; the unit crate compiled it as a root module through an explicit
  `#[path]`, so no `crate::`/`super::` path needs fixing beyond the
  aggregator's `pub mod`.
- Contracts with the other units (dynamic calls, their ports must honour the
  shapes):
  - `account.move._get_chain_info(force_hash=True)` (unit
    account-mdl-account_move*) returns `False` or the dict with
    `previous_hash`, `last_move_hashed` (ids/False), `warnings` (list),
    `moves` (ids), `remaining_moves` (ids).
  - `account.move._hash_moves(force_hash=True, raise_if_gap=False)`,
    `account.move._check_company_domain(company_ids)` (list-form domain),
    `account.move._post(soft)`, `_show_autopost_bills_wizard()`,
    `_reverse_moves(default_values_list=...)`, `_get_html_link()`,
    `_move_dict_to_preview_vals(vals, currency_ids)`.
  - `res.company._get_unreconciled_statement_lines_redirect_action(ids)`,
    `account.journal._show_sequence_holes(list(domain))`,
    `account.journal._get_next_journal_default_code(type, company_ids)`,
    `account.journal._check_company_domain(company_ids)`.
  - `res.users.has_group(xmlid)`, `res.partner.bank._find_or_create_bank_account(...)`,
    `ir.ui.view._render_template(template, values)`,
    `ir.qweb._render(template, values, raise_if_not_found=False)`,
    `onboarding.onboarding.step.action_set_just_done()` /
    `action_validate_step(xmlid)`,
    `account.onboarding*` records through `env.ref`,
    `decimal.precision.precision_get('Product Unit')`,
    `res.currency.is_zero(amount)`, `product.product_tmpl_id.get_product_accounts(fiscal_pos=...)`,
    `purchase.order.line._get_accrual_domain()` (and the sale twin), the
    order-line `amount_to_invoice_at_date` / `accrual_move_ids` /
    `statement_line_ids` / `bank_ids` fields.
  - `ellipsis` is exported for the purchase/sale accrued-orders units
    (`from odoo.addons.account.wizard.accrued_orders import ellipsis`).
- ORM gap hit while testing (not this unit's files), since fixed in the lead's
  commit 2c31d6e9: the nary condition optimizer ended an `in`/`not in` block
  only at another *field*, so `[('journal_id', '!=', False),
  ('journal_id.type', '=', type)]` of `default_linked_journal_id` (the
  `not in` plus the `any` of the same field) reached the set merge and tripped
  its assertion. `test_number_unlinked_journal_counts_on_the_null_cursor`
  runs again on the null cursor (28 passed).
- ORM behaviours relied on that were verified by the tests: `cx.call_super`
  accepts a recordset different from `recs` (the Python
  `super(Class, other_records)` of base_document_layout), `Records::grouped`
  keys by the JSON of the key value (insertion order like the Python dict),
  `sorted_by` is a stable sort with `py_cmp` tuple keys, and a multi-recordset
  field read (`mapped`) returns one value per record (the truthiness of
  `resequence`'s `restrict_mode_hash_table` list).
## Integration pass (account-integration, 2026-12-23)
- Nothing to wire beyond the aggregator; the `_get_chain_info`/`_hash_moves`/
  `_post` contracts are honoured by the move units as documented.
