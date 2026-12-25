# account-mdl-account_tax_4
- Crate: odoo-addon-account (`crates/addons/account`)
- Source: addons/account/models/account_tax.py L3055-4539 — the tail of the
  `AccountTax` class: a pure `_inherit = 'account.tax'` extension block (no
  field of its own; every `def` in the range): the tax-lines generation, the
  advanced lines manipulation helpers, the global-discount / down-payment
  preparation, the dispatching of lines and the EDI helpers
- Status: partial (24/24 symbols registered and ported; the Python callables
  and the `_aggregate_base_lines_tax_details` bridge are `todo!()` seams —
  12 sites, listed below — everything else is complete and tested)

## Ported
- `models/account_tax_4.rs`: the `AccountTaxPart4` `ModelDef`
  (`ModelMeta::extending(&["account.tax"])`, empty `fields()`, all 24 methods
  registered in Python order with their `@api.model` flags — every method of
  the range is `@api.model` except `_can_be_discounted`) + `defs()` + the unit
  tests (27 `#[test]`/`#[tokio::test]`: the pure-extension meta, no fields,
  registration order/length/uniqueness, `@api.model` flags, and the behaviour
  tests listed per module below, on a fixture `account.tax` class with the
  stubs of the not-yet-ported units (`Registry::init` + `Cursor::null`
  environment, cache seeding).
- `models/account_tax_4/util.rs`: the shared helpers — `db_id`/`id_value`/
  `recs_of_value`/`company_recs`/`company_currency` (record ids as `Value`s,
  the ids convention of the base-line dicts), the currency operations
  (`currency_round`/`currency_is_zero`/`currency_rounding`/
  `currency_decimal_places` through the dynamic call on `res.currency`), the
  call shorthands (`ret_value`/`ret_f64`/`ret_bool`/`call_value`/`call_bool`),
  `required`, the base-line dict accessors with Python semantics
  (`as_obj`/`as_obj_mut`/`req`/`opt`/`req_float`/`req_list`/`value_list`/
  `add_field`/`set_field`/`add_obj_field` — a missing key is a `KeyError`
  internal error), `map_key` (the canonical JSON standing for a `frozendict`
  or a recordset mapping key), `ids_of_value`/`ids_contains`/`str_of_id`
  (Python `str(tax.id)`, `"False"` for an empty recordset), `index_factor`
  (the `plus_factors` pairs), `mutator_list` (the mutator convention check)
  and the two seams: the `AggregateGrouping` enum + the
  `aggregate_values_per_grouping_key` bridge (todo, see below) and the
  `Exclude` rule + `is_excluded` (`dispatch_exclude_function` of
  account_tax.py:3855/:3924).
- `models/account_tax_4/tax_lines.rs` (L3055-3190):
  `_exclude_tax_groups_from_tax_totals_summary` (the full `+=`/`-=` arithmetic,
  the excluded group wrapped into the base amounts, empty subtotals dropped,
  `copy.deepcopy` as the owned clone — tested), `_prepare_tax_lines` in full
  (the defaultdict over the `tax_reps_data` grouping keys with the
  `manual_tax_line_name` / `tax.name` default, `Command.set` tags, the
  zero-amount filter reading `__keep_zero_line` and
  `res.currency.is_zero`/`company.currency_id.is_zero`, the stripped-key
  rebuild, the update/delete/add split through
  `_prepare_tax_line_repartition_grouping_key` — tested, including the
  update-vs-delete matching).
- `models/account_tax_4/helpers.rs` (L3196-3301): `_can_be_discounted`
  (`amount_type not in ('fixed', 'code')` — tested), `_merge_tax_details` in
  full (the 10 summed fields, the per-tax aggregation, the base shift of the
  taxes missing from the second details — tested), the impl of
  `_fix_base_lines_tax_details_on_manual_tax_amounts` (in-place
  `manual_total_excluded_*` / `manual_tax_amounts`, the reverse-charge skip,
  the `str(tax.id)` keys — tested; the callable `filter_function` is a seam).
- `models/account_tax_4/split.rs` (L3303-3466): `_split_tax_data`
  (`_normalize_target_factors` through the dynamic call, the raw amounts
  scaled by the factors, the rounded amounts distributed by
  `_distribute_delta_amount_smoothly` per currency — tested for conservation),
  `_split_tax_details` (the raw distribution, the `taxes_data` re-splitting,
  the rounded `total_excluded` distribution, `total_included` recomputed per
  piece — tested for conservation), `_split_base_line` (the per-factor
  `_prepare_base_line_for_taxes_computation` call with the
  `populate_function` kwargs — tested; the callable `populate_function` is a
  seam).
- `models/account_tax_4/reduce.rs` (L3468-3857): the impl of
  `_reduce_base_lines_with_grouping_function` (the discount factor /
  quantity-removal, the grouping by `tax_ids` + the callable extras, the
  `_merge_tax_details` aggregation, the zero-line removal through
  `currency_id.is_zero`, the analytic-distribution aggregation
  `((1000 * 1) + (-100 * 0.5)) / (1000 - 100) = 105.5556 %` — tested);
  `_reduce_base_lines_to_target_amount` in full except the aggregation calls
  (the `fixed`/`percent` expected totals, `expected_tax_amounts`,
  `_reduce_base_lines_with_grouping_function`, the price-unit reduction,
  `_add_tax_details_in_base_lines`/`_round_base_lines_tax_details` through the
  mutator convention, the stable sort on
  `(bool(special_type), -total_excluded_currency)`, the per-tax and per-base
  delta distribution through `_distribute_delta_amount_smoothly`, the
  `price_unit` += delta tail); the impl of `_partition_base_lines_taxes`
  (concat recordsets as ids, `has_taxes_to_exclude` — tested through the
  `Exclude::NotDiscountable` rule); the impl of
  `_prepare_discountable_base_lines` (the dispatch into
  `_dispatch_taxes_into_new_base_lines`).
- `models/account_tax_4/discount.rs` (L3863-3966): `_prepare_global_discount_lines`,
  `_prepare_base_lines_for_down_payment`, `_prepare_down_payment_lines` — the
  bodies (discountable → `_reduce_base_lines_to_target_amount` with
  `amount=-amount` for the discount → `_fix_base_lines_tax_details_on_manual_tax_amounts`)
  are ported and tested on the empty-input paths; the callable
  `grouping_function`/`exclude_function` parameters are seams.
- `models/account_tax_4/dispatch.rs` (L3972-4375): the impl of
  `_dispatch_taxes_into_new_base_lines` (the partition / `to_process` worklist,
  the next-split search, the first/second tax details with the included
  recomputations, the `_split_tax_data` of the tax-dependent remaining taxes,
  the price-included removal from `first_price_unit`, the two
  `_prepare_base_line_for_taxes_computation` calls with
  `_removed_tax_data`, the `removed_taxes_data_base_lines` wrap-up),
  `_turn_removed_taxes_into_new_base_lines` (the gather + reduce),
  `_dispatch_global_discount_lines` in full (the taxes filtered by
  `_can_be_discounted`, the recordset-keyed mapping, the split of the discount
  lines across the base lines, the identity filter — tested),
  `_squash_global_discount_lines` (the merge + the manual-amounts fix on the
  lines with sub lines — tested), `_dispatch_return_of_merchandise_lines` in
  full (the +/- mapping keyed by the frozendict, the stable sorts, the
  quantity-matching worklist with the refetch semantics of the Python, the
  `populate_function` closure, the split per negative line — tested),
  `_squash_return_of_merchandise_lines` (the merge + quantity +=
  + the manual-amounts fix — tested).
- `models/account_tax_4/edi.rs` (L4381-4539): `_get_delta_amount_to_reach_target`
  in full (the tolerance bounds via `float_round` HALF-UP, the currency
  `rounding` vs `target_amount_precision_digits` — tested, hand-computed
  expectations), `_round_raw_total_excluded` (the rounding loop is ported and
  tested; the strict-tolerance tail goes through the aggregation bridge),
  `_get_gross_total_without_tax` in full (the discount-factor reversion, the
  price_unit × quantity / rate fallbacks, the distributed global discount
  removal, `precision_digits` — tested).

## Not ported (todo!() in code)
- `util.rs` `aggregate_values_per_grouping_key` — the bridge to
  `_aggregate_base_lines_tax_details` + `_aggregate_base_lines_aggregated_values`
  (unit account_tax_3, account_tax.py:2697-2758): the Python passes a local
  callable grouping function which cannot travel through the dynamic-call
  convention. The two functions of this range are carried as
  `AggregateGrouping::Total` (`grouping_function_total`, account_tax.py:3609)
  and `AggregateGrouping::TaxIdStr` (`grouping_function_tax`, :3624). The 5
  call sites: account_tax.py:3612/:3627/:3698/:3769 (in
  `_reduce_base_lines_to_target_amount`) and :4468 (the strict-tolerance tail
  of `_round_raw_total_excluded` — the non-strict part of that method is
  ported and tested).
- The Python callables of the signatures, accepted only as `None` by the
  registered methods (a truthy value hits the seam):
  - `_fix_base_lines_tax_details_on_manual_tax_amounts` → `filter_function`
    (account_tax.py:3293; point_of_sale calls it without one — works),
  - `_split_base_line` → `populate_function` (:3464; the internal caller
    `_dispatch_return_of_merchandise_lines` uses the impl with its closure),
  - `_reduce_base_lines_with_grouping_function` → `grouping_function` /
    `aggregate_function` / `filter_function` (:3469; point_of_sale passes
    two of them),
  - `_reduce_base_lines_to_target_amount` → `grouping_function` /
    `aggregate_function` (:3577),
  - `_partition_base_lines_taxes` → required `partition_function` (:3809 —
    the registered body is a plain todo; the internal caller
    `_dispatch_taxes_into_new_base_lines` uses the impl),
  - `_prepare_discountable_base_lines` → `exclude_function` (:3850),
  - `_prepare_global_discount_lines` → `grouping_function` (:3883;
    pos_urban_piper passes one),
  - `_prepare_base_lines_for_down_payment` → `exclude_function` (:3919),
  - `_prepare_down_payment_lines` → `grouping_function` (:3948),
  - `_dispatch_taxes_into_new_base_lines` → required `exclude_function`
    (:3973 — the registered body is a plain todo; the internal callers use
    the impl),
  - `_turn_removed_taxes_into_new_base_lines` → `grouping_function` /
    `aggregate_function` (:4144).

## Dropped (no Rust equivalent needed)
- `copy.deepcopy(tax_totals)` — the owned clone of the `Value`.
- `frozendict` — the canonical JSON text of the dict as the mapping key
  (`util::map_key`), insertion order kept.
- `defaultdict` — insertion-ordered `Vec<(K, V)>` with an upsert at the call
  sites.
- `math.pow(10, -digits)` — `10f64.powi(-(digits) as i32)`.
- `math`/`itertools` imports of the Python file — `std`/`odoo_tools` equivalents.
- The `document_tax_mode` parameter of `_reduce_base_lines_to_target_amount`
  is bound but unused — the Python body never reads it either.

## Deviations from the Python behaviour
- **Representation contract for the base-line / tax-data dicts** (documented
  in the module docs of `account_tax_4.rs` and `util.rs`): a recordset inside
  a dict is its id(s) in the RPC shape of a field read — a singleton
  recordset is `Value::Int` (or `Value::Bool(false)` when empty), an x2many
  recordset a list of ids; a dict used as a mapping key (`frozendict`, a
  recordset key like `discount_data_per_taxes[taxes]`) is its canonical JSON
  text.
- **Mutator convention**: the Python methods that mutate the base lines in
  place and return `None` (`_fix_base_lines_tax_details_on_manual_tax_amounts`,
  `_squash_global_discount_lines`, `_squash_return_of_merchandise_lines`,
  `_round_raw_total_excluded`) return the mutated list in the port, so that
  cross-unit callers can keep the data flowing (the Python's in-place
  aliasing cannot cross the dynamic-call boundary). `util::mutator_list`
  fails loudly when the callee does not honour the convention. The internal
  callers mutate in place through the `*_impl` functions, like the Python.
- The Python's dict aliasing (`target_factors` entries carrying
  `'base_line'`/`'tax_data'`/`'tax_details'` references that the distribution
  mutates through) is expressed with positions into the local `Vec<Value>` +
  factor-only dicts — the distributors read only `target_factor['factor']`
  (verified against `_normalize_target_factors` /
  `_distribute_delta_amount_smoothly` / the `populate_function` of the
  callers).
- `_dispatch_global_discount_lines` / `_dispatch_return_of_merchandise_lines`:
  `x not in dispatched_neg_base_lines` is by identity (the port keeps the
  same objects as positions); the Python compares dicts by equality, but the
  objects filtered are the very ones appended, so the semantics match.
- The mutation-heavy loops read `base_line['quantity']` from a snapshot in
  `_dispatch_return_of_merchandise_lines` — nothing mutates `quantity` during
  the dispatch, so it equals the Python's lazy reads.
- `str(tax.id)` of an empty recordset is `"False"` (`util::str_of_id`), like
  Python's `str(False)`; `tax_group['id'] in ids_to_exclude` with a non-id
  key is `False` (Python's set membership on a hashable of another type).
- The float sums (`2.1 + 1.05 = 3.1500000000000004`) carry Python's IEEE-754
  behaviour; the tests compare with tolerances where the Python sums are
  inexact.
- `_prepare_tax_lines`: the tax-line grouping keys are looked up against the
  rebuilt (stripped) mapping — the `__`-prefixed entries of the tax line key
  are dropped for the comparison while the update tuple keeps the full key
  (the Python compares the frozendicts the same way, through the rebuilt
  stripped keys).

## Dependencies added
- (none — the unit uses only the crate's existing deps: odoo, odoo-tools,
  odoo-orm)

## For the integrator
- Wire `util::aggregate_values_per_grouping_key` to unit account_tax_3's port
  of `_aggregate_base_lines_tax_details` + `_aggregate_base_lines_aggregated_values`:
  the grouping functions needed by this range are
  `AggregateGrouping::Total` (returns `True` for every (base_line, tax_data) —
  one key) and `AggregateGrouping::TaxIdStr`
  (`str(tax_data['tax'].id) if tax_data else None`). Unit account_tax_3's
  internal `Grouping` enum + `grouping_key_of` helper
  (`account_tax_3/aggregate.rs`) has the right shape; the per-key values this
  range reads are `total_excluded[_currency]`, `tax_amount[_currency]`,
  `base_amount[_currency]`.
- The mutator convention must be honoured by unit account_tax_3's
  `_add_tax_details_in_base_lines` / `_round_base_lines_tax_details` (they
  must return the mutated base lines — `util::mutator_list` fails loudly
  otherwise), and by the future ports calling
  `_fix_base_lines_tax_details_on_manual_tax_amounts` /
  `_squash_global_discount_lines` / `_squash_return_of_merchandise_lines` /
  `_round_raw_total_excluded` (point_of_sale, pos_urban_piper): they must use
  the returned list.
- Cross-unit dynamic calls relied upon (work once the units are registered):
  `_normalize_target_factors`, `_distribute_delta_amount_smoothly`,
  `_prepare_base_line_for_taxes_computation`,
  `_prepare_tax_line_repartition_grouping_key` (unit account_tax_3),
  `_is_price_included` (unit account_tax_2), `res.currency.round`/`is_zero`
  (unit base-res-currency). The base-line dict shapes must follow the ids
  convention of the module docs — unit account_tax_3 builds those dicts
  (`_prepare_base_line_for_taxes_computation`,
  `_add_accounting_data_to_base_line_tax_details`).
- The test fixtures duplicate the pure-math helpers of unit account_tax_3
  (`_normalize_target_factors` account_tax.py:1836-1870,
  `_distribute_delta_amount_smoothly` :1873-1938), a minimal
  `_prepare_base_line_for_taxes_computation`, a
  `_prepare_tax_line_repartition_grouping_key` reading the tax line's
  'grouping_key', a `_is_price_included` reading `price_include`, and
  `res.currency` `round`/`is_zero` (res_currency.py:81/:95) — replace them by
  registering the real units in the fixture when they land (they are
  `#[cfg(test)]`-only and marked as fixtures).
- Callers that pass Python callables (pos_urban_piper's `grouping_function`,
  point_of_sale's `grouping_function`/`aggregate_function`) need the callable
  convention before their calls work; today they hit the `todo!` seams.
- The `#[path]` submodule layout of `account_tax_4.rs` mirrors
  `account_move_6.rs` / `account_move_line_tax_details.rs` (explicit paths so
  the unit crate and the real crate resolve the same files).
## Integration pass (account-integration, 2026-12-23)
- `aggregate_values_per_grouping_key` is wired onto unit account-mdl-account_tax_3
  (`AggregateGrouping::Total` â†’ `Grouping::Global`, `AggregateGrouping::TaxIdStr`
  â†’ `Grouping::TaxIdStr`, then `_aggregate_base_lines_aggregated_values`).
- The caller-supplied callable seams (exclude/grouping callables of the l10n
  callers) stay `todo!` (contract Â§13).
