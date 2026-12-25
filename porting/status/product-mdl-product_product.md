# product-mdl-product_product
- Crate: odoo_addon_product (`crates/addons/product/src/models/product_product.rs` + `product_product/` submodule directory)
- Source: addons/product/models/product_product.py (1473 lines, one class
  `ProductProduct` with ~91 methods)
- Status: complete — every method of the Python file is registered with a
  ported body; no `todo!()` seam left in this unit

## Ported
- product_product.rs: the entry module — the `#[path]` submodules, the class
  body (meta with `_inherits`/`_inherit`/`_explanation`/`_order`/
  `_clear_cache_*`/the `_combination_unique` UniqueIndex and the
  `_is_favorite_index` Index, the 47 fields of the Python class in
  declaration order, the 91-method registry in Python `def` order), the
  `product_document_ids_domain` closure, the shared `Value`-boundary helpers
  (`db_id`, `db_ids_of_value`, `rec_ids_value`, `ret_value`, `ret_object`,
  `ret_records`, `ret_records_or_ids`, `model_ids_value`,
  `records_of_model_ids_value`), `defs()` and the tests.
- product_product/compute.rs: the computed/inverse fields —
  `_compute_can_image_variant_1024_be_zoomed` (via
  `odoo_tools::image::is_image_size_above` on the binary contents),
  `_set_template_field` (the three template-vs-variant write conditions),
  `_compute_pricelist_rule_ids` / `_inverse_pricelist_rule_ids` (the
  `rule.product_id <= product` ordering and the other-variant rules union),
  `_compute_write_date` (the `max(write_date or now,
  template.write_date or now)` mirror), the five image fallback computes +
  `_set_image_1920` + `_compute_can_image_1024_be_zoomed`,
  `_compute_combination_indices` (through the ptavs `_ids2str` chain call),
  `_compute_is_product_variant`, `_compute_product_price_extra`,
  `_compute_product_lst_price` / `_inverse_product_lst_price` (the
  single-variant + `has_configurable_attributes` guard),
  `_compute_product_code` (the seller filter, the context partner match, the
  variant-specific break), `_compute_partner_ref` (the Python `for/else`),
  `_compute_quantities` + `_compute_forecasted_without_stock` (the service /
  non-storable filter, the `{id: {field: value}}` forecast dict keyed by the
  canonical id json), `_update_standard_price` (the moving average through
  the uom `is_zero`/`compare` calls), `_compute_product_document_count` (the
  Domain.OR/AND construction), `_compute_all_product_tag_ids` (the union
  fetch + `sorted('sequence')`), `_get_base_unit_price`,
  `_compute_base_unit_price`, `_compute_base_unit_name`.
- product_product/barcode.rs: `_get_barcodes_by_company` (the Python
  consecutive `groupby` as a loop), `_get_barcode_search_domain`,
  `_build_duplicate_barcode_error_string` (the product.product /
  product.template branch on the `{"model", "ids"}` parameter, the
  combination-name variant line, the Python `str(list)` shape of the
  product list), `_build_duplicate_barcode_error_note`,
  `_check_duplicated_product_barcodes` (the `_read_group` with
  `having=[('__count', '>', 1')]`, the `(duplicate - self) or duplicate`
  fallback, the `_filtered_access` superuser filter),
  `_check_duplicated_template_barcodes` (the mirrored single-variant
  template exclusion), `_check_duplicated_packaging_barcodes`,
  `_check_barcode_uniqueness` (the skip context, the two flush_model calls,
  the per-company triple check), `_check_company_id`, `_check_base_unit_count`.
- product_product/search.rs: `default_get` (the uom_id fallback through the
  template default_get), `_search_is_in_catalog_order` (the context-driven
  child-model subselect, the `NotImplemented` internal error for non-`in`
  operators), `_search_virtual_available` / `_search_incoming_qty` /
  `_search_outgoing_qty` / `_search_product_quantity` (the
  prefetch_fields=False `search_fetch(..., order='id')` + `filtered_domain`),
  `_search_all_product_tag_ids` (the `NotImplemented` for negative
  operators), `_search` (the `search_default_categ_id` child_of rewrite with
  the `*args/**kwargs` pass-through), `_compute_display_name` (the full
  override: the get_display_name closure, the commercial partner ids, the
  supplierinfo prefetch grouped per template, the seller selection by
  variant-specific → generic → company filter, the `", ".join(unique(temp))`
  feature-drop), `_search_display_name` (the template/product/supplier
  domain building with the `[...]` code regexes, the negative-operator AND
  form, the three `_search` queries UNION ALL'd through `SQL("(%s)")` and
  returned as the `('id', 'in', sql_token)` domain), `name_search` (the
  favorite-first empty-name branch, the code/barcode progressive lookup,
  the memory merge with the `_search` query token, the negative domain_neg
  form, the bracket and supplier fallbacks), `view_header_get`,
  `get_empty_list_help`, `search_panel_select_range` (the values sort by
  display_name).
- product_product/crud.rs: `_get_invoice_policy`, `_trigger_uom_warning`,
  `_onchange_standard_price`, `_onchange_default_code` (the `self.id.origin`
  new-id origin guard), `_onchange_uom_id` (the origin uom comparison and
  the warning dict), `create` (the `create_product_product=False` super
  context, the with_env round trip, the barcode/company check trigger),
  `write`, `action_archive` (the combo guard, the template auto-archive
  tail), `action_unarchive` (the template auto-unarchive tail), `unlink`
  (the `create_product_product is False` exact-False check, the
  `id:array_agg` template map, the variant-image move up, the
  super-with-unlink_products, the template unlink after), `_filter_to_unlink`,
  `_unlink_or_archive` (the check_access guard, the savepoint, the
  dichotomy through `slice`), `copy` (the template copy + the
  `product_variant_id or _create_first_product_variant` loop).
- product_product/import_export.rs: `_inverse_import_attribute_values` (the
  ValueError), `_compute_import_attribute_values` (the sorted
  `attribute:value` join), `_load_records_write` (the `split` set equality
  and the ValidationError with the external id, the truthy-keys filter),
  `_load_records_create` — the full ~200-line import: the
  attribute/value parse with the three Python ValueError messages, the
  missing attribute/attribute-value creation, the template search/create
  with the required-fields vals, the default_values read keyed by the m2o
  pair id, the useless-product cleanup, the ptal search/create/update with
  the `value_ids |= browse().union(pavs)` merge, the
  template_value_to_ptav map, the vals rewrite (name pop, the
  product_template_attribute_value_ids ids) and the default fill, the
  `imported_product.exists() + products` return; `load` (the
  from_template_import guard, the template load + the ids rewrite).
- product_product/actions.rs: `action_open_label_layout`,
  `open_product_template`, `action_open_documents` (the template action
  with the context update and the OR/AND domain), `action_open_packaging_barcodes`.
- product_product/business.rs: `_get_placeholder_filename` /
  `_get_product_placeholder_filename`, `_prepare_sellers` (the
  `_get_filtered_supplier` call and the `(sequence, -min_qty, price, id)`
  sort), `_get_filtered_sellers` (the seller uom conversion, the
  date_start/date_end windows, the force_uom / partner / min_qty
  float_compare / variant filters), `_select_seller` (the sort_key by
  ordered_by, the currency-converted price_discounted key, the same-partner
  accumulation, the `[:1]._get_seller_info()`),
  `_get_product_price_context`, `_get_no_variant_attributes_price_extra`,
  `_get_attributes_extra_price`, `_price_compute` (the sudo for
  standard_price, the cost_currency_id switch, the uom/currency
  conversions, the `{id: price}` dict), `get_product_multiline_description_sale`,
  `_is_variant_possible`, `get_contextual_price`, `_get_contextual_price`,
  `_get_contextual_discount`, `_update_uom`, `_has_multiple_uoms`,
  `_get_available_uoms` (the `_is_feature_enabled` group check and the
  extra_uom_ids union), `_get_main_uom`.
- Tests (12, all passing): the defs/meta (explanation, order, inherits,
  inherit, clear_cache, both indexes), the 47-field list with the key
  parameters, the 91-method list with the decorators, and the functional
  ones on the null cursor: is_product_variant + combination_indices,
  price_extra/lst_price, base_unit_price/base_unit_name, the base-unit
  count constrains, the invoice policy + barcode search domain, the
  multiline description, the standard_price onchange, the quantities of a
  non-storable service, the forecast dict.

## Not ported (todo!() in code)
- none.

## Dropped (no Rust equivalent needed)
- `tools.mute_logger('odoo.sql_db')` around the savepoint of
  `_unlink_or_archive` — Python logging machinery; the savepoint try/except
  dichotomy is kept.
- The `typing.TYPE_CHECKING` imports, the `# noqa: ARG002` marker of
  `_search_is_in_catalog_order` and the `TDE FIXME: strange` comment
  position (kept as a comment).
- `from odoo.tools.misc import unique` — replaced by the order-preserving
  dedup loop in `_compute_display_name` (the Python generator is a local
  helper with the same semantics).

## Deviations from the Python behaviour
- `_build_duplicate_barcode_error_string(barcode, duplicate_products)`:
  Python passes a recordset of either model; the parameter crosses the
  dynamic call as the object `{"model": <name>, "ids": [...]}` (contract
  §13), the model name deciding the branch like `duplicate_products._name`.
- `_search_all_product_tag_ids` / `_search_is_in_catalog_order` return
  `NotImplemented` for unsupported operators; the port raises the equivalent
  `OdooError::internal` (the ORM turns Python's `NotImplemented` into
  `NotImplementedError`, orm/domains.py:237).
- `_compute_forecasted_without_stock` / `_compute_quantities` key the
  forecast dict with the canonical json of the record id (the decimal id
  string for database records) — Python keys on the id object, which cannot
  travel through the `Value` boundary; both producer and consumer of this
  unit use the same key shape, and the stock override must follow it.
- `_price_compute` returns the `{id: price}` dict as an object keyed by the
  decimal id string (same contract §13 convention).
- `_select_seller` sorts with the typed `sorted_by` whose key compares with
  `py_cmp` and treats incomparable values as equal (the Python tuple
  compare of the sort key is lexicographic over the same four values).
- The fixture of the tests registers a stand-in `_ids2str` on the bare
  `product.template.attribute.value` class (the ported method lives in the
  `product-mdl-product_template_attribute_line` unit; the stand-in is the
  documented body) and drops the `decimal.precision` digits name of the
  Float fixture fields (the precision model is not in the bare registry).

## Dependencies added
- none (the unit compiles with the scratch crate's existing dependencies:
  `regex` for the `[...]` code patterns; `odoo-tools` for
  `float_compare`/`is_image_size_above`/`SQL`).

## For the integrator
- No `todo!()` in this unit; the remaining runtime seams are all dynamic
  `recs.call(...)` targets already ported or owned by the other units:
  `product.template` (`_create_variant_ids`, `has_configurable_attributes`,
  `has_dynamic_attributes`, `_create_first_product_variant`,
  `_is_combination_possible`, `_get_contextual_price`,
  `_get_contextual_pricelist`, `_get_available_uoms`, `_get_main_uom`,
  `_get_product_placeholder_filename`, `action_open_documents`,
  `product_variant_id` field, `default_get`, `load`, `copy`, `search`,
  `create`, `unlink`, `_search`), `product.supplierinfo`
  (`_get_filtered_supplier`, `_get_seller_info`, `has_access`,
  `_filtered_access`), `product.template.attribute.value` (`_ids2str`,
  `_get_combination_name`, `_unlink_or_archive` on product.product chain),
  `uom.uom` (`_compute_quantity`, `_compute_price`, `is_zero`, `compare`),
  `res.currency._convert`, `res.groups._is_feature_enabled`,
  `decimal.precision.precision_get`, `ir.actions.act_window._for_xml_id`,
  `product.combo.item` / `product.document` / `product.category` /
  `res.partner` reads, and the base CRUD chain (`create`, `write`, `unlink`,
  `search`, `search_count`, `search_fetch`, `_search`, `name_search`,
  `_read_group`, `read`, `exists`, `check_access`, `has_access`,
  `_filtered_access`, `action_archive`, `action_unarchive`, `copy`,
  `default_get`, `load`, `get_empty_list_help`, `view_header_get`,
  `search_panel_select_range`, `_get_placeholder_filename`).
- The stock addon overrides `_compute_quantities`,
  `_compute_forecasted_without_stock`, `_update_standard_price`,
  `_unlink_or_archive` (its dichotomy keeps `check_access=False`), and
  `_filter_to_unlink` — those overrides must keep the `{id: {...}}` json-key
  convention of the forecast dict documented above.
