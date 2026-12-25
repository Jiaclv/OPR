# iap-integration
- Crate: odoo_addon_iap (the whole `crates/addons/iap/**`)
- Source: addons/iap/models/ (iap_account.py 384, iap_enrich_api.py 39,
  iap_service.py 21, iap_service_pack.py 23, res_config_settings.py 8) and
  tools/iap_tools.py — the units iap-mdl-iap_account and iap-tls-iap_tools
- Status: complete — the crate is one coherent compiling, tested unit; the
  only remaining runtime gap is the `current_test` flag, which lives in
  `tools::iap_tools` until odoo-modules grows the real one.

## Integration pass (what was connected)
- Module tree: `lib.rs` declares `mod models;` + `pub mod tools;` (the
  Python `__init__.py` imports both packages); `models.rs::all()` aggregates
  `iap_account::defs()` (the 5 classes in Python file order) and
  `tools.rs` declares `iap_tools`. The unit scratch crate's `#[path]`
  hand-fix (5 → 6 `../` under the tools wrapper, see the iap-tls status
  file) is not needed in the real tree — `tools.rs` sits at `src/tools.rs`
  with its `iap_tools.rs` child resolving normally.
- **The six model-unit seams filled** (all dependencies were already in
  `crates/addons/iap/Cargo.toml` below the marker):
  - `iap_get_endpoint` (iap_account.py:96) now calls
    `crate::tools::iap_tools::iap_get_endpoint(recs.env())`.
  - `iap_jsonrpc` (iap_account.py:155, 175, 379) calls
    `crate::tools::iap_tools::iap_jsonrpc(url, "call", params, timeout,
    raise_user_error=false)` with the Python defaults (`method='call'`,
    `timeout=15`) and maps `IapError` onto `OdooError` through the tools
    unit's `From` impl.
  - `requests_post_json` (iap_account.py:100, 122, 296, 340) is reqwest:
    POST json + `error_for_status()` (the `raise_for_status()`) + `.json()`,
    per-call client, errors as `OdooError::internal` (the callers treat any
    error as a transport failure, exactly like the ported
    `except RequestException` branches).
  - `module_current_test` (iap_account.py:116, 162, 255, 290) reads
    `crate::tools::iap_tools::current_test()` — the tools unit's
    `CURRENT_TEST` stand-in is the port of `modules.module.current_test`
    until the module machinery grows the real flag (see below).
  - `sha1_hexdigest` (iap_account.py:314) is the `sha1` crate:
    `Sha1::new()` + update + hex bytes (`hexdigest()`).
  - the `account_token` default (iap_account.py:36) is
    `uuid::Uuid::new_v4().simple().to_string()` (`uuid.uuid4().hex`).
- **The unused local `DEFAULT_ENDPOINT` copy removed** (iap_account.py:22):
  Python defines the constant in iap_account.py but never uses it there
  (the endpoint resolution reads `iap_tools.DEFAULT_ENDPOINT`,
  iap_tools.py:14/91, and nothing imports the iap_account one); the port
  keeps only the owner (`crate::tools::iap_tools::DEFAULT_ENDPOINT`) with a
  comment at the old site. This was the one `dead_code` warning of the
  first integrated build.
- The "需要 log 的路由宏" seam of the task list needs no work here: the
  tools unit's `log::info!`/`log::warn!` macros were already wired and
  `log = { workspace = true }` is in the crate's Cargo.toml; the model unit
  keeps its `odoo::netsvc::Logger` (its documented deviation).
- Verification: `u.cmd iap-integration check` — first pass compiled with 1
  `dead_code` warning (the `DEFAULT_ENDPOINT` copy above, zero errors);
  after the removal, zero errors, zero warnings. `u.cmd iap-integration
  test` — 15 passed, 0 failed.

## Not ported (todo!() still in code — by owner)
- none in this crate: `models/iap_account.rs` and `tools/iap_tools.rs`
  carry no `todo!()`. The runtime gap is the `current_test` flag of
  `tools::iap_tools` — a static that nothing sets outside the unit's tests,
  until odoo-modules ports `modules.module.current_test` (then
  `iap_account.rs::module_current_test` and `iap_tools.rs` switch to it in
  one place each).

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status files, plus the `DEFAULT_ENDPOINT`
  removal described above)

## Deviations from the Python behaviour
- (unchanged from the unit status files; the iap_jsonrpc wrapper collapses
  the Python exception types into `OdooError` as the unit documented — the
  `InsufficientCreditError` message survives as the user-error text)

## Dependencies added
- none this pass (`reqwest`, `log`, `uuid`, `sha1` were already in the
  crate's Cargo.toml below the marker; the integration scratch crate's
  generated Cargo.toml carries the same four).

## For the integrator / the lead
- `modules.module.current_test` (odoo-modules, unit modules): once the flag
  exists, move `tools::iap_tools::CURRENT_TEST`/`current_test()` to it and
  point `iap_account.rs::module_current_test` at it (the tools unit's
  "For the integrator" note says the same).
- Cross-unit runtime calls (all dynamic `recs.call(...)`, nothing to
  rewrite): `ir.config_parameter.get_str/get_bool`,
  `iap.service.pack` search/unlink, `res.users.has_group`, `env.ref`
  data records, `res.users._bus_send` (mail), `get_lang` (odoo-orm).
- Consumers of the tools module from other crates: `iap_jsonrpc`,
  `iap_get_endpoint`, `mail_prepare_for_domain_search`,
  `_STATES_FILTER_COUNTRIES_WHITELIST` are `pub` under
  `odoo_addon_iap::tools::iap_tools`; Python's compatibility re-exports in
  `iap/__init__.py` (`jsonrpc`, `InsufficientCreditError`) resolve to the
  same paths.
