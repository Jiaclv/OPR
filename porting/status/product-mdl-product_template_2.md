# product-mdl-product_template_2
- Crate: odoo_addon_product (`crates/addons/product/src/models/product_template_2.rs` + `product_template_2/` submodule directory)
- Source: addons/product/models/product_template.py L1481-1900, methods part 2 —
  the 25 methods of `product.template` whose `def` lies between L1481
  (`_create_product_variant`) and L1900 (the end of `_demo_configure_variants`);
  the class head and the methods of L30-1479 are unit product-mdl-product_template
- Status: complete — every method of the line range is registered with a
  ported body; the port has no `todo!()`

## Ported
- product_template_2.rs: the pure-extension `ModelDef`
  (`ModelMeta::extending(&["product.template"])`, no field) registering the 25
  methods in Python file order with their decorators (`@api.ormcache` on
  `_get_variant_id_for_combination` and `_get_first_possible_variant_id`,
  `@api.model` on `get_empty_list_help`, `get_import_templates`,
  `_service_tracking_blacklist` and `_demo_configure_variants`).
- product_template_2/shared.rs: the `Value`-boundary plumbing of the dynamic
  calls (db ids, ids of a value, rec-ids value, id-or-false, ret value /
  records / bool, the exclusion-map parse and the `exclusions_of` lookup).
- product_template_2/variants.rs (:1481-1783): `_create_product_variant`
  (the archived-variant reactivation, the two warning logs and the
  `Product.sudo().create` of the x2many command), `_create_first_product_variant`,
  `_get_variant_id_for_combination` (the `combination_indices` domain built
  from `_ids2str`, the sudo + `active_test=False` search ordered `active DESC`),
  `_get_first_possible_variant_id`, `_get_first_possible_combination`,
  `_get_first_available_combination`, `_cartesian_product` (the full
  index-walking enumeration with the exclusion counters and the pruning of
  invalid partial combinations), `_get_possible_combinations` (the necessary
  values, the valid attribute lines filter, the per-line active values and the
  cartesian loop), `_get_closest_possible_combination[_s]` (the shrink-from-
  the-right loop).
- product_template_2/pricing.rs (:1825-1852): `get_contextual_price`,
  `_get_contextual_price` (the context quantity/uom/date and the
  `pricelist._get_product_price` call), `_get_contextual_pricelist`,
  `_get_product_document_domain` (the `Domain` object, returned as its legacy
  polish list) and `_get_list_price`.
- product_template_2/misc.rs (:1785-1900): `_get_placeholder_filename`
  (the image field names, the `super()` fallthrough),
  `_get_product_placeholder_filename`, `get_single_product_variant`,
  `get_empty_list_help` (the `empty_list_help_document_name` context +
  `super()`), `get_import_templates`, `_service_tracking_blacklist`,
  `_has_multiple_uoms`, `_get_available_uoms` (the
  `res.groups._is_feature_enabled` check and the `uom_id | uom_ids` union),
  `_get_main_uom` and `_demo_configure_variants` (`env.ref`, the variant
  default codes and `ir.model.data._update_xmlids`).
- Tests (25, all passing): the extension meta and registration order, the
  ormcache/model flags, the simple returns and domains, the uom helpers, the
  cartesian-product pruning, the possible/closest combinations and the
  `_create_product_variant` guard branches — over a null-cursor fixture whose
  cross-method calls are answered by context-driven stubs.

## Not ported (todo!() in code)
- none

## Dropped (no Rust equivalent needed)
- The `return _("...")` trailing values of the generators
  (`_get_possible_combinations`, `_get_closest_possible_combinations`) —
  a `return` inside a Python generator only carries the `StopIteration`
  message, which no in-tree consumer reads; the port returns the materialized
  combinations.

## Deviations from the Python behaviour
- The three enumerations (`_cartesian_product`, `_get_possible_combinations`,
  `_get_closest_possible_combinations`) are generators in Python; through the
  calling convention they cross a dynamic call as the **materialized list** of
  combinations (each travelling as its ptav ids). The pruning logic of the
  Python generators is fully ported; only the laziness towards a consumer
  that stops iterating early is not reproduced (the internal helpers are used
  by the "first"/"closest" methods, which would otherwise pay three
  materializations).
- `_get_possible_combinations` / `_get_closest_possible_combinations` return
  a list of id arrays through the dynamic calls; the single-combination
  getters (`_get_first_possible_combination`,
  `_get_closest_possible_combination`) return recordsets (`Ret::Records`).
- `_create_product_variant` logs through `odoo::logging::Logger::new(...)`
  (the port of `logging.getLogger`) instead of the `log::` macros: the unit
  crate has no `log` dependency (see Dependencies added) — the integrator may
  switch to `log::warn!(target: "odoo.addons.product.models.product_template",
  ...)` after the merge.
- Recordset parameters cross the dynamic calls as ids (`False` for an empty
  recordset), and a dict entry carrying a recordset (the
  `_update_xmlids` `record`) as its ids — contract §13/§14.

## Dependencies added
- none. (Note for the integrator: the `log` crate would be needed to switch
  the two warnings of `_create_product_variant` to `log::warn!`; the other
  product unit crates carry `log = { version = "0.4", features = ["std"] }`.)

## For the integrator
- Dynamic-call targets this unit relies on at runtime (all already through
  `recs.call(...)`, nothing to rewrite): `_get_variant_for_combination`,
  `has_dynamic_attributes`, `_is_combination_possible`,
  `_get_own_attribute_exclusions` (unit product-mdl-product_template — the
  exclusions dict crosses as an object keyed by the decimal id string),
  `product.template.attribute.value._ids2str` / `_only_active` /
  `_without_no_variant_attributes` (their unit), `product.pricelist._get_product_price`
  (unit product-mdl-product_pricelist), `res.groups._is_feature_enabled`
  (their unit), `ir.model.data._update_xmlids` and `env.ref` (base).
- Recordsets returned by these cross as ids; the extension composes with the
  defining unit simply by both registering methods for `product.template`.
