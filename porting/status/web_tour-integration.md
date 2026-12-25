# web_tour-integration
- Crate: odoo_addon_web_tour (the whole `crates/addons/web_tour/**`)
- Source: addons/web_tour/models/ir_http.py (11), res_users.py (18),
  tour.py (111) — the single porting unit web_tour-mdl-ir_http
- Status: complete — the crate compiled and tested as one unit on the first
  pass; the remaining `todo!()` is a documented gap owned by odoo-modules.

## Integration pass (what was connected)
- Nothing: the crate is one unit (`models::ir_http` aggregated by
  `models.rs::all()`), the scaffold `lib.rs` has no `controllers`/`tools`
  aggregator, `defs()` lists the four classes in the Python file order
  (ir_http.py, res_users.py, then the two classes of tour.py). No duplicate
  helpers, no in-crate cross-unit seams.
- The `super().session_info()` of the ir.http extension resolves at runtime
  through the method chain; in a full registry the `web` addon's `ir.http`
  is the next link (the crate already depends on `odoo_addon_web`, nothing
  to rewrite — the base chain is dynamic).
- Verification: `u.cmd web_tour-integration check` — zero errors, zero
  warnings; `u.cmd web_tour-integration test` — 14 passed, 0 failed.

## Not ported (todo!() still in code — by owner)
- `_compute_tour_enabled` → `modules.module.current_test` (res_users.py:13) —
  `odoo_modules::module::current_test` does not exist yet in
  `crates/core/odoo-modules` (verified by search, unit modules); the same
  todo lives in `odoo/src/netsvc.rs`, digest and base_setup. Filling it is a
  lower-crate change; the web_tour call site is a one-liner afterwards.

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status file)

## Deviations from the Python behaviour
- (unchanged from the unit status file)

## Dependencies added
- none (the crate's Cargo.toml is untouched).

## For the integrator / the lead
- `modules.module.current_test` (odoo-modules, unit modules): once the flag
  exists, replace the `current_test()` todo in
  `crates/addons/web_tour/src/models/ir_http.rs` with the odoo-modules call
  (the crate would need `odoo-modules = { workspace = true }` added to its
  Cargo.toml — the lead adds the line).
- Runtime cross-addon calls (all dynamic `recs.call(...)`, nothing to
  rewrite): the `web` addon's `ir.http.session_info` base link,
  `res.users._is_internal` / `_is_admin` (base), `ir.attachment.create`.
