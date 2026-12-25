# product-rep-product_label_report
- Crate: odoo_addon_product (`crates/addons/product/src/report/product_label_report.rs` + `product_label_report/` submodule directory)
- Source: addons/product/report/product_label_report.py (114 lines), product_pricelist_report.py (96 lines)
- Status: complete — every class and method of the two Python files is
  registered with a ported body; the port has no `todo!()`

## Ported
- product_label_report.rs: the entry file listing the five abstract report
  models with `defs()`, in Python file order.
- product_label_report/label_report.rs: the four label report models —
  `ReportLabelBase` (`report.product.label.base`, with the `_label_defaults`
  class attribute as the `label_defaults()` function and the
  `ZPL_TRANSLATE` module constant as `zpl_translate`) and its methods
  `_prepare_invisible_label`, `_prepare_rendering_labels` (the defaults merge,
  `invisible: False` and the `html_sanitize` of the extra content through
  `odoo_tools::mail::html_sanitize` with the Python defaults),
  `_expand_labels`, `_prepare_report_values`, `_organize_labels` (the page
  pagination with the invisible padding) and `_get_report_label_values`; plus
  `ReportLabelPdf` / `ReportLabelDymo` / `ReportLabelZpl`
  (`_name = _inherit = 'report.product.label.base'` shaped as
  `ModelMeta { inherit, ..new(name) }`) with their `_get_report_values` entry
  points (the pdf pagination, the dymo label count and the zpl string
  encoding of every value but `barcode_type`).
- product_label_report/pricelist_report.rs: `ProductPricelistReport`
  (`report.product.report_pricelist`) — `_get_report_values` (delegating to
  `_get_report_data(data, 'pdf')`), `get_html` (`@api.readonly @api.model`,
  rendering through `ir.qweb._render`), `_get_report_data` (the
  `env.su / user._is_internal` AccessError guard, the pricelist browse +
  exists + search fallback, the `fields.Date.to_date` /
  `fields.Date.context_today` date, the products of `active_model` /
  `active_ids`, the sort by category) and `_get_product_data` (the applicable
  uoms through `_has_multiple_uoms` / `pricelist._get_related_uoms`, the
  price grid per uom and quantity, the variant expansion of multi-variant
  templates, the `uoms.read(["id", "name"])` shape).
- product_label_report/shared.rs: the `Value`-boundary plumbing.
- Tests (19, all passing): the registration tables of the five models, the
  label defaults merge and sanitization, the copies expansion, the pagination
  and padding, the three `_get_report_values` entry points (pdf pages, dymo
  count, zpl encoding), the pricelist access guard (denied for a
  non-internal user over a non-superuser null-cursor environment, allowed for
  an internal one), the report data with and without records, the category
  sort, `get_html` through the ir.qweb stub and the variant expansion —
  with stubs for `res.users._is_internal` / `_get_company_ids` /
  `_get_group_ids`, `ir.access._get_all_access` / `_eval_context` /
  `_make_model_access_error` / `_make_record_access_error`,
  `product.pricelist._get_product_price` / `_get_related_uoms`,
  `product._has_multiple_uoms` and `ir.qweb._render`.

## Not ported (todo!() in code)
- none

## Dropped (no Rust equivalent needed)
- The `dict(label)` copies of `_expand_labels` — the port duplicates the
  `Value` (a deep copy by value, like `dict(label)` on a flat dict).
- `self.env._("Sorry, you are not allowed to access this document.")` — the
  translation call; the English source string is kept (the port's
  translations are data).

## Deviations from the Python behaviour
- The recordset entries of the report-value dicts (`pricelist`, `docs`,
  `currency` in `_get_report_data`; `product` in the label requests of the
  wizard) cross the dynamic calls as ids (contract §14).
- The `price` dict of `_get_product_data` is keyed by the uom id in Python
  (`{uom.id: {qty: ...}}`); the port keys the JSON object by the decimal
  string of the id (an object cannot carry int keys).
- The polymorphic `product` parameter of `_get_product_data` crosses the
  dynamic call as the object `{"model": <name>, "ids": [...]}`; bare ids
  browse on `product.product`.
- `products = ProductClass.browse(active_ids) if active_ids else []` — the
  port uses the empty recordset where Python used `[]` (same falsy shape).
- `get_html` calls `ir.qweb._render` dynamically (the QWeb engine of the
  `base` addon); the values dict crosses with the recordsets as ids.

## Dependencies added
- none

## For the integrator
- Dynamic-call targets this unit relies on at runtime (all already through
  `recs.call(...)` / `env.try_model(...)`, nothing to rewrite):
  `product.pricelist._get_product_price` / `_get_related_uoms` (unit
  product-mdl-product_pricelist), `product._has_multiple_uoms` (unit
  product-mdl-product_template_2), `res.users._is_internal` (their unit),
  `ir.qweb._render` (unit base-ir-qweb) and the base access machinery
  (`ir.access`, consulted on non-superuser reads).
- The three concrete label report models declare `_inherit` next to `_name`;
  the integrator should make sure the registry composes them with the base
  `report.product.label.base` class (contract §4).
