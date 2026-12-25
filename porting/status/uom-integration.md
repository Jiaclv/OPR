# uom-integration
- Crate: odoo_addon_uom (the whole `crates/addons/uom/**`)
- Source: addons/uom/models/res_groups.py (13), addons/uom/models/uom_uom.py
  (226) — the single porting unit uom-mdl-res_groups
- Status: complete — the crate compiled and tested as one unit on the first
  pass; the remaining `todo!()`s are documented framework gaps owned by
  lower crates.

## Integration pass (what was connected)
- Nothing: the crate was already one coherent unit (a single module,
  `models::res_groups`, aggregated by `models.rs::all()`; the scaffold
  `lib.rs` needs no `controllers`/`tools` aggregator). No duplicate helpers,
  no in-crate cross-unit seams (`defs()` lists `ResGroups` then `UomUom`, the
  Python file order).
- Verification: `u.cmd uom-integration check` — zero errors, zero warnings;
  `u.cmd uom-integration test` — 19 passed, 0 failed.

## Not ported (todo!() still in code — by owner)
- none in this crate: `res_groups.rs` carries no `todo!()`. The one gap is a
  *commented* declaration, not a seam:
  - `_parent_name = 'relative_uom_id'` (uom_uom.py:20) — `ModelMeta` has no
    slot for it; the ORM composition defaults `parent_name` to `'parent_id'`,
    which is wrong for `uom.uom` (odoo-orm, lower crate).

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status file)

## Deviations from the Python behaviour
- (unchanged from the unit status file)

## Dependencies added
- none (the crate's Cargo.toml is untouched).

## For the integrator / the lead
- `_parent_name = 'relative_uom_id'` (uom_uom.py:20): needs a `ModelMeta`
  builder slot (or a composition rule keyed off `_parent_store` models) in
  odoo-orm; until then `uom.uom` behaves as if its parent field were
  `parent_id` (the unit status file documents the same gap).
- The scratch unit crate `porting/tmp/units/uom-integration` is the
  verification vehicle only; the real crate tree is the source of truth.
