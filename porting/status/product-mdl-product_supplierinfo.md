# product-mdl-product_supplierinfo
- Crate: odoo_addon_product (`crates/addons/product/src/models/product_supplierinfo.rs` + `product_supplierinfo/` submodule directory)
- Source: addons/product/models/product_supplierinfo.py (145 lines), product_tag.py (58 lines)
- Status: complete — every class and method of the two Python files is
  registered with a ported body; the port has no `todo!()`

## Ported
- product_supplierinfo.rs: the entry file listing the two classes with
  `defs()`, in Python file order.
- product_supplierinfo/shared.rs: the `Value`-boundary plumbing (db ids, ids
  of a value, rec-ids value, id-or-false, ret value, float-of).
- product_supplierinfo/supplierinfo.rs: `ProductSupplierinfo`
  (`product.supplierinfo`) — the meta (`_description`, `_order = 'sequence,
  min_qty DESC, price, id'`, `_rec_name = 'partner_id'`), the 17 fields
  (partner_id, product_name, product_code, sequence, uom_id, min_qty, price,
  price_discounted, company_id, currency_id, date_start, date_end, product_id,
  product_tmpl_id, product_variant_count, delay, discount — computes, related
  fields, digits, domains, method defaults) and the 13 methods:
  `_compute_uom_id`, `_compute_price`, `_compute_price_discounted` (through
  `uom.uom._compute_price`), `_compute_product_tmpl_id`, `_compute_product_id`,
  `_onchange_product_tmpl_id`, `_check_dates`, `_get_seller_info`,
  `get_import_templates`, `_sanitize_vals` (+ the `sanitize_vals` helper used
  by `create` / `write`), `create` (`@api.model_create_multi`, sanitized dicts
  into `super()`), `write`, `_get_filtered_supplier` and the two field
  defaults (`_default_company_id`, `_default_currency_id`).
- product_supplierinfo/product_tag.rs: `ProductTag` (`product.tag`) — the meta
  (order `sequence, id`, the `_name_uniq` `models.Constraint` as a meta
  sql_constraint), the 8 fields (name, sequence, color, product_template_ids,
  product_product_ids, product_ids, visible_to_customers, image with
  max_width/max_height) and the 4 methods: `_get_default_template_id`,
  `_get_default_variant_id`, `_compute_product_ids` and `_search_product_ids`.
- Tests (21, all passing): the registration tables of both classes (fields,
  decorators, constraint), the field defaults, the sanitize, the four
  computes, the onchange, the date constraint, `_get_seller_info`,
  `_get_filtered_supplier` and the tag compute/search — over a null-cursor
  fixture with seeded caches and a context-driven `uom.uom._compute_price`
  stub.

## Not ported (todo!() in code)
- none

## Dropped (no Rust equivalent needed)
- none

## Deviations from the Python behaviour
- `_sanitize_vals` mutates the passed vals dict in place in Python; through
  the calling convention a dict argument crosses as a copy, so the registered
  method returns the sanitized dict (documented on the method). The
  `create`/`write` overrides use the `sanitize_vals` helper on their own vals
  before calling `super()`, which reproduces the Python behaviour exactly.
- `_compute_product_id` reads `self.env.get('default_product_id')`: in Python
  20 `Environment` is a `Mapping` of *model names*, so `env.get(key)` is the
  empty recordset of the model `key` (never a context value) and the branch is
  dead; the port reproduces the same shape with `env.try_model(...)` and keeps
  the body (still dead, faithfully).
- `_search_product_ids` returns `NotImplemented` in Python for the negative
  operators; `NotImplemented` has no Rust value, so the port raises the
  internal error the domain machinery would raise when the sentinel reached it.
- `_get_seller_info` returns the recordset entries of the dict as ids
  (contract §14); `_get_filtered_supplier` receives `company_id` / `product_id`
  as ids.
- The `models.Constraint('unique (name)', 'Tag name already exists!')` of
  `product.tag` is registered as a meta `SqlConstraint` named `name_uniq` (the
  registry collects the meta constraints as table objects, like the Python
  `__set_name__` naming).

## Dependencies added
- none

## For the integrator
- Dynamic-call targets this unit relies on at runtime (all already through
  `recs.call(...)`, nothing to rewrite): `uom.uom._compute_price` (the uom
  unit), `product.product.product_tmpl_id` navigation (unit
  product-mdl-product_product) and the base `create`/`write` chains. The
  `value_ids` write of `_add_value_to_existing_attribute_lines` belongs to no
  unit of this task (that wizard is unit product-wiz-product_label_layout).
