# account-mdl-account_tax_3
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: `addons/account/models/account_tax.py` lines 1551-3053
- Status: complete (21 of 21 methods ported; 2 registered methods carry `todo!()` for a
  callable parameter that cannot cross the dynamic-call boundary — the logic itself is
  ported as local helpers)

## Ported
- `account_tax_3.rs` (entry): the pure `_inherit = 'account.tax'` extension
  (`ModelMeta::extending`, `model.rs`), `defs()`, and the shared helpers of the unit:
  the dynamic-call shapes (`ids_value` / `ids_of_value` / `rec_ids_value` / `call_value`),
  `int_ids_of_value` / `ids_list_value` / `m2o_id_of` / `union_ids_values` / `command_triple`,
  the dict navigation (`req_object(_mut)` / `req_slice(_mut)` / `req_value` / `req_f64` /
  `f64_of` / `tax_details_of(_mut)` / `taxes_data_of(_mut)` / `set_taxes_data`),
  `OrderedMap<V>` (the insertion-ordered `String -> V` map standing for the Python dicts
  keyed by grouping keys — `indexmap` is not a crate dependency),
  `dumps_sorted_ascii` (canonical JSON, sorted keys, `ensure_ascii=True`),
  `py_round3` (Python 3's builtin `round`, ties to even — `odoo_tools::float_utils::round`
  is the Python 2 shim), `precision_rounding_of` (`float(f"1e-{digits}")` parsed), the
  currency dispatch helpers (`currency_recs` / `currency_round` / `currency_is_zero` /
  `currency_decimal_places`). 6 entry tests.
- `account_tax_3/base_lines.rs` (Python L1551-1745): `_turn_base_lines_is_refund_flag_off`
  (dispatches to `_turn_base_line_is_refund_flag_off`, unit account-mdl-account_tax_2),
  `_get_base_line_field_value_from_record` (+ the internal `Fallback` / record / `_origin`
  machinery), `_prepare_base_line_for_taxes_computation`, `_prepare_tax_line_for_taxes_computation`.
- `account_tax_3/tax_details.rs` (Python L1747-1833): `_add_tax_details_in_base_line`,
  `_add_tax_details_in_base_lines` (the `_get_tax_details` dispatch belongs to unit
  account-mdl-account_tax_2).
- `account_tax_3/rounding.rs` (Python L1835-2332): `_normalize_target_factors`,
  `_distribute_delta_amount_smoothly`, `_round_tax_details_tax_amounts`,
  `_round_tax_details_base_lines`, `_round_tax_details_tax_amounts_from_tax_lines`,
  `_round_base_lines_tax_details` — the registered `method!` wrappers over the native
  bodies (`normalize_target_factors` / `distribute_delta_amount_smoothly` / the three
  rounders over `&mut [Value]`), the docstring examples kept in the doc comments.
- `account_tax_3/grouping_keys.rs` (Python L2334-2404): `_prepare_base_line_grouping_key`,
  `_prepare_base_line_tax_repartition_grouping_key`, `_prepare_tax_line_repartition_grouping_key`
  (the `Command.set` triples as `Value::Tuple([6, 0, ids])`).
- `account_tax_3/accounting_data.rs` (Python L2406-2553): `_add_accounting_data_to_base_line_tax_details`,
  `_add_accounting_data_in_base_lines_tax_details` (the repartition-line selection, the
  `tax_reps_data` amounts and delta distribution, the subsequent taxes/tags of the reversed
  pass, the grouping keys per repartition line).
- `account_tax_3/aggregate.rs` (Python L2559-2758): `_aggregate_base_line_tax_details`,
  `_aggregate_base_lines_tax_details`, `_aggregate_base_lines_aggregated_values` — the two
  former as `todo!()` stubs (see Not ported), the aggregation logic running as the local
  helpers `aggregate_base_line_tax_details` / `aggregate_base_lines_tax_details` /
  `aggregate_base_lines_aggregated_values`, driven by the `Grouping` enum of the five
  grouping functions the range defines.
- `account_tax_3/tax_totals.rs` (Python L2764-3053): `_get_tax_totals_summary` — the global
  values, the per-tax-group aggregation and ordering, the display base amounts (fixed /
  division cases), the subtotals, the three cash-rounding branches (lines, add_invoice_line,
  biggest_tax), the untaxed subtraction and `same_tax_base`, the non-deductible lines, the
  total amounts.
- `account_tax_3/tests.rs`: the fixture registry (`Registry::init` + `Environment::null_cursor`,
  with the per-field `setup_attrs` — the cache keys values by `(model, field)`) and the
  stand-ins of the sibling-unit methods (`_turn_base_line_is_refund_flag_off` echo,
  `_import_base_line_extra_tax_data` → `{}`, `_get_tax_details` reduced to one 23%
  price-excluded percent tax, `res.currency.round` / `is_zero`, `ir.default`,
  `_get_aml_target_tax_account`). 26 tests: registration table, the target-factor
  distribution (docstring example, negatives, edge cases), the base-line preparation and
  record/dict fallbacks, the grouping keys (Command triples, `__keep_zero_line`), the
  document aggregation, `_add_tax_details_in_base_line` (rate division, round_per_line,
  non-deductible reverse-charge filter), `_round_base_lines_tax_details` (the 12.12/23%
  docstring scenario: the raw rounding, the -0.01 tax delta and +0.01 base delta
  distributed on the first line, the manual tax amounts) and `_get_tax_totals_summary`
  (single group, empty base lines, cash rounding biggest_tax / lines).

## Not ported (todo!() in code)
- `_aggregate_base_line_tax_details` — the `grouping_function` argument is a callable,
  which has no `Value` representation (contract §13); the aggregation logic runs as the
  local helper `aggregate_base_line_tax_details`, driven by the `Grouping` enum
  (account_tax.py:2560).
- `_aggregate_base_lines_tax_details` — same (account_tax.py:2697). In-tree callers pass
  their own local closures; the port's in-range consumers call the local helpers directly.

## Dropped (no Rust equivalent needed)
- The `countries` set built in `_add_accounting_data_to_base_line_tax_details`
  (account_tax.py:2441-2442) — dead local, Python never reads it back.
- The dead store of `cash_rounding_base_amount_{currency,}` in the "Failed to apply the
  cash rounding" branch (account_tax.py:3006-3007) — Python re-reads both from the
  summary right after; the port only keeps the re-read.

## Deviations from the Python behaviour
- The base lines / tax lines are Python dicts; the port carries them as `Value` objects,
  the recordsets inside them as ids (contract §14: a stored id as `Int`/list, a record
  under construction as the `__new_id__` object, an empty recordset as `False`).
- Python mutates the base line dicts in place; the port cannot (a `Value` is owned), so
  every mutating method returns the updated base line(s) —
  `_add_tax_details_in_base_line(_s)`, the four `_round_tax_details_*`,
  `_add_accounting_data_to_base_line_tax_details` and
  `_add_accounting_data_in_base_lines_tax_details` (Python returns `None`).
- The recordset `record` of the base-line preparation is browsed on `account.move.line`
  (every in-tree caller passes an account.move.line; a foreign-model recordset — e.g.
  sale.order.line — would read the wrong fields). A falsy record takes the fallback,
  where Python reads the falsy fields of the (empty) recordset — visible only for scalar
  fallbacks, which break Python's downstream arithmetic anyway.
- The registered `_get_base_line_field_value_from_record` applies no `_origin`
  normalization (the fallback travels through the dynamic call as a flat value; only the
  internal `Fallback::Recordset` fallbacks apply it, as Python's
  `isinstance(fallback, models.Model)` does).
- The grouping keys (dicts, recordsets, `True`) hash by their canonical JSON
  (`dumps_sorted_ascii`); Python's `True == 1` dict-key collision is not reproduced.
- Python returns `{grouping_key: values}` dicts; a dynamic call cannot carry non-string
  keys, so the registered `_aggregate_base_lines_aggregated_values` keys its result by
  the canonical JSON of each key and keeps the key value inside the values dict
  (`grouping_key`), with `base_line_x_taxes_data` as `[base_line, taxes_data]` pairs.
- `_normalize_target_factors` returns `plus_factors` / `neg_factors` as `[index, factor]`
  arrays (Python tuples).
- The five grouping functions of the range are Python local closures; the port dispatches
  on the `Grouping` enum and the rounders / summary call the local aggregation helpers
  directly — extensions cannot override the aggregation through the ORM (same note as
  account_move_3's `_get_duplicate_ref_sql_conditions`).
- The distributed amounts are written back through index paths into
  `base_line['tax_details']['taxes_data']` / the aggregated entries (the port's stand-in
  for Python's dict aliasing).
- Missing dict keys raise internal errors carrying Python's `KeyError` message; a `None`
  amount used in arithmetic raises the `TypeError` message (e.g. the
  `tax_amount_currency` of a base line that never went through `_round_base_lines_tax_details`).
- An unknown `mode` of `_round_tax_details_tax_amounts` raises an internal error (Python
  hits the unbound-local `NameError` of the next statement).
- `py_round3` / `precision_rounding_of` / `dumps_sorted_ascii` / `OrderedMap` /
  `command_triple` are local transcriptions (units cannot reference each other) — see
  For the integrator.

## Dependencies added
- None.

## For the integrator
- Replace the two `todo!()` registered aggregators if a caller must pass a grouping
  callable through the dynamic dispatch; the local helpers
  (`account_tax_3::aggregate::aggregate_base_lines_tax_details` with the `Grouping` enum)
  cover every in-tree use. In particular the local stub
  `account_move_5::taxes::aggregate_base_lines_tax_details` (unit
  account-mdl-account_move_5) should now be rewired onto this unit's helpers — its
  consumers expect a list of `[base_line, {grouping_key_json: values}]` pairs, which the
  registered `_aggregate_base_lines_aggregated_values` produces.
- Cross-unit contracts this unit relies on (all dynamic calls):
  - `_get_tax_details` (unit account-mdl-account_tax_2, account_tax.py:1142) must return
    `{total_excluded, total_included, taxes_data}` with each tax_data carrying
    `tax` / `taxes` / `group` / `batch` as record IDS, `tax_amount`, `base_amount`,
    `price_include`, `original_price_include`, `is_reverse_charge`;
  - `_turn_base_line_is_refund_flag_off` (unit account-mdl-account_tax_2,
    account_tax.py:1512) takes and returns a base line dict;
  - `_import_base_line_extra_tax_data` (unit account-mdl-account_tax_2,
    account_tax.py:1434) takes the base line dict and the `extra_tax_data` value and
    returns the values to merge;
  - `account.tax.repartition.line._get_aml_target_tax_account` (account_tax.py:5304, the
    `AccountTaxRepartitionLine` class — unit of `account_tax_4`/`account_tax_5`) is called
    with `force_caba_exigibility` and read back as ids.
- The mutating methods return the updated dicts (see Deviations); unit
  account-mdl-account_move_line's `computes_invoice.rs` already consumes the returns of
  `_add_tax_details_in_base_line` / `_round_base_lines_tax_details`; the other callers
  (`account_move_3`, `account_move_5`, `account_move_line_*`, unit
  account-mdl-account_tax_4's `_prepare_tax_lines` consuming
  `_prepare_*_grouping_key` / the `tax_reps_data` / `__keep_zero_line` shapes) must do
  the same.
- Dedupe the local transcriptions across the account units once merged:
  `dumps_sorted_ascii` (identical in account_move_5), `command_triple` /
  `ids_of_value` / `rec_ids_value` / `call_value` (account_partial_reconcile.rs),
  `py_round3` (a shared Python 3 `round` in odoo-tools would be cleaner), `OrderedMap`
  (or add `indexmap` to the crate and drop it).
- The tax-line grouping keys carry `Command.set` triples as `Value::Tuple([6, 0, ids])`
  (account_partial_reconcile.rs's convention; `account_move_line_2` uses
  `Value::from_vec([6, 0, ids])` — pick one for the crate).
## Integration pass (account-integration, 2026-12-23)
- The `Grouping` enum gained `TaxDetails` (the `tax_details_grouping_function`
  of account_move.py:5252 without a generator) and `TaxIdStr` (the
  `grouping_function_tax` of account_tax.py:3624/:4465); the aggregation
  helpers are `pub(crate)` and `pairs_to_value` produces the
  `[base_line, {grouping_key_json: values}]` wire shape.
- Consumers wired at the integration: `account_move_5::taxes` and
  `account_tax_4::util::aggregate_values_per_grouping_key` /
  `account_tax_5::aggregate_base_lines_tax_details`.
- The two registered aggregators stay `todo!` (contract Â§13).
