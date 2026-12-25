# base_setup-integration
- Crate: odoo_addon_base_setup (the whole `crates/addons/base_setup/**`)
- Source: addons/base_setup/models/ (ir_http.py, kpi_provider.py,
  res_config_settings.py, res_users.py) and controllers/ (kpi.py, main.py) —
  the units base_setup-mdl-ir_http and base_setup-ctl-kpi
- Status: complete — the crate is one coherent compiling, tested unit; the
  remaining `todo!()`s are documented gaps owned by odoo-modules.

## Integration pass (what was connected)
- Module tree: nothing to rewrite — `models.rs::all()` aggregates
  `models::ir_http::defs()` (the four classes in the Python
  `models/__init__.py` import order) and `controllers.rs::defs()` the three
  routes of `controllers::kpi::defs()`. No duplicate helpers: the two units
  share nothing by name (the models unit keeps
  `company_informations_string` / `set_difference_in_order` as its own
  private helpers; the controller unit's `credentials_of` / `pairs_of` are
  controller-side).
- **`_check_apikey_credentials` filled** (kpi.py:102): the controller unit's
  todo now calls
  `odoo_addon_base::models::res_users_2::res_users::check_apikey_credentials(cr, "rpc", api_key, "res_users_apikeys")`
  — the canonical port the unit status file named, with the Python helper's
  pinned `scope='rpc'` and default table. This is exactly the fill the
  unit's "For the integrator" note spelled out (`odoo_addon_base` was
  already a dependency of the crate; the wrapper became `async`, the caller
  inside `Cursor::autoclose` awaits it).
- Verification: `u.cmd base_setup-integration check` — zero errors, zero
  warnings (one intermediate build failed with the E0308 of the not-yet-
  awaited async call, fixed before the final run);
  `u.cmd base_setup-integration test` — 9 passed, 0 failed, 1 ignored (the
  unit's pre-existing `#[ignore = "needs PostgreSQL"]` probe).

## Not ported (todo!() still in code — by owner)
- `_get_kpi_providers` (kpi.py:21) — scans the addon manifests for
  `kpi_providers` entries and dynamically imports the hook functions: needs
  `Manifest.all_addon_manifests()` (it exists in
  `crates/core/odoo-modules/src/module.rs:355`) **and** a static
  KPI-provider registration hook (the port's counterpart of the dynamic
  import — a convention to decide), and `odoo-modules` is not a dependency
  of this crate. The consumer loop (`_db_kpi_summary`) is complete and
  becomes reachable the moment the loader returns providers.
- `current_test` (kpi.py:123) — `odoo.modules.module.current_test`: the
  symbol does not exist in odoo-modules yet (the same gap as web_tour,
  digest send, iap, odoo/src/netsvc.rs). Only reachable through
  `_get_kpi_providers`' loop today.

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status files)

## Deviations from the Python behaviour
- (unchanged from the unit status files)

## Dependencies added
- none this pass (`odoo_addon_base` was already in the crate's Cargo.toml).

## For the integrator / the lead
- `_get_kpi_providers` + `current_test`: add
  `odoo-modules = { workspace = true }` to `crates/addons/base_setup/Cargo.toml`
  (the lead adds the line), then the manifest scan becomes a direct call;
  the dynamic-import half needs the provider-registration convention decided
  (e.g. a `set_kpi_providers(...)` registry like odoo-modules' addon
  registry at module.rs:699) — a design step, not just a line.
- `current_test`: wire to odoo-modules' flag once it exists (same fix as
  web_tour/digest/iap).
- Runtime model calls (all dynamic, nothing to rewrite):
  `res.users.has_group` / `_action_show` (base), `ir.module.module`
  search_count, `ir.config_parameter.get_bool`, the `ir.http.session_info`
  chain (base/web).
