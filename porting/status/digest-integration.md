# digest-integration
- Crate: odoo_addon_digest (the whole `crates/addons/digest/**`)
- Source: addons/digest/models/ (digest.py 572, digest_tip.py 22,
  res_config_settings.py 10, res_users.py 19) and controllers/portal.py —
  the units digest-mdl-digest and digest-ctl-portal
- Status: complete — the crate is one coherent compiling, tested unit; the
  remaining `todo!()` is a documented gap needing an odoo-modules dependency.

## Integration pass (what was connected)
- Module tree: `lib.rs` declares `mod models;` + `mod controllers;`;
  `models.rs::all()` aggregates `digest::defs()` and `controllers.rs::defs()`
  the three routes of `controllers::portal::defs()`. Both aggregators were
  already in the Python order; nothing to rewrite.
- **Dead per-file aggregators removed** (the leftover of the flat unit
  layout): `digest_tip::defs()`, `res_config_settings::defs()` and
  `res_users::defs()` were only reachable through the entry
  `models/digest.rs::defs()` in the real tree (which constructs the
  recordset inline), so as crate-private `pub fn`s in private modules they
  tripped `dead_code`. Deleted, with the now-unused `use std::sync::Arc;`
  of the three files; the entry `defs()` is untouched (the tests read it
  through `super::super::defs()`).
- **`digest_digest::into_value` removed**: one of the shared `Ret`-helper
  copies that no caller (code or test) ever used in the integrated crate —
  the fourth `dead_code` warning. The used helpers
  (`db_id`/`ids_of_value`/`rec_ids_value`/`ids_value_list`/`id_or_false`/
  `ret_value`/`ret_records`/`has_group`/`kpi_wrong_fields`) stay in their
  single owner (`digest_digest.rs`), imported by the siblings.
- The portal handler keeps the inlined lazy-render form
  (`Response::new` + `set_default`): the `INTEGRATION` note in
  controllers/portal.rs asked to switch back to `req.render(..)` once that
  future is `Send` — it still is not (`ResponseBody::Stream(axum::body::Body)`
  makes `Response` `!Sync`, and the non-lazy branch of
  `odoo_http::requestlib::Request::render` holds the `Response` across an
  await, which poisons the whole future). Nothing changed there.
- Verification: `u.cmd digest-integration check` — first pass compiled with
  4 `dead_code` warnings (the three `defs()` + `into_value` above, zero
  errors); after the removals, zero errors, zero warnings.
  `u.cmd digest-integration test` — 19 passed, 0 failed.

## Not ported (todo!() still in code — by owner)
- `kpi_icon_for_module` (digest.py:313, kpi.rs:389) —
  `modules.module.get_module_icon` exists in
  `crates/core/odoo-modules/src/module.rs:592`, but `odoo-modules` is not a
  dependency of the digest crate (neither the real Cargo.toml nor the
  integration scratch crate lists it). The lead adds the
  `odoo-modules = { workspace = true }` line; the fill is then
  `ODOO_ICONS_CDN_URL + odoo_modules::module::get_module_icon(module)?` with
  the default icon on the error path. In-tree data reaches the todo for the
  `mail` KPI icon (the `base` KPI takes the override entry).

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status files)

## Deviations from the Python behaviour
- (unchanged from the unit status files)

## Dependencies added
- none this pass (the crate's Cargo.toml is untouched; the missing
  `odoo-modules` line is reported, not added).

## For the integrator / the lead
- `odoo-modules = { workspace = true }` for `crates/addons/digest/Cargo.toml`
  (the lead adds it), then fill `kpi_icon_for_module` as above.
- Cross-unit runtime calls (all dynamic `recs.call(...)`, nothing to
  rewrite): `mail.render.mixin._render_template`/`_render_encapsulate`,
  `mail.mail.create`/`send`, `res.users.log`, `ir.model.fields._get`,
  `ir.config_parameter.get_bool/get_int/get_str`, `env.ref` data records —
  per the unit status file's list.
