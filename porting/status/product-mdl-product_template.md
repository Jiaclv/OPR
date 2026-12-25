# product-mdl-product_template
- Crate: odoo_addon_product (`crates/addons/product/src/models/product_template.rs` + `product_template/` submodule directory)
- Source: `addons/product/models/product_template.py` L1-1479 — the module constant and the
  head of `class ProductTemplate(models.Model)` (`product.template`): meta attributes, all 59
  fields, and the 99 methods whose `def` lies in that range; the rest of the file
  (`product_template.py` L1481-1900) is unit product-mdl-product_template_2
- Status: complete — every symbol of the line range is ported with a body; no `todo!()` in
  the unit. Verified: `u.cmd product-mdl-product_template check` clean (0 errors / 0
  warnings), `u.cmd product-mdl-product_template test` 17 passed / 0 failed

## Ported
- `product_template.rs`: the defining `ModelDef` of `ProductTemplate` — `ModelMeta::new("product.template")`
  with `_inherit = [mail.thread, mail.activity.mixin, image.mixin]` (the redefinition case of
  contract §4), `_description`, `_explanation`, `_order = "is_favorite desc, name"`,
  `_check_company_auto`, and `_is_favorite_index = models.Index("(is_favorite) WHERE
  is_favorite IS TRUE")` via `ModelMeta::index(TableObject::index(...))`; all fields in Python
  order (name..base_unit_name, including the Properties field with
  `definition='categ_id.product_properties_definition'`, the two callable pricelist-rule
  domains as `DomainSpec::Callable`, the lambda domain of `product_document_ids`,
  `group_expand='_read_group_categ_id'`, `index='trigram'`/`'btree_not_null'`,
  `min_display_digits='Product Price'`, `digits=0` as `FloatDigits::NoPrecision`,
  `default=_default_uom_id`); `PRICE_CONTEXT_KEYS` (L17); the registration of all methods.
- `product_template/basics.rs` (L30-63): `default_get` (super + the clean-context uom
  fallback, `with_context({...})` as `ContextReplace`), `_default_uom_id`
  (`@api.ormcache()` → `.ormcache("default", &[])`, `env.ref('uom.product_uom_unit')`),
  `_read_group_categ_id` (context `default_categ_id`, the `group_expand` `_search` with
  `order=categories._order` — the returned Query token is executed for ids, since Python
  browses the Query), `_domain_pricelist_rule_ids` / `_domain_fixed_pricelist_rule_ids`
  (built with `odoo_orm::domains::Domain`, returned in the legacy prefix form), the
  `product_document_ids` lambda domain helper and the `_check_company_domain =
  models.check_company_domain_parent_of` class attribute ported as the registered method
  override calling `odoo_orm::models_company::check_company_domain_parent_of`.
- `product_template/computes.rs` (L282-425): `_compute_service_tracking`,
  `_compute_purchase_ok` (the `pass` body), `_compute_product_document_count`,
  `_compute_can_image_1024_be_zoomed` (`odoo_tools::image::is_image_size_above` over the
  binary contents), `_compute_has_configurable_attributes`, `_compute_is_dynamically_created`,
  `_compute_product_variant_id`, `_get_barcodes_by_company` (the consecutive `groupby` on
  `company_id`), `_get_barcode_search_domain`, `_check_duplicated_template_barcodes` /
  `_check_duplicated_variant_barcodes` (`_read_group` with the `id:recordset` aggregate and
  the `('__count', '>', 1)` having; the mirrored-variant exclusion of the variant check; the
  `_filtered_access('read')` narrowing; the ValidationError on duplicates),
  `_check_barcode_uniqueness` (the skip context key, the `skip_preprocess_gs1` context, the
  two `flush_model`s), `_compute_currency_id` / `_compute_cost_currency_id` and their
  `compute_sql` twins (`_compute_sql_currency_id` / `_compute_sql_cost_currency_id`: the
  table token taken back with `TableSQL::from_token`, `COALESCE(...)` through
  `table.get_path_sql("company_id.currency_id")` and the main/env company currency, returned
  as the `[sql, params]` pair).
- `product_template/variant_fields.rs` (L427-567):
  `_compute_template_field_from_variant_field` / `_set_product_variant_field` (the
  single-variant mirror, the `active_test=False` retry, the multi-variant all-equal case),
  `_compute_standard_price` / `_set_standard_price` / `_search_standard_price`,
  `_compute_is_storable`, `_compute_show_qty_update_button`, `_compute_quantities` /
  `_compute_quantities_dict` (the variant `.read()` sum, the dict keyed by the decimal id
  string), `_search_qty_available`, `_set_qty_available`, `_search_incoming_qty` /
  `_search_outgoing_qty` (dynamic `_search_product_quantity` of product.product),
  `_search_virtual_available` (the `product.product._search` Query token inside the
  `('product_variant_ids', 'in', ...)` leaf), `_compute_volume` / `_set_volume` /
  `_compute_weight` / `_set_weight`, `_compute_is_product_variant`, `_compute_barcode` /
  `_set_barcode`.
- `product_template/uom_tooltip.rs` (L569-777): `_compute_show_sales_price_page`
  (`env.user._has_group`), the three `_get_*_uom_id_from_ir_config_parameter` (`get_str` +
  `env.ref` of the uom xmlids) and their three `*_uom_name` wrappers,
  `_compute_weight_uom_name` / `_compute_volume_uom_name`, `_compute_product_variant_count`,
  `_onchange_standard_price` (the negative-cost ValidationError),
  `_onchange_default_code` (the duplicate-reference warning dict, `self.id.origin`),
  `_compute_default_code` / `_set_default_code`, `_compute_product_tooltip` /
  `_prepare_tooltip`, `_onchange_type` (the two UserErrors, `purchase_ok = False`,
  `return {}`), `_onchange_uom_id` (the `_origin` comparison, `_trigger_uom_warning`, the
  formatted warning message), `_check_combo_ids_not_empty` / `_check_sale_combo_ids`
  (constrains), `_get_related_fields_variant_template`, `_compute_import_attribute_values` /
  `_inverse_import_attribute_values` (the ValueError as `OdooError::internal`),
  `_compute_base_unit_count` / `_set_base_unit_count`, `_compute_base_unit_id` /
  `_set_base_unit_id`, `_get_base_unit_price` (the Python `and` falsy-count shape),
  `_compute_base_unit_price`, `_compute_base_unit_name`.
- `product_template/crud.rs` (L780-956): `load` (the `import_attribute_values` column split,
  the super() template load, the product.product load with `from_template_import`, the
  result-dict merging with the error short circuits), `create` (`@api.model_create_multi`,
  super + `_create_variant_ids` under `create_product_product`, the related-fields write,
  the barcode/company uniqueness check), `write` (the `_update_uom` pre-step,
  super, the attribute-line / reactivation variant creation, the inactive-variant
  deactivation, the `image_1920` invalidate_model, the combo_ids reset when leaving
  'combo', the uniqueness check), `action_archive` (the combo-item UserError),
  `copy` (the price_extra re-matching with the attribute/value security check, the
  same-company guard, the pricelist rule duplication with `get_combination_key` — the
  Python frozenset as sorted deduped pairs — and the `grouped` per-variant pricing copy).
- `product_template/names.rs` (L958-1047): `_compute_display_name` (the three prefix
  shapes), `_search_display_name` (super + the negative-operator AND branch + the
  UNION ALL `SQL` of the two `_search`es returned as the `('id', 'in', <sql token>)` leaf),
  `name_search` (the `search_product_product` context toggle and the super bound to the
  re-contexted recordset), `action_open_label_layout`, `action_open_documents`
  (`@api.readonly`, the action dict with the `%`-formatted help),
  `action_open_packaging_barcodes`.
- `product_template/pricing.rs` (L1049-1102): `_get_product_price_context`
  (the filtered price_extra tuple), `_get_attributes_extra_price` (the context sum),
  `_price_compute` (the with_company/sudo rebinds, the standard_price variant fallback,
  the list_price extra, the `uom_id._compute_price` and `currency._convert` conversions,
  the id-keyed prices dict).
- `product_template/variants.rs` (L1104-1267): `_create_variant_ids` (flush_all, the
  single-value-line combination write under `env.protecting` of the overridden `lst_price`
  variants, the `existing_variants` map keyed by sorted ptav ids, the dynamic branch and the
  `itertools.product` cartesian product as a lazy index iterator, the
  `product.dynamic_variant_limit` UserError, the extra-uom propagation to the new variants,
  `_unlink_or_archive`, the exists() guard, the combo-item unlinks, the final
  flush_all/invalidate_all), `_prepare_variant_values`, `has_dynamic_attributes`,
  `_compute_valid_product_template_attribute_line_ids`.
- `product_template/exclusions.rs` (L1269-1479): `_get_possible_variants`,
  `_get_attribute_exclusions` (the archived-combination set minus the active ones),
  `_complete_inverse_exclusions` (the deepcopy + inverse fill on ordered id pairs),
  `_get_own_attribute_exclusions`, `_get_mapped_attribute_names`,
  `_filter_combinations_impossible_by_config` (the internal
  `filter_combinations_by_config` used both by the registered method and directly by
  `_create_variant_ids`), `_is_combination_possible_by_config`, `_is_combination_possible`,
  `_get_variant_for_combination`.
- `product_template/shared.rs`: the `Value`-boundary plumbing (db ids of a value,
  rec-ids/ids-list values, `id_or_false`, `into_value`/`ret_value`/`ret_records`/
  `ret_object`, the `str(id)` dict key, the truthy Ret reader).
- Tests (17, all passing): the meta/field/registration tables (the 100 registered names in
  Python order — the 99 defs of L1-1479 plus the `_check_company_domain` override — and
  every decorator flag), the two pricelist-rule domains (exact legacy shapes), the barcode
  search domain (both company branches), the duplicate-template check passing on a null
  cursor, `_complete_inverse_exclusions`, `_get_base_unit_price` (both branches),
  `_prepare_tooltip` (combo/consu), the import_attribute_values compute (through the field
  machinery) + inverse raise, `_get_related_fields_variant_template`, the
  `product_document_ids` lambda domain, the barcode-uniqueness skip, and the fixture notes
  below.

## Not ported (todo!() in code)
- none — every symbol of L1-1479 has a ported body.

## Dropped (no Rust equivalent needed)
- Python import machinery (`itertools`, `deepcopy`, `groupby` from `odoo.tools`,
  `is_image_size_above`, `SQL` imports): replaced by std/`odoo_tools` equivalents; the two
  itertools shapes are ported as the lazy `CartesianProduct` iterator and the consecutive
  grouping loop (Python `groupby` semantics), `deepcopy` as a clone of the id-pair pairs.
- `_check_company_domain = models.check_company_domain_parent_of` is **not** dropped — it
  is ported as the registered `_check_company_domain` override (the Python class attribute
  replaces the BaseModel method, so does the registration); listed here because it is a
  class attribute, not a `def`.
- The `_logger` of the module: no logging call exists in L1-1479 (the two `_logger.warning`
  calls of the file are in L1481+, unit product_template_2).

## Deviations from the Python behaviour
- Recordsets cross dynamic calls as ids (contract §13): `_build_duplicate_barcode_error_string`
  receives the duplicate records as an id list, `_prepare_variant_values` /
  `_filter_combinations_impossible_by_config` / `_get_variant_for_combination` /
  `_get_variant_id_for_combination` pass ptav combinations as id arrays, and the
  `{template.id: {...}}` dicts of `_compute_quantities_dict` / `_price_compute` cross keyed
  by the decimal id string.
- `_filter_combinations_impossible_by_config` is a generator in Python; through the calling
  convention the registered method takes the combination tuples as arrays of ptav ids and
  returns the possible combinations as arrays of ids (materialised). The laziness of
  `itertools.product` is kept where it matters: `_create_variant_ids` feeds the internal
  `filter_combinations_by_config` from a lazy index iterator.
- `_search_standard_price` / `_search_qty_available` return `Ok(Ret::None)` where Python
  returns `NotImplemented`. The committed ORM's `DomainCondition::determine_domain`
  (odoo-orm/src/domains/condition.rs) reports a search method's `Ret::None` as an internal
  error instead of retrying the call with the positive operator — see For the integrator.
- The `existing_variants` dict of `_create_variant_ids` (Python keys: ptav recordsets) is
  keyed by the sorted ptav ids, and the `get_combination_key` frozenset of `copy` is the
  sorted, deduplicated `(line_index, value_id)` pair list — both are order-insensitive keys,
  like the Python recordset/frozenset hashes.
- `variants_to_create.extend(current_variants_to_create.clone())`: Python's `+=` extends the
  left list while the right one stays usable for the following `if
  current_variants_to_create and ...`; the port clones to keep that observable state.
- `_get_base_unit_price` returns the falsy `base_unit_count` itself (the Python `and`
  result), and the `mapped(fname)` all-equal test of
  `_compute_template_field_from_variant_field` deduplicates with `py_eq` pairwise
  (Python builds a `set`, which requires hashable values).
- `('company_id', 'in', (False, company_id))` of `_get_barcode_search_domain` keeps the
  tuple value (`Value::Tuple`), like Python.
- `_onchange_uom_id` compares `self._origin.uom_id` with `self.uom_id` through the recordset
  `PartialEq` (same env + model + ids, contract §6).
- In the two duplicate-barcode checks, `exclusions.get(ptav_id)` for a ptav id missing from
  the exclusions contributes no excluded ids; Python's `itertools.chain(None)` would raise
  `TypeError`. Unreachable through `_only_active()` values in practice.
- `_read_group_categ_id` executes the `product.category._search` Query for its ids (Python
  passes the Query to `browse`, which iterates it); the `_order` is taken from the comodel
  class.
- `_search_display_name` / `_search_virtual_available` return the port's folded prefix
  legacy domain form and the Query/SQL tokens (contract §11); `Domain::new_internal` reads
  them back, same as the Python `Domain` objects.

## Dependencies added
- none (the unit compiles with the crate's existing dependencies: `odoo`, `odoo-tools`
  (image, sql), `odoo-orm`, `chrono`, `serde_json`).

## For the integrator
- Method references that resolve at runtime once the other units register their models and
  methods (all through `recs.call(...)`, nothing to rewrite): on `product.product` —
  `_search_product_quantity` (product_product.py:559, called from `_search_incoming_qty` /
  `_search_outgoing_qty`; note Python itself would raise AttributeError for a bare
  product.template, the port behaves the same until stock/other addons add it),
  `_trigger_uom_warning`, `_update_uom`, `_build_duplicate_barcode_error_string`,
  `_build_duplicate_barcode_error_note`, `_is_variant_possible`, `_unlink_or_archive`,
  `_search`, plus the fields `lst_price`, `extra_uom_ids`; on
  `product.template.attribute.line` — `_without_no_variant_attributes`, `_only_active`,
  `_is_configurable`; the `product.template.attribute.value` model (concat of combination
  tuples, `ptav_active`, `excluded_value_ids`, `attribute_line_id`); `product.base.unit`;
  `product.combo.item`; `product.document`; `product.category` (`_search`); and on unit
  product-mdl-product_template_2 — `_get_variant_id_for_combination` (called by
  `_get_variant_for_combination` / `_is_combination_possible`) and
  `_get_product_document_domain` (called by `_compute_product_document_count` /
  `action_open_documents`).
- Cross-addon dynamic targets: `res.company._get_main_company`, `res.currency._convert`,
  `res.users._has_group`, `uom.uom._compute_price`, `ir.config_parameter.get_str` /
  `get_int`, `ir.actions.act_window._for_xml_id`; `env.ref('uom.product_uom_unit' /
  'uom.product_uom_lb' / 'uom.product_uom_kgm' / 'uom.product_uom_foot' /
  'uom.product_uom_millimeter' / 'uom.product_uom_cubic_foot' / 'uom.product_uom_cubic_meter')`
  need the uom addon's data records at runtime.
- ORM seam (not this unit's file): `DomainCondition::determine_domain`
  (crates/core/odoo-orm/src/domains/condition.rs, the `Ret::None => Err("search method
  returned None")` arm) should map `Ret::None` to the `Ok(None)` "not implemented" case so
  the machinery retries with the positive operator, which is what Python's
  `return NotImplemented` means for `_search_standard_price` and `_search_qty_available`.
  The bodies here already return `Ret::None` and need no change when that lands.
- `_check_company_domain` is registered as an override method on `product.template`
  (delegating to `odoo_orm::models_company::check_company_domain_parent_of`); the base
  `_check_company` reaches it through the chain. If a later convention for class-attribute
  functions lands in `ModelMeta`, this registration should move there.
- The test fixture (`tests.rs::test_recs`) mirrors the registry composition for a bare
  class: the unit's fields with `setup_attrs`, the registry-added `id` field and the four
  `_log_access` columns (create_uid/create_date/write_uid/write_date — `_write` stamps
  them), the base method chains, over `Environment::null_cursor`. Tests needing
  `product.product` / `product.combo.*` registered models would need those classes in the
  fixture registry; the current tests stay on the no-database paths.
- `shared.rs` helpers are local copies of the `mail_template.rs` convention (recordsets
  travel as ids); if the integrator extracts a shared boundary-helper module, this unit's
  file should switch to it.
