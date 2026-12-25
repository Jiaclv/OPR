# product-mdl-product_template_attribute_line
- Crate: odoo_addon_product (`crates/addons/product/src/models/product_template_attribute_line.rs` + `product_template_attribute_line/` submodule directory)
- Source: addons/product/models: product_template_attribute_line.py (283),
  product_template_attribute_value.py (229), product_uom.py (52),
  res_company.py (69), res_config_settings.py (45), res_country_group.py (15),
  res_currency.py (25), res_groups.py (15), res_partner.py (72), uom_uom.py (32)
- Status: complete — every Python class of the 10 files is registered with
  ported fields and methods; the single `todo!()` seam is the `color`
  default `randint(1, 11)` (needs the `rand` crate)

## Ported
- product_template_attribute_line.rs: the entry module — the `#[path]`
  submodules, the `Value`-boundary plumbing (`db_id`, `db_ids_of_value`,
  `rec_ids_value`, `ret_value`, `ret_object`, `ret_records`,
  `ret_records_or_ids`) and `defs()` listing the 10 classes in Python file
  order, plus the tests.
- product_template_attribute_line/product_template_attribute_line.rs:
  `ProductTemplateAttributeLine` (`product.template.attribute.line`) — the
  meta (`_rec_name`, `_rec_names_search`, `_order`), the 7 fields (the m2m
  `value_ids` with its explicit relation and Python-implicit columns), and
  the 10 methods: `_compute_value_count`, `_onchange_attribute_id`,
  `_check_valid_values` (the two ValidationError messages),
  `create` (@model_create_multi: the archived-line reactivation search per
  step, the `update_product_template_attribute_values` context guard, the
  `activated_lines + super().create(create_values)` concat),
  `write` (the product_tmpl_id/attribute_id move guards, the
  `Command.clear()` on archive, the flush + product.template
  invalidate_model, the context guard), `unlink` (the `_only_active` values
  unlink, the per-record savepoint + fallback archive, the
  `(templates - archived templates)._create_variant_ids()` tail),
  `_update_product_template_attribute_values` (the full variant-value
  reconciliation: the remaining_pav set walk, the `_read_group` with
  `id:recordset` reactivation, the sorted browse + `price_extra` creations,
  the per-line activate/unlink writes, the final unlink/create and the
  `_create_variant_ids` tail), `_without_no_variant_attributes`,
  `_is_configurable` (with the Python short-circuit keeping the
  multi-record `is_custom` access unreachable), `action_open_attribute_values`.
- product_template_attribute_line/product_template_attribute_value.rs:
  `ProductTemplateAttributeValue` (`product.template.attribute.value`) — the
  meta (the `attribute_value_unique` constraint, the `_order`), the 17 fields
  (related fields, the `excluded_value_ids` m2m with its client-side domain,
  the shared `product_variant_combination` relation), and the 14 methods:
  `_get_default_color` (todo!), `_check_valid_values`, `create` (the
  `ptav_product_variant_ids` UserError guard), `write` (the same guard, the
  value/product change guards, the `excluded_value_ids` →
  `_create_variant_ids` tail), `unlink` (the single-value-line variant
  cleanup with `Command.unlink`, the `_unlink_or_archive` call, the
  savepoint/archive fallback), `_compute_display_name` (the
  `display_attribute_name` context), `_only_active`,
  `_without_no_variant_attributes`, `_ids2str`, `_get_combination_name`,
  `_filter_single_value_lines`, `_are_other_values_of_line_archived_and_unused`,
  `_is_from_single_value_line` (the `islice(active_values, 2) == 1` trick as
  a counting loop), `action_edit_product_attribute_value`.
- product_template_attribute_line/product_uom.rs: `ProductUom`
  (`product.uom`) — the meta (`_rec_name` barcode, the `barcode_uniq`
  constraint), the 5 fields (`index='btree_not_null'` as
  `IndexSpec::BTreeNotNull`, the `default=lambda self: self.env.company` as
  a `DefaultFn` closure) and the 3 methods: `_check_barcode_uniqueness`,
  `_compute_allowed_uom_ids` (the `active_model` context shortcut, the
  seller_uom filter, the `_get_available_uoms() | seller_uom` union),
  `action_open_label_layout`.
- product_template_attribute_line/res_company.rs: the `res.company`
  extension — `create`, `_activate_or_create_pricelists` (the
  disable-company-pricelist-creation context, the has_group guard, the
  currency-matching filter, the unarchive + missing-pricelist creation),
  `_get_default_pricelist_vals`, `write` (the currency_id guard, the
  `super(ResCompany, with_context(...))` form, the enabled-pricelist
  transition).
- product_template_attribute_line/res_config_settings.rs: the
  `res.config.settings` extension — the 8 fields and `_onchange_group_sale_pricelist`,
  `set_values`.
- product_template_attribute_line/res_country_group.rs: the
  `res.country.group` extension — the `pricelist_ids` m2m.
- product_template_attribute_line/res_currency.rs: the `res.currency`
  extension — `_activate_group_multi_currency`, `write` (the archive tail).
- product_template_attribute_line/res_groups.rs: the `res.groups` extension
  — `_get_light_group_xmlids` (super + the 3 product xmlids).
- product_template_attribute_line/res_partner.rs: the `res.partner`
  extension — the 3 fields (the lambda `domain` as a `DomainSpec::Callable`
  closure, `company_dependent()`, `tracking(true)`) and
  `_compute_is_pricelist_manually_set`, `_compute_product_pricelist`,
  `_inverse_product_pricelist`, `_synced_commercial_fields`.
- product_template_attribute_line/uom_uom.rs: the `uom.uom` extension — the
  module-level `_domain_product_uoms` as the `domain` closure of the
  `product_uom_ids` field, and `action_open_packaging_barcodes`.
- Tests (12, all passing): the defs list (order, names, inherit lists), the
  meta/fields/methods shapes of the three defining models (field order,
  constraint names, decorators), `_compute_value_count` on the null cursor,
  `_ids2str`, `_is_configurable` (multi → true; radio + no values → false),
  `_compute_display_name` with and without the context flag,
  `_is_from_single_value_line` (both `only_active` shapes on a valueless
  line), the `_domain_product_uoms` closure (both context keys, one key,
  Domain.TRUE), `_get_default_pricelist_vals`.

## Not ported (todo!() in code)
- `ProductTemplateAttributeValue._get_default_color` —
  `randint(1, 11)` (product_template_attribute_value.py:20) needs the `rand`
  crate, which is not in the addon's dependency list yet (`add rand = {
  workspace = true }` to odoo_addon_product; the sibling unit
  product-mdl-ir_attachment left the identical seam).

## Dropped (no Rust equivalent needed)
- `tools.mute_logger('odoo.sql_db')` around the savepoint retries of the two
  `unlink` overrides — Python logging machinery; the port's savepoint body
  keeps the try/except-with-archive behaviour only.
- `from odoo.fields import Command` module aliases and the
  `typing.TYPE_CHECKING` imports.
- The `_lt` LazyTranslate import of res_partner.py (the `falsy_value_label`
  parameter is not ported, see Not ported above for the field parameter).

## Deviations from the Python behaviour
- `implied_group=...` / `config_parameter=...` / `group=...` on the
  res.config.settings fields have no slot in the port's `FieldDef` yet: the
  fields are declared without them, exactly like the base `res.config`
  unit's convention (the settings machinery classifies `group_XXX` /
  `module_XXX` fields by prefix and reads the attributes as unset).
- `property_product_pricelist` (res_partner.py) is declared with its lambda
  domain as a `DomainSpec::Callable` closure; `specific_property_product_pricelist`
  loses its `falsy_value_label=_lt("Default")` (no FieldDef slot).
- `_get_country_pricelist_multi` / `_get_partner_pricelist_multi` results
  cross the dynamic calls as objects keyed by the decimal id string with
  pricelist ids as values (the `{id: recordset}` dicts of Python cannot
  travel, contract §13) — the same convention the pricelist unit must honor.
- `product.uom._compute_allowed_uom_ids` accepts the result of
  `product.product._get_available_uoms` as either `Ret::Records` or the ids
  value (`ret_records_or_ids`), as contract §13 allows both shapes across a
  dynamic call.
- `invalidate_model` after the `active` write keeps the Python default
  `flush=True` (the typed wrapper makes the flag explicit).

## Dependencies added
- none (the unit compiles with the scratch crate's existing dependencies).

## For the integrator
- `_get_default_color` (product_template_attribute_value.rs) needs the
  `rand` crate — the same seam the `product-mdl-ir_attachment` unit left in
  product_attribute_value.rs; fill both with `rand = { workspace = true }`.
- Dynamic-call targets this unit relies on at runtime (all already through
  `recs.call(...)`, nothing to rewrite): `product.template` /
  `product.product` methods `_create_variant_ids`, `_unlink_or_archive`,
  `_get_available_uoms`, `has_group` on res.users, `has_access` /
  `_filtered_access`, `_for_xml_id` on ir.actions.act_window,
  `_apply_group` on res.groups, `_get_country_pricelist_multi` /
  `_get_partner_pricelist_multi` on product.pricelist (the `{country_id:
  pricelist}` dicts cross as objects keyed by decimal id strings, values as
  pricelist ids), `res.company._activate_or_create_pricelists` (this unit),
  the base CRUD (`create`, `write`, `unlink`, `search`, `search_count`,
  `_read_group`, `default_get`, `set_values`, `action_archive`,
  `action_unarchive`, `action_open_label_layout` chain target).
- `res.partner._synced_commercial_fields` and `res.groups._get_light_group_xmlids`
  return the super result extended — the base units must return a list of
  strings (`Ret::Value`), which they do.
