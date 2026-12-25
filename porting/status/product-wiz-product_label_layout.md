# product-wiz-product_label_layout
- Crate: odoo_addon_product (`crates/addons/product/src/wizard/product_label_layout.rs` + `product_label_layout/` submodule directory)
- Source: addons/product/wizard/product_label_layout.py (198 lines), update_product_attribute_value.py (73 lines)
- Status: complete — every class and method of the two Python files is
  registered with a ported body; the port has no `todo!()`

## Ported
- product_label_layout.rs: the entry file listing the two transient classes
  with `defs()`, in Python file order.
- product_label_layout/shared.rs: the `Value`-boundary plumbing (db ids, ids
  of a value, rec-ids value, ret value / records / bool).
- product_label_layout/label_layout.rs: `ProductLabelLayout`
  (`product.label.layout`, `models.TransientModel`) — the meta, the 15 fields
  (the three selections, the zpl preview image with the method default, the
  m2m selections, the packaging domain, the computed dimensions and
  available_packaging_ids) and the 12 methods: `_get_zpl_label_placeholder`
  (through `odoo_tools::misc::file_open`), `_get_available_packagings` (the
  default packaging of the context, the seller uoms, the available uoms and
  the mrp.bom search behind `env.get('mrp.bom')`),
  `_compute_available_packaging_ids`, `_compute_dimensions` (the `x` split
  with the `int or 1` falsy-zero rule), `_get_label_template_xml_id`,
  `_get_report_xml_id`, `_get_packaging_barcode`, `_get_label_requests` (+ the
  `LabelRequest` struct helper), `_prepare_label_values` (+ the internal
  helper: the currency selection, `pricelist._get_product_price`,
  `currency.format`, the `product.group_show_uom_price` feature and
  `_get_base_unit_price`), `_prepare_report_data` (+ the internal helper: the
  positive-quantity check, the label values and the layout),
  `_save_user_defaults` (the `ir.default.set` calls) and `process` (the
  `env.ref(xml_id).report_action(None, data=..., config=False)` action with
  `close_on_report_download`).
- product_label_layout/update_attribute_value.rs: `UpdateProductAttributeValue`
  (`update.product.attribute.value`, `models.TransientModel`) — the meta, the
  4 fields (attribute_value_id, mode, message, product_count) and the 5
  methods: `_compute_message`, `_compute_product_count` (the two
  `search_count` domains), `action_confirm`,
  `_add_value_to_existing_attribute_lines` (the `Command.link` write) and
  `_update_extra_price_on_existing_products` — both sharing the
  `('product_tmpl_id.company_id', 'in', env.companies.ids + [False])` leaf.
- Tests (15, all passing): the registration tables (selections, defaults,
  flags), the dimensions, the xml ids, the label requests, the report data
  build, the label values with price, the message/count computes and the
  action dispatch — over a null-cursor fixture with seeded caches and stubs
  for `res.users._get_company_ids`, `ir.default.set`, `ir.model.data._xmlid_to_res_model_res_id`,
  `product.pricelist._get_product_price`, `res.currency.format` and
  `res.groups._is_feature_enabled`.

## Not ported (todo!() in code)
- none

## Dropped (no Rust equivalent needed)
- The `BinaryBytes` wrapper of `_get_zpl_label_placeholder` — the port returns
  the raw PNG bytes as a binary `Value` (the same payload).

## Deviations from the Python behaviour
- The polymorphic `product` parameters of `_get_packaging_barcode` /
  `_prepare_label_values` (a `product.product` or a `product.template`)
  cross the dynamic calls as the object `{"model": <name>, "ids": [...]}`;
  bare ids still browse on `product.product` (the `records_of_value` /
  `polymorphic_value` helpers).
- `_get_label_requests` returns the request dicts with the `product` entry as
  the `{"model", "ids"}` object and `packaging` as ids; the internal
  `_prepare_report_data` uses the `LabelRequest` structs and never round-trips
  through that shape (a `Value` cannot carry a recordset).
- `_prepare_report_data` returns the `(xml_id, data)` Python tuple as the
  array `[xml_id, data]`.
- `env.get('mrp.bom')` is the `Mapping.get` of the model registry: the port
  uses `env.try_model(...).ok()` — `Some` when the mrp addon is installed,
  `None` otherwise, exactly like the Python.
- `zpl_preview`'s default reads the placeholder through
  `odoo_tools::misc::file_open` (which resolves the addons path the same way
  the Python `odoo.tools.file_open` does); it was not exercised by a test
  because the scratch crate has no addons path configured.

## Dependencies added
- none

## For the integrator
- Dynamic-call targets this unit relies on at runtime (all already through
  `recs.call(...)`, nothing to rewrite): `product._get_available_uoms` /
  `product.template._get_available_uoms` (unit product-mdl-product_template_2),
  `product.pricelist._get_product_price` (unit product-mdl-product_pricelist),
  `product._get_base_unit_price` (unit product-mdl-product_template),
  `res.groups._is_feature_enabled`, `res.currency.format`, `ir.default.set`,
  `ir.actions.report.report_action`, `env.ref` (base), `mrp.bom.search` (the
  mrp addon, optional), `product.uom` fields (their unit) and
  `product.template.attribute.line` / `product.template.attribute.value`
  searches (their units).
- The two transient models are new registrations; nothing outside this unit's
  files changes.
