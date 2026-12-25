# utm-integration
- Crate: odoo_addon_utm (the whole `crates/addons/utm/**`)
- Source: addons/utm/models/ir_http.py (26), utm_campaign.py (61),
  utm_medium.py (45), utm_mixin.py (259), utm_source.py (59), utm_stage.py
  (16), utm_tag.py (27) — the single porting unit utm-mdl-ir_http
- Status: complete — the crate is one coherent compiling, tested unit; the
  remaining `todo!()`s are documented gaps owned by lower crates (http-core,
  modules).

## Integration pass (what was connected)
- Module tree: nothing to rewrite — the crate is one unit (`models::ir_http`
  aggregated by `models.rs::all()`, the `#[path]` submodule declarations of
  `ir_http.rs` resolve the same in the real tree); `defs()` lists the seven
  classes in the Python file order. No duplicate helpers, no in-crate
  cross-unit seams.
- **`utm.tag._default_color` filled** (utm_tag.py:16): the
  `random.randint(1, 11)` seam now runs `rand::rng().random_range(1..=11)`
  (`rand = { workspace = true }` was already in the crate's Cargo.toml below
  the marker; the unit status file's "missing dependency" note is resolved).
- Verification: `u.cmd utm-integration check` — zero errors, zero warnings;
  `u.cmd utm-integration test` — 19 passed, 0 failed (one false start: the
  first `test` run raced the mid-build edit of `utm_tag.rs`, the rerun is
  the clean one).

## Not ported (todo!() still in code — by owner)
- ir_http.rs `get_utm_domain_cookies` (ir_http.py:12) /
  `_set_utm` response.set_cookie (ir_http.py:21) and utm_mixin.rs
  `is_request_bound` / `request_cookie` (utm_mixin.py:52/54) — the
  request/response seam. Two-layer blocker: (a) `odoo-http` is not a
  dependency of the utm crate, and (b) even with it, the seam the units
  read through (`Environment::get_http_params()` / `cookies()` in the
  odoo-orm snapshot) is itself still `todo!("unit http-core")`, as is
  `odoo_http::requestlib::borrow_request`'s wiring into the environment.
  Filling these needs the http-core unit integrated into odoo-orm first;
  then the utm side is a two-line change per todo.
- utm_source.rs `_generate_name` (utm_source.py:35) — `record._name`: the
  record parameter crosses the dynamic call as ids; no in-tree caller.

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status file)

## Deviations from the Python behaviour
- `_default_color`: `rand::rng()` is a thread-local ChaCha RNG where Python
  uses the Mersenne Twister — same distribution (`randint(1, 11)` is
  uniform inclusive), different stream.

## Dependencies added
- none this pass (`rand` was already declared in the crate's Cargo.toml by
  the unit worker; the crate compiles without `odoo-http`).

## For the integrator / the lead
- The four http seams above: after http-core lands, add
  `odoo-http = { workspace = true }` to `crates/addons/utm/Cargo.toml` (the
  lead adds the line) and replace the four `todo!()`s with
  `odoo_http::requestlib::borrow_request()` reads (host / cookies) plus the
  `Response::set_cookie` of the base `_post_dispatch` convention.
- Cross-addon readers of `SELF_REQUIRED_UTM_REF` (e.g. website_links): use
  `odoo_addon_utm::models::ir_http::utm_mixin::SELF_REQUIRED_UTM_REF` /
  `self_required_utm_ref()` (the unit status file's note).
- Cross-unit runtime calls (all dynamic `recs.call(...)`, nothing to
  rewrite): `ir.http._post_dispatch` base (base addon), `ir.model.data`,
  `ir.model`, `res.users.has_group`.
