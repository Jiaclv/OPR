# product-mdl-ir_attachment
- Crate: odoo_addon_product (`crates/addons/product/src/models/ir_attachment.rs` + `ir_attachment/` submodule directory)
- Source: `addons/product/models/` — ir_attachment.py (26), product_attribute.py (169),
  product_attribute_custom_value.py (30), product_attribute_value.py (180),
  product_base_unit.py (13), product_catalog_line_mixin.py (100),
  product_catalog_mixin.py (252), product_category.py (130), product_combo.py (84),
  product_combo_item.py (34), product_document.py (75)
- Status: complete — every class and method of the 11 Python files is registered
  with a ported body; one `todo!()` (`_get_default_color`, needs the `rand`
  crate) and two documented ORM/registry gaps (`_access_domain_heavy`, the
  class-attribute override slots)

## Ported
- ir_attachment.rs (entry): the `defs()` of the 11 classes in Python file order
  and the dynamic-call plumbing helpers (`db_id`, `db_ids_of_value`,
  `rec_ids_value`, `ret_value` / `ret_object` / `ret_records` / `ret_string`,
  `py_f64`, `parent_record_value`, `records_of_parent_value`).
- ir_attachment/ir_attachment.rs: the `ir.attachment` extension (`create`,
  `@api.model_create_multi`) — the res_model/res_field filter, the
  product.document creations through the method chain (`sudo().call("create")`),
  honouring the `disable_product_documents_creation` context flag.
- ir_attachment/product_attribute.rs: `ProductAttribute` (`product.attribute`) —
  meta (order `sequence, id`, the `models.Constraint`
  `_check_multi_checkbox_no_variant` as a `SqlConstraint` with the stripped
  name, as `Constraint.__set_name__` does), the 10 fields (the implicit m2m
  relation `product_attribute_product_template_rel` spelled out), and the 8
  methods: `_compute_number_related_products` / `_compute_products` (the
  `_read_group` keyed-by-id maps, the `:recordset` aggregate crossing as ids),
  `_onchange_display_type`, `write` (the create_variant guard, the sequence
  resequencing flush/invalidate), `_unlink_except_used_on_product`
  (`@api.ondelete(at_uninstall=False)`), `action_archive`,
  `action_open_product_template_attribute_lines` (`@api.readonly`),
  `_without_no_variant_attributes`.
- ir_attachment/product_attribute_custom_value.rs: `ProductAttributeCustomValue`
  (`product.attribute.custom.value`) — the `_compute_name` trim/`"%s: %s"`
  format and the `_compute_display_name` pass-through (`@api.depends_context('lang')`).
- ir_attachment/product_attribute_value.rs: `ProductAttributeValue`
  (`product.attribute.value`) — the 13 fields (the `image` with
  max_width/max_height 70, the `color` default `_get_default_color`, the
  related selection `display_type`) and the 11 methods: `_get_default_color`
  (todo, below), `_compute_display_name` (show_attribute context guard),
  `_compute_is_used_on_products`, `_compute_default_extra_price_changed`
  (the `_check_company_domain` `any` domain, the sudo `search_fetch`, the
  `grouped('product_attribute_value_id')` lookup, the `_origin` comparison),
  `write` (attribute guard + resequencing), `check_is_used_on_products`,
  `_unlink_except_used_on_product`, `unlink` (the archive-instead-of-delete
  walk over `ptav_product_variant_ids`, `super(<self - pavs_to_archive>)`),
  `_without_no_variant_attributes`, `action_add_to_products`,
  `action_update_prices`.
- ir_attachment/product_base_unit.rs: `ProductBaseUnit` (`product.base.unit`).
- ir_attachment/product_catalog_line_mixin.rs: `ProductCatalogLineMixin`
  (abstract) — the 8 methods; `_get_quantity_field` /
  `_get_product_uom_field` raise the `NotImplementedError` of the Python base,
  `_get_product_catalog_lines_data` sums the per-line
  `uom._compute_quantity` conversions and merges the parent's uom data.
- ir_attachment/product_catalog_mixin.rs: `ProductCatalogMixin` (abstract) —
  the 18 methods: `action_add_from_catalog` (the env.ref views, the merged
  context without `form_view_ref`), `_get_action_add_from_catalog_extra_context`
  (the two ValidationErrors), `_get_catalog_currency`, `_show_prices`,
  `_get_product_catalog_domain` (`Domain::condition` with `|`/`&`),
  `_get_product_catalog_order_line_info` (the id-keyed catalog dict merged with
  the lines data), `_get_product_catalog_order_data`,
  `_get_product_catalog_default_prices` (keyword-only `uom`),
  `_get_product_catalog_default_unit_price`, `_is_readonly`,
  `_get_product_price_type`, `_get_product_catalog_product_data`,
  `_get_product_catalog_uom_data` (the `res.groups._is_feature_enabled`
  shortcut), `_get_product_catalog_record_lines` (the filtered +
  `grouped("product_id")`), `_update_order_line_info` (the readonly /
  duplicate-lines ValidationErrors, the unlink-at-zero / update-quantity /
  create-new-line branches), `_get_updated_order_line_info`,
  `_catalog_create_new_line` (the comodel create + `_validate_fields`),
  `_catalog_prepare_new_line_vals` (the dynamic quantity/uom field names, the
  `(last.sequence or 1) + 1` sequence).
- ir_attachment/product_category.rs: `ProductCategory` (`product.category`,
  `_inherit = ['mail.thread']`, `_parent_store`, `_rec_name = complete_name`,
  `_order = parent_path`) — the 8 fields (trigram index on name,
  `compute_sql` on complete_name, tracking company) and the 7 methods:
  `_compute_complete_name`, `_compute_sql_complete_name` (the ancestor
  string_agg SQL through the `TableSQL` token, `Query.make_alias`, and a local
  `sql_format_named` standing for Python's `SQL(code, **kwargs)` with SQL-valued
  named arguments), `_search_complete_name` (the `NotImplemented` negative
  operators, the `import_file` branch, the `'|'` name/child_of domain),
  `_compute_product_count` (the product.template `_read_group` +
  child_of walk), `_compute_display_name` (hierarchical_naming guard),
  `_check_company_id` (the grouped company validation, singular/plural
  messages), `name_create`.
- ir_attachment/product_combo.rs: `ProductCombo` (`product.combo`) — the 7
  fields (`currency_id` with compute + compute_sql + compute_sudo, `base_price`
  with min_display_digits) and the 7 methods: `_compute_combo_item_count`
  (0-init + the combo.item `_read_group`), `_compute_currency_id`,
  `_compute_sql_currency_id` (the `COALESCE` of the company currency path and
  the main company currency id, returned as the `[sql, params]` pair of
  `SQL::sql_tuple()`), `_compute_base_price` (the per-item
  `currency._convert` minimum with `company or env.company` and
  `cr.now()`), the three `@api.constrains` checks.
- ir_attachment/product_combo_item.rs: `ProductComboItem` (`product.combo.item`,
  `_check_company_auto`) — the 6 related/constrained fields and
  `_check_product_id_no_combo`.
- ir_attachment/product_document.rs: `ProductDocument` (`product.document`,
  `_inherits = {'ir.attachment': 'ir_attachment_id'}`) — the 4 fields (the
  implicit m2m relation `product_document_product_template_attribute_value_rel`
  spelled out) and the 5 methods: `_compute_variant_attribute_value_ids`,
  `_onchange_url` (the three URL prefixes), `create` (the
  `super(<with_context(disable_product_documents_creation=True)>)` call),
  `copy_data` (the ir.attachment-field filter of the defaults, the copy of the
  attachment with the no_document flags), `unlink` (`res and
  attachments.unlink()`).
- Tests (64, all passing): per-class meta/fields/methods tables against the
  Python definitions; the computes (`number_related_products` defaults,
  `complete_name` joins, `display_name` prefix/hierarchical guards, the custom
  value name), the write guards and the resequencing branch, the catalog mixins
  end-to-end over a null-cursor fixture (domain shape, extra-context values,
  order-data entries, order-line-info merge, record-lines grouping,
  new-line-vals sequence, update-order-line-info), the constraint messages, the
  action dicts, the `sql_format_named` placeholder ordering and the
  `parent_record` round trip.

## Not ported (todo!() in code)
- `ProductAttributeValue._get_default_color` (product_attribute_value.py:17) —
  `randint(1, 11)` needs the `rand` crate, which is not in
  `crates/addons/product/Cargo.toml` (nor in the unit crate's). The `color`
  field keeps `.default("_get_default_color")` and the method is registered
  (`@api.model`); add `rand = { workspace = true }` to the crate and replace the
  body with `Value::Int(rng.random_range(1..=11))` (Python `randint` is
  inclusive on both ends).

## Dropped (no Rust equivalent needed)
- `from random import randint` (the import of the todo above) and
  `typing.TYPE_CHECKING`-style imports — no runtime effect.
- The `-> float` return annotations of the catalog-line helpers
  (`_update_catalog_quantity` returns `None` in Python; the port keeps
  `Ret::None`) — Python annotations only.
- The `# noqa: ARG002` markers — lint tooling.

## Deviations from the Python behaviour
- Recordset parameters whose comodel is not fixed by the mixin (`parent_record`
  in the catalog-line methods, `catalog_line` in
  `_get_updated_order_line_info`) cross the dynamic calls as the object
  `{"model": <name>, "ids": [...]}` (`parent_record_value` /
  `records_of_parent_value`); `product` / `uom` cross as plain ids on
  `product.product` / `uom.uom`, as everywhere in the port (contract §13).
  The future units overriding these methods (sale, purchase, ...) must
  produce/consume the same shapes.
- Dicts Python keys by record ids (`catalog_data`, the `grouped("product_id")`
  result of `_get_product_catalog_record_lines`, the `_price_compute` result)
  are objects keyed by the decimal id string.
- `env.context.get(key, default)` guards map to
  `.get(key).map(is_truthy).unwrap_or(default)`; the Python-context values the
  tests need travel through `with_context`, not method kwargs.
- `_search_complete_name` returning `NotImplemented` for the negative operators
  is ported as `Err(OdooError::internal("NotImplementedError"))`: Python's
  `Domain(NotImplemented)` raises `NotImplementedError` and the domain
  machinery retries with the inverse operator; the port's
  `DomainCondition::optimize_field_search_method` catches that error class and
  runs the same retries.
- `catalog_is_readonly = bool(self and self._is_readonly())` short-circuits
  like Python (the empty recordset never calls `_is_readonly`).
- Keyword-only parameters (`*, uom` of `_get_product_catalog_default_prices`)
  bind through `Params` like the other keywords: the port cannot refuse a
  positional spelling of them.
- `_compute_sql_complete_name` keeps the Python SQL text (named placeholders
  included) and splices it with a local `sql_format_named` (the port's
  `SQL::format_named` only accepts plain parameters, not SQL-valued named
  arguments — this is the `LiteralSQL.__init__` behaviour for that shape).

## Dependencies added
- none (see the `rand` note above: the *port* needs it for
  `_get_default_color`, but per instructions no Cargo.toml was touched).

## For the integrator
- Add `rand = { workspace = true }` to `crates/addons/product/Cargo.toml` and
  fill `ProductAttributeValue::_get_default_color`
  (ir_attachment/product_attribute_value.rs).
- `_access_domain_heavy = True` of `product.document` has no `ModelMeta` slot
  yet (the ORM reads the class attribute with a `False` default —
  models_fields_access.rs notes the same gap): products' document access
  domains are not treated as "heavy" until the slot exists.
- Dynamic-call targets this unit relies on at runtime (all through
  `recs.call(...)`, nothing to rewrite): `product.document.create` /
  `product.product._price_compute` / `_get_available_uoms` (unit
  product-mdl-product_product), `product.template._read_group` /
  `_check_company_domain` (unit product-mdl-product_template),
  `product.template.attribute.line._read_group` and
  `product.template.attribute.value` methods (unit
  product-mdl-product_template_attribute_line), `res.company._get_main_company`,
  `res.currency._convert` (base), `res.groups._is_feature_enabled` (base),
  `uom.uom._compute_quantity` (uom addon), `env.ref` for the two catalog view
  xml ids (base data), and the `_get_*` / `_update_*` catalog overrides of the
  documents using the mixins (sale, purchase, ...).
- The catalog-line mixin convention (`parent_record` / `catalog_line` as
  `{"model", "ids"}` objects, ids-keyed dicts) must be honoured by the sale /
  purchase ports overriding `product.catalog.mixin` /
  `product.catalog.line.mixin`.
