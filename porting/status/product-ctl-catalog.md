# product-ctl-catalog
- Crate: odoo_addon_product (`crates/addons/product/src/controllers/catalog.rs`)
- Source: addons/product/controllers/catalog.py
- Status: complete — both routes of `ProductCatalogController` are registered
  and fully ported (no `todo!()`).

## Ported
- catalog.rs: the two handlers `product_catalog_get_order_lines_info` and
  `product_catalog_update_order_line_info` (route binding + the json response
  through `Request::make_json_response`; the dispatcher reads the value back
  into the JSON-RPC envelope) and `defs()` with the two `Route`s in decorator
  order (`/product/catalog/order_lines_info` auth='user' type='jsonrpc'
  readonly=True, `/product/catalog/update_order_line_info` auth='user'
  type='jsonrpc'; `csrf=None` where the decorator does not set it, no routing
  extras, all methods).
- `order_lines_info_core` (catalog.py:31-34): the params bound
  (`res_model`/`order_id`/`product_ids` required, the remaining kwargs
  forwarded), `env[res_model].browse(order_id)` through `try_model` (the
  KeyError of an unknown model), `with_company(order.sudo().company_id)` and
  the dynamic `_get_product_catalog_order_line_info(product_ids, **kwargs)`.
- `update_order_line_info_core` (catalog.py:50-54): `res_model`/`order_id`/
  `product_id` bound, `quantity=0` and `uom_id=False` defaults, the kwargs
  forwarded without the bound names; the handler applies
  `request.update_context(catalog_update=True)` (`catalog_update_overrides()`,
  `Request::update_context`) before the core; `with_company(order.company_id)`
  (no sudo, as the Python), the `product.product` browse and the
  `uom = browse(uom_id) or product.uom_id` fallback, and the dynamic
  `_update_order_line_info(product, quantity, uom, **kwargs)`.
- Tests (7, all passing): the route table against the decorators, the
  missing-parameter guards of both cores, and the two cores on a null-cursor
  fixture whose `test.order` model carries mock catalog methods echoing the
  forwarded product_ids/kwargs/company (`with_company` context) and the
  product/quantity/uom (the `uom_id=False` default falling back on
  `product.uom_id`, the core not injecting the `catalog_update` flag into the
  kwargs) — the real catalog methods are the product-mdl-ir_attachment mixins.

## Not ported (todo!() in code)
- none — every line of catalog.py is ported.

## Dropped (no Rust equivalent needed)
- `from odoo.http import Controller, request, route` — controllers are data
  (`Route` entries, docs/HTTP_DESIGN.md §3); `request` is the handler's `&Request`.

## Deviations from the Python behaviour
- The handlers return `Request::make_json_response(data)` instead of the bare
  dict: the JSON-RPC dispatcher of http-core serializes the handler's response
  body back into the `result` envelope, so the wire format is the same.
- The required parameters cross as JSON `Value`s; a missing one raises the
  `TypeError`-shaped internal error
  (`missing 1 required positional argument: 'res_model'`), a wrongly-typed one
  an internal error quoting the value — Python's dispatcher converts JSON-RPC
  params to Python values and would raise the same TypeError through the
  handler signature.
- `self.env[res_model]` uses `Environment::try_model` (the `KeyError` of an
  unknown model becomes the equivalent `OdooError` instead of a panic).

## Dependencies added
- none.

## For the integrator
- Runtime model calls (all dynamic, nothing to rewrite): the
  `res_model`-parametrized order model's
  `_get_product_catalog_order_line_info` / `_update_order_line_info` (the
  `product.catalog.mixin` methods of unit product-mdl-ir_attachment and their
  per-document overrides — sale, purchase, ...), `product.product` /
  `uom.uom` browses, `res.company` of the orders.
