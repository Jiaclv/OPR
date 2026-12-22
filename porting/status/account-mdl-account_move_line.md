# account-mdl-account_move_line
- Crate: odoo_addon_account (`crates/addons/account/src/models/account_move_line.rs` + `account_move_line/` submodules)
- Source: `odoo/addons/account/models/account_move_line.py` L1-1462 (module-level content + the
  defining part of `AccountMoveLine`: meta, all 101 fields, the 4 `models.Constraint`, the 5
  `models.Index`, and every method whose `def` lies in the range)
- Status: complete for its range (the SQL-computes and view-arch bodies carry `todo!()`,
  listed below)

## Ported
- `account_move_line.rs` (entry): module doc + submodules; `_logger` name constant
  (`LOGGER_NAME`); the `_ignore_tax_lock_date` sentinel (`IGNORE_TAX_LOCK_DATE()`, compared by
  value like `account_move.rs`'s sentinels); `CLASS_INDEXES` (the 5 `models.Index` class
  attributes, kept as data — see For the integrator); `defs()`.
- `account_move_line/model.rs`: the `AccountMoveLine` `ModelDef` — `ModelMeta::new("account.move.line")`
  with `_inherit` (4 mixins), `_description`, `_order`, `_check_company_auto` and the 4 SQL
  constraints; all 101 fields of L41-547 in Python order (related selections written as
  `selection(&[])` — the selection comes from the related field at setup, as the committed
  account_move_2 units do); the registration of all 41 methods of L577-1462 with their
  `@api.model` / `@api.depends` / `@api.depends_context` flags.
- `account_move_line/helpers.rs`: `ids_of_value`, `rec_ids_value`, `call_value`, `call_recs`,
  `ids_list_value_of`, `origin_id_of`, `m2o_id_value`, and the dynamic-dispatch wrappers
  `is_sale_document` / `is_purchase_document` / `is_invoice` (their `def` lies after L1462).
- `account_move_line/views.rs`: `get_views` (toolbar cleanup of the payment list view),
  `_get_view` (super + `todo!` for the lxml arch part), `formatted_read_group` (the
  `(0, "Local Gaap")` journal-group rewrite).
- `account_move_line/computes.rs`: `_compute_display_type` (through
  `env.cache().contains(record, field)`), `_compute_partner_id`, `_compute_currency_id`,
  `_compute_name` (+ the `get_name` closure, `term_by_move` grouping with
  `sorted_by(date_maturity or date.max)`), `_compute_label`, `_inverse_label`,
  `_compute_account_id` (the previous/fallback account query + property lookups +
  `map_account` + the product-lines branch), `_search_account_id` (typed `_search` of
  `account.account` with sudo; the `Query`/`SQL` isinstance branch is unreachable in the port),
  `_compute_is_storno`, `_compute_balance`, `_compute_debit_credit` (+ pure
  `debit_credit_of`), `_compute_currency_rate`, `_compute_same_currency`,
  `_compute_amount_currency`.
- `account_move_line/computes_residual.rs`: `_compute_consolidation_rate` (`_search` +
  `env.execute_query` + `query.table().get_field_sql`), `_compute_cumulated_balance` (+
  `_get_domain_information` as the pure `get_domain_information`, `_read_group`, the
  reversed `compute_fiscalyear_dates` loop), `_search_open_on_date`, `_compute_residual_at_date`,
  `_compute_amount_residual` (the partial-reconcile UNION ALL query, `currency.round/is_zero`).
- `account_move_line/computes_invoice.rs`: `_compute_allowed_uom_ids`,
  `_compute_product_uom_id`, `_compute_quantity`, `_compute_sequence` (+ pure `sequence_of`),
  `_compute_totals`, `_compute_price_unit`, `_compute_tax_ids`, `_get_computed_taxes`,
  `_get_default_taxes_on_vat_disabled`, `_compute_discount_allocation_key`,
  `_compute_discount_allocation_needed` (+ the `_get_discount_before_rounding` closure),
  `_compute_epd_key` (with the `(6, 0, ids)` Command.set triples).
- `account_move_line/sql_computes.rs`: `_compute_sql_consolidation_rate` (context prologue +
  `todo!` at the alias/join step), `_compute_sql_debit_converted`,
  `_compute_sql_credit_converted`, `_compute_sql_balance_converted`,
  `_join_partial_summary_query` as the typed `join_partial_summary_query` on a real
  `TableSQL` (kept for the integrator), `_compute_sql_residual_at_date`,
  `_compute_sql_residual_currency_at_date` (the no-`recon_limit` half is real SQL; the
  join half is `todo!`).
- `account_move_line/tests.rs`: meta/constraints, the 101 fields in Python order with
  parameter spot checks (incl. the display_type selection), the 41 method registrations with
  their decorators, `sequence_of`, `debit_credit_of`, `get_domain_information`, and
  fixture-based dynamic calls (`_search_open_on_date`, `_search_account_id` with a list
  value) plus `join_partial_summary_query` on a detached environment.

## Not ported (todo!() in code)
- `_get_view` — the lxml part (`arch.xpath("//filter[@name='no_st_line_id']")`, the
  `E.filter`/`E.separator` builders, the journal-group filters) (account_move_line.py:590).
  The port has no lxml; the `_get_view` arch contract is defined by the web addon's
  `Base._get_view` (unit web-base-1). The `super()` call runs; the search-view rewrite is the
  gap.
- `_compute_sql_consolidation_rate` — from the alias building on (account_move_line.py:910):
  `table._make_alias(...)`, `table._query.add_join(...)` and the `cta_alias` join mutate the
  caller's `Query` through a TableSQL object, which the dynamic-call convention does not
  carry (and the field has no `compute_sql` slot anyway). The context/rates prologue is
  ported.
- `_compute_sql_residual_at_date` / `_compute_sql_residual_currency_at_date` — the
  `recon_limit` branch (account_move_line.py:1126/1137): same reason; the typed
  `join_partial_summary_query` helper is fully ported and tested for the integrator.

## Dropped (no Rust equivalent needed)
- imports (`logging`, `re`, `collections`, `contextlib`, `lxml.builder`, `date`) — machinery
  of the Python module; `re`/`date` are unused in this range.
- `_ignore_tax_lock_date`'s object identity — replaced by a marker `Value` compared with
  Python equality (same convention as `account_move.rs`'s `EMPTY`/`BYPASS_LOCK_CHECK`).
- `clean_action` import (account_move_line.py:16) — first used at L4134 (sibling unit).
- `frozendict` — the discount-allocation keys are stored as plain JSON objects / list-of-pairs
  values (the Python `list(dict.items())` shape is kept for `discount_allocation_needed`).
- the `(Query, SQL)` isinstance branch of `_search_account_id` (account_move_line.py:819-821)
  — a dynamic `Value` cannot carry a `Query`/`SQL` object; unreachable in the port.

## Deviations from the Python behaviour
- `compute_sql=` fields (`consolidation_debit/credit/balance`, `residual_at_date`,
  `residual_currency_at_date`, `payment_date`): `FieldDef` has no `compute_sql` slot (SQL
  computed fields were dropped in the ORM port — see `models_read.rs`), so the parameter is
  not carried; the `compute_sql` methods are registered for parity. Consequently
  `_compute_consolidation_rate` and `_compute_residual_at_date` build their
  `query.table.<field>` terms with `TableSQL::get_field_sql`, which fails at run time for a
  non-stored field ("Cannot convert … to SQL because it is not stored") until the ORM grows a
  compute_sql slot.
- `_compute_totals` / `_get_discount_before_rounding`: Python mutates the `base_line` dict in
  place through `_add_tax_details_in_base_line` / `_round_base_lines_tax_details`; a dynamic
  call copies the value, so the port keeps the returned dict when the account.tax unit
  returns one and the previous one otherwise (`call_value_or`). The account.tax units must
  return the updated base line (cross-unit contract, see For the integrator).
- `_compute_cumulated_balance` reads the optimized domain through `Domain::iter_legacy()`
  (Python iterates the Domain list itself); `res['views']['list']['id']` missing yields
  "not the payment list view" instead of Python's KeyError.
- Division by `line.currency_rate` in `_compute_discount_allocation_needed` uses IEEE f64
  semantics (inf) where Python would raise ZeroDivisionError on 0.0.
- Dict keys of the discount-allocation maps are the JSON forms of the Python tuples /
  frozendicts (`Value` is not `Hash`).

## Dependencies added
- none (the unit crate already carries `odoo`, `odoo-tools`, `chrono`, `serde_json`).

## For the integrator
- The 5 `models.Index` class attributes are kept as data in `account_move_line.rs::CLASS_INDEXES`
  (`(attribute name, definition, unique)`; SQL index name = `{table}_{attribute name}`):
  register them with the schema setup once `ModelMeta`/`collect_table_objects` carries index
  table objects (same pattern as `account_move_2.rs::CLASS_INDEXES`).
- `_explanation` ("An individual line item within an account.move. …") and
  `_rec_names_search = ('name', 'move_id', 'product_id')` have no `ModelMeta` slot yet —
  add them when the registry carries them (same gap as `account_move`).
- `tracking=True` on `account_id`, `name`, `balance`, `tax_ids`, `tax_tag_ids`,
  `date_maturity` has no `FieldDef` parameter (mail.track.mixin machinery).
- `_get_view` needs the web addon's `Base._get_view` contract (unit web-base-1) to finish the
  lxml part; the sibling units of account.move (`_get_lang` at account_move.py:8255,
  `_prepare_product_base_line_for_taxes_computation` at :1683, `is_entry` at :7411,
  `_get_discount_allocation_account` at :7858) and of account.move.line (`_compute_epd_needed`,
  `_compute_term_key`, `_compute_payment_date`, `_compute_exchange_move`,
  `_compute_sql_payment_date`, `_compute_reconciled_lines_ids`,
  `_compute_reconciled_lines_excluding_exchange_diff_ids`, `_compute_parent_id`,
  `_compute_no_followup`, `_search_payment_date`, the inverses `_inverse_account_id`,
  `_inverse_partner_id`, `_inverse_product_id`, `_inverse_amount_currency`, `_inverse_debit`,
  `_inverse_credit`, `_inverse_analytic_distribution`, `_inverse_reconciled_lines_ids`,
  `_inverse_no_followup`, `_compute_has_invalid_analytics`) are dynamic calls — nothing to
  change at integration beyond the units existing.
- The account.tax units should make `_add_tax_details_in_base_line` /
  `_round_base_lines_tax_details` return the updated base line(s) so the in-place dict
  mutation survives the dynamic-call boundary (see Deviations).
- Possible cross-unit bug to review: `account_move_2/sql_computes.rs`
  `_compute_sql_sanitize_payment_reference` passes a rendered SQL term through
  `SQL::format_named`, which quotes it as a string literal; the same pitfall was avoided here
  by rewriting `_join_partial_summary_query` positionally with `SqlArg::Sql`.
