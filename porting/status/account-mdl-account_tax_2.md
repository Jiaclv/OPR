# account-mdl-account_tax_2
- Crate: odoo-addon-account (crates/addons/account)
- Source: addons/account/models/account_tax.py L54-1549 (the `AccountTax`
  class part: the field declarations L63-217 and every `def` L219-1549)
- Status: complete (one `todo!()` for one context branch, see below)

## Ported
- account_tax_2.rs: the entry module — doc header, the `#[path]` submodules,
  the `TYPE_TAX_USE` transcription (account_tax.py:16-20, owned by unit
  account-mdl-account_tax), the shared helpers (`ids_of_value`,
  `rec_ids_value`, `ids_value_list`, `call_value`, `call_recs`,
  `single_id_value`, `split_every`, `static_selection`) and `defs()`.
- account_tax_2/model.rs: the `ModelDef` — a pure extension
  (`ModelMeta::extending(&["account.tax"])`, as the task describes), the 40
  fields of L63-217 (including `tracking(true)` slots and the `default=lambda
  self: self.env.company` closure for `company_id`) and the registration of
  the 53 methods whose `def` lies in L219-1549, with their decorator flags
  (constrains/onchange/model/readonly/depends/depends_context/create_multi).
- account_tax_2/constrains.rs: `_constrains_name` (the split_every(100)
  duplicate search), `validate_tax_group_id`, `_check_default_taxes`,
  `_check_repartition_lines`, `_validate_repartition_lines` (the
  sequence/id sort, the factor sums and the float_compare checks),
  `_check_children_scope` (`_has_cycle('children_tax_ids')` via the base
  method), `_check_company_consistency` (grouped_field + the
  account.move.line search_count).
- account_tax_2/compute.rs: `_compute_country_id`, `_compute_tax_group_id`
  (the `(country, company)` grouping and the
  `_check_company_domain`-based searches), `_inverse_tax_group_id`,
  `_compute_price_include`, `_search_price_include` (NotImplemented →
  internal error), `_compute_is_domestic`,
  `_compute_display_alternative_taxes_field`, `_compute_is_used`,
  `_compute_repartition_lines_str` (the `str(dict)` rendering),
  `_message_log_repartition_lines` (the `_track_add`/`_track_finalize`
  dynamic calls), `_track_execute` (the mail.thread hook),
  `_compute_invoice_repartition_line_ids`,
  `_compute_refund_repartition_line_ids`, `_compute_has_negative_factor`,
  `_compute_display_name` (`_description_selection`, the append_fields /
  formatted_display_name context keys, `_accessible_branches`),
  `_compute_tax_label`, `_compute_non_deductible_amount`,
  `onchange_amount_type`, `onchange_price_include` — plus the
  `py_dict_repr` renderer and the `parse_repartition_lines_str` parser.
- account_tax_2/name_search.rs: `name_search` (the context-driven domain
  rewriting), `parse_name_search` (the `@staticmethod`, as a free function
  and a registered method), `_search` (the like/ilike name rewriting as a
  pure legacy-Value rewrite).
- account_tax_2/crud.rs: `_sanitize_vals` (the `<div>` wrapping of plain
  descriptions, the invoice/refund repartition-command dispatching),
  `create` (`@api.model_create_multi`, the cr.cache.pop('retrieved_tax_map'),
  the default_-key cleanup, the mail_create_* context and the
  with_context round-trip), `write`, and the local
  `adapt_translated_field_value` (str + {lang: value} cases).
- account_tax_2/tax_computation.rs: the taxes computation engine — the 8
  `_eval_taxes_computation_*` product/uom helpers, `_flatten_taxes_and_sort_them`,
  `_is_price_included`, `_batch_for_taxes_computation`,
  `_propagate_extra_taxes_base`, `_eval_tax_amount_fixed_amount`,
  `_eval_tax_amount_price_included`, `_eval_tax_amount_price_excluded`,
  `_get_tax_details` (the full three-pass evaluation, the base/subsequent
  loop and the reverse-charge bookkeeping), `_adapt_price_unit_to_another_taxes`
  — with the internal Rust engine types (`EvaluationContext`, `TaxesData`,
  `BatchingResults`, `TaxDetails`) and the registered forms that carry
  recordsets as ids (contract §14).
- account_tax_2/base_line.rs: `_export_base_line_extra_tax_data`,
  `_import_base_line_extra_tax_data` (the currency compare_amounts and the
  tax-set match), `_reverse_quantity_base_line_extra_tax_data`,
  `_turn_base_line_is_refund_flag_off` (the 8+2 sign flips and the
  taxes_data negations).
- account_tax_2/tests.rs: 27 tests — the meta/defs/fields/method tables, the
  TYPE_TAX_USE transcription, split_every, `_parse_name_search` (the
  docstring inputs and the ilike matching), the `_search` condition
  rewriting, the `str(dict)` round-trip, and the engine on a fixture
  registry (`Registry::init` + `Environment::null_cursor`, cached Db-id
  records): flatten, the `_is_price_included` matrix, batching,
  `_get_tax_details` (percent excluded/included, fixed, division,
  round_per_line vs round_globally), the registered `_eval_tax_amount_*`
  forms, `_adapt_price_unit_to_another_taxes`, the base-line
  export/import/reverse/turn helpers, `_compute_price_include`,
  `_search_price_include`, `_sanitize_vals` and a no-duplicates
  `_constrains_name`.

## Not ported (todo!() in code)
- `name_search` third branch — `Domain('replacing_tax_ids', 'not any',
  domain) | Domain.custom(to_sql=lambda ...)` (account_tax.py:271): the
  `Domain.custom` SQL closure cannot cross the Value-based dynamic call
  boundary to `super().name_search()`. Reached only with the
  `hide_original_tax_ids` + `dynamic_fiscal_position_id` context keys.
- `filter_tax_function` of `_batch_for_taxes_computation` /
  `_get_tax_details` (account_tax.py:945): a Python callable; the port
  refuses a truthy value with an internal error explaining the boundary
  (only `None` travels through the dynamic calls of the other units).

## Dropped (no Rust equivalent needed)
- `translate=html_translate` of `description` / `invoice_legal_notes`:
  odoo.tools.translate is not ported yet; the fields declare
  `translate(true)` (whole-value translation) — `FieldDef::setup_attrs`
  warns for exactly this case, per the ORM contract.

## Deviations from the Python behaviour
- The defining class statement (`_name = 'account.tax'`,
  `_inherit = ['mail.thread']`, `_description = 'Tax'`,
  `_order = 'sequence,id'`, `_check_company_auto = True`,
  `_rec_names_search = ('name', 'description', 'invoice_label')`,
  `_check_company_domain = models.check_company_domain_parent_of`,
  account_tax.py:54-61) is NOT registered by this unit: the task describes
  this unit as the pure extension (`ModelMeta::extending(&["account.tax"])`)
  and assigns the defining part to unit account-mdl-account_tax. See "For
  the integrator" — until then no unit defines `account.tax`.
- `_search` rewrites the matching conditions of the raw legacy domain Value
  (a recursive Value rewrite) instead of `Domain.map_conditions`: same
  conditions transformed, every other element (boolean leaves, custom
  domains) passes through untouched. The transformed domain is forwarded
  positionally to `super()._search`, the rest of the args/kwargs as is.
- `_search_price_include` returning Python `NotImplemented` raises an
  internal error with the same intent.
- `_track_execute`: a missing `trackings` entry for a record (None changes)
  raises a TypeError-shaped internal error like Python's iteration of None;
  the tracking dicts travel as `Value` with `str(id)` keys (the mail.thread
  unit owns the real shapes).
- `_message_log_repartition_lines` replaces `ast.literal_eval` with a local
  parser of the exact `str(dict)` shape `_compute_repartition_lines_str`
  renders (tuple keys, scalar values) — the strings round-trip through the
  port's own rendering, which is also the stored field format.
- The registered forms of `_flatten_taxes_and_sort_them`,
  `_batch_for_taxes_computation`, `_propagate_extra_taxes_base` and
  `_get_tax_details` carry recordsets as ids and the per-tax dicts keyed by
  `str(tax_id)` (contract §14); `_propagate_extra_taxes_base` returns the
  updated `taxes_data` where Python mutates the dict in place.
- `adapt_translated_field_value` keeps the str / {lang: value} cases (with
  the `res.lang._lang_get` validation and the en_US default); the
  StoredTranslations cache-validation branch belongs to the not-yet-ported
  translation machinery.
- The flatten sort key `(tax.sequence, tax.id or None)`: comparing a `None`
  id with an integer id sorts as equal (Python raises TypeError); the port's
  `sorted_by` treats incomparable keys as equal, as documented there.

## Dependencies added
- none (regex comes from the crate's dependency list; once_cell was not
  needed — the regexes use `std::sync::LazyLock`).

## For the integrator
- **`account.tax` has no defining `ModelDef` yet.** The plan gives unit
  account-mdl-account_tax only L1-51, which does not contain the class
  statement (L54). Register the defining meta on the defining unit (or a new
  unit): `ModelMeta::new("account.tax")` with
  `inherit: ["mail.thread"]`, `.description("Tax")`, `.order("sequence,id")`,
  `.check_company_auto(true)`, `.rec_names_search(&["name", "description",
  "invoice_label"])`, and `_check_company_domain =
  models.check_company_domain_parent_of` (a `check_company_domain_parent_of`
  equivalent on the meta or as a model method, per how the other units
  express it).
- Replace the `todo!` at account_tax.py:271 (name_search) once `Domain`
  objects (or at least `Domain::custom`) can travel through the dynamic call
  boundary — or rewrite the EXISTS term the way the orm-search unit suggests.
- `filter_tax_function` (account_tax.py:945/1152): the callers in
  account.move.line / account.partial.reconcile pass Python lambdas; over
  the dynamic boundary they must pass None. If the filtering is needed, the
  integrator has to define a serializable convention (e.g. a method name
  resolved by the engine).
- `TYPE_TAX_USE` (account_tax_2.rs) is a transcription of the constant of
  unit account-mdl-account_tax (account_tax.py:16-20): point it back to
  `account_tax::TYPE_TAX_USE` once both units are merged.
- The shared helpers at the top of account_tax_2.rs mirror the ones of unit
  account-mdl-account_move_5 (`ids_of_value`, `rec_ids_value`,
  `ids_value_list`, `call_value`, `call_recs`) — hoist them into a common
  helpers module if desired.
- `_message_log_repartition_lines` calls `_track_add` / `_track_finalize`
  dynamically (mail.thread methods, another unit) with `{str(record_id):
  {...}}` payloads and a plain-text `body` where Python passes a `Markup`;
  the mail unit's port defines the exact payload conventions.
## Integration pass (account-integration, 2026-12-23)
- `TYPE_TAX_USE` re-exported from `account_tax.rs`.
- The `hide_original_tax_ids` branch of `name_search` keeps its `todo!`: it
  builds `Domain.custom(to_sql=...)` whose custom leaf cannot cross the
  Value-based dynamic call to `super().name_search` (`iter_legacy` degrades a
  custom domain to a placeholder â€” the ORM needs a Domain-Custom token).
