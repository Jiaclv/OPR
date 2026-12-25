# uom-mdl-res_groups
- Crate: odoo_addon_uom (`crates/addons/uom/src/models/res_groups.rs`, one file)
- Source: addons/uom/models/res_groups.py (13), addons/uom/models/uom_uom.py (226)
- Status: complete — every Python symbol is ported; the only `todo!()`s are
  the two framework gaps listed under "Not ported"

## Ported
- res_groups.rs: `ResGroups` — the `_inherit = 'res.groups'` pure extension
  with `_get_light_group_xmlids` (call_super + `'uom.group_uom'`).
- res_groups.rs: `UomUom` — the `_name = 'uom.uom'` model (`CachedModel`
  subclass): meta (`_description`, `_order`, `_parent_store`, the
  `_factor_gt_zero` SQL constraint), the 8 fields (name translate, sequence
  compute/readonly=False/precompute, relative_factor `digits=0` →
  `FloatDigits::NoPrecision`, active, relative_uom_id btree_not_null +
  ondelete cascade, related_uom_ids o2m, factor recursive compute, parent_path
  index) and all 15 methods: `_compute_sequence`, `_compute_factor`,
  `_onchange_critical_fields`, `_check_factor`, `_unlink_except_master_data`
  (ondelete, at_uninstall=False), `round` / `compare` / `is_zero` (the
  'Product Unit' decimal precision + `odoo_tools::float_utils`), the
  `_compute_display_name` override (depends + depends_context
  `formatted_display_name`), `_compute_quantity`, `_check_qty`,
  `_compute_price`, `_filter_protected_uoms`, `_has_common_reference`,
  `_unprotected_uom_xml_ids`, plus the `CachedModel` additions
  (`models_cached::cached_model_methods()`).
- Tests (19, all passing): defs order/metas/constraint, the CachedModel spec,
  field and decorator tables, the light-groups override through a chained
  base, both computes, the factor constraint, round/compare/is_zero at the
  'Product Unit' precision, quantity/price conversion and packaging rounding,
  `_has_common_reference` on parent paths, the formatted display name, the
  protected-uom filter and the ondelete hook on the null cursor, and the
  rounding-method literals.

## Not ported (todo!() in code)
- `_parent_name = 'relative_uom_id'` (uom_uom.py:20) — `ModelMeta` has no
  slot for it: `ModelClass::parent_name` defaults to `'parent_id'` and is not
  settable from a `ModelDef`. The integrator must add a `ModelMeta` builder
  (or a composition rule) and set it here.

## Dropped (no Rust equivalent needed)
- `from __future__ import annotations`, the `TYPE_CHECKING` imports and the
  `Self` / `RoundingMethod` annotations (the port validates the method
  literals itself, `rounding_method_from_str`).
- The `_cached_data_fields` `@property` — expressed as the registered
  `models_cached::CachedSpec` of the model (see Deviations).

## Deviations from the Python behaviour
- `CachedModel`: the Python class attributes `_cached_data_domain` (the `[]`
  default) and `_cached_data_fields` are registered as the port's
  `models_cached::CachedSpec` inside `UomUom::meta()` (the composition calls
  `meta()` for every registry build, like Python declares the attributes at
  import time). `create`/`write`/`unlink` pick the `'stable'` cache and the
  cached fields from that spec, as `models_write.rs` expects.
- Recordset parameters cross dynamic calls as ids (`_compute_quantity` /
  `_check_qty` / `_compute_price` / `_has_common_reference` take ids and
  browse them), per contract §14.
- `_filter_protected_uoms` keeps the first-seen order of the ids instead of
  Python's arbitrary `set()` order.
- `_onchange_critical_fields` maps a falsy `create_date` to an internal error
  where Python would raise `TypeError` on `None < datetime`.
- A non-string `parent_path` raises the internal-error shape of the Python
  `AttributeError` on `False.split`.

## Dependencies added
- none (uses `odoo`, `odoo-tools` float_utils, `odoo-orm`, `regex` — already
  in the crate's Cargo.toml).

## For the integrator
- `_parent_name = 'relative_uom_id'`: needs the `ModelMeta`/composition
  support above (the only todo!()).
- The `CachedSpec` registration lives in `UomUom::meta()`; if the integrator
  adds a dedicated registration hook for cached specs, move it there.
- Dynamic-call targets at runtime (all through `recs.call(...)`, nothing to
  rewrite): `decimal.precision.precision_get` (unit base-ir-model-data) and
  `ir.model.data.search` (unit base-ir-model).

## Integration pass (uom-integration, 2026-12-25)
- The crate compiled and tested as a whole on the first pass: this unit is the
  crate's only module, and `models.rs::all()` already aggregates it in the
  Python file order. **No code change** was needed here.
- `u.cmd uom-integration check`: zero errors, zero warnings.
  `u.cmd uom-integration test`: 19 passed, 0 failed.
- The `_parent_name` gap stays: it needs a `ModelMeta` slot in odoo-orm (a
  lower-crate change), not an edit in this file (see uom-integration.md).
