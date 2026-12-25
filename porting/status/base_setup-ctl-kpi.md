# base_setup-ctl-kpi
- Crate: odoo_addon_base_setup (`crates/addons/base_setup/src/controllers/kpi.rs`)
- Source: addons/base_setup/controllers/kpi.py, main.py
- Status: partial — both controller files are ported with their routes; the
  seams are the two `todo!()`s listed below (the KPI provider loading and the
  api-key helper of the base addon).

## Ported
- kpi.rs: `_db_kpi_summary(database, api_key)` (kpi.py:74) — the full flow:
  `db_connect` with the `psycopg2.Error` → `OdooError::Sql` → "behave as if
  the database does not exist" mapping, the `with cursor as cr` body through
  `Cursor::autoclose`, the base-version probe (`SELECT latest_version FROM
  ir_module_module WHERE name = 'base'`, the `startswith(release_series)`
  mismatch short circuit with the error log), the api-key check, the provider
  loop (result extension, the `except Exception` error entry with
  addon/provider/message, the `finally` rollback guarded by `current_test`),
  and the users SQL (`SELECT u.id, p.name, u.login, (SELECT MAX(create_date)
  ...) ... WHERE u.active AND not u.share`) with `dictfetchall`; the
  `KpiController.kpi_summary` handler `/kpi/summary` (the >500 credentials
  `ValidationError("Too many credentials")`, the per-database `except
  Exception` logging, the result dict) with its `Route` (`type='jsonrpc'`,
  `auth='none'`, `save_session=False`, the decorator's readonly default
  `auth == 'none'`).
- kpi.rs (main.py): the `BaseSetup` routes `/base_setup/data`
  (`base_setup_data`: the `has_group('base.group_erp_manager')` AccessError
  guard — `self.env` is the `Controller.env` property, i.e. `request.env`;
  the three raw SQL probes for active/pending counts and the pending users,
  `_action_show` on the browsed users, the 4-key result dict) and
  `/base_setup/demo_active` (`base_setup_is_demo`: the
  `ir.module.module.search_count([('demo', '=', True)])` boolean) with their
  `Route`s (`type='jsonrpc'`, `auth='user'`, readonly False).
- The `credentials` binding with Python's TypeError semantics (missing
  argument, malformed pairs) and the JSON result returned as a raw body (the
  JSON-RPC envelope is the dispatcher's job).
- Tests (4 passing, 1 ignored): the routes against the Python decorators
  (paths, types, auth, save_session, csrf/readonly defaults), the credentials
  binding errors, the 500-credentials ValidationError, the unique route
  paths, and `_db_kpi_summary` ignoring a non-connectable database
  (`#[ignore = "needs PostgreSQL"]`: the port's pool acquire waits for its
  timeout when no server answers).

## Not ported (todo!() in code)
- `_get_kpi_providers` (kpi.py:21) — scans `Manifest.all_addon_manifests()`
  and dynamically imports the hook functions (unit modules-loading); a Rust
  port also needs a static KPI-provider registration hook (the port's
  counterpart of dynamic imports), so the loader keeps its signature and a
  `todo!()`. The provider loop that consumes it is fully ported and becomes
  reachable as soon as the loader returns providers.
- `_check_apikey_credentials` (kpi.py:102) — the module-level helper of
  `base/models/res_users.py`; the canonical port is
  `odoo_addon_base::models::res_users_2::res_users::check_apikey_credentials`
  (unit base-res-users-2), which this unit crate cannot reach (odoo_addon_base
  is not in the unit's dependency list).
- `current_test` (kpi.py:123) — `odoo.modules.module.current_test` (unit
  modules-loading); unreachable until the provider loop runs.

## Dropped (no Rust equivalent needed)
- The `@cache` of `_get_kpi_providers` (a process-wide cache of the loader —
  goes with the loader port; a `OnceLock` static is the natural shape).
- The `from odoo.http import request` of main.py — the handlers take the
  `Request` the dispatcher hands them (`req.env()`).
- `_()` — the English text ("Access Denied").

## Deviations from the Python behaviour
- `kpi_summary(self, credentials)` reads `credentials` from the JSON kwargs
  (falling back on the bound path arguments); Python binds it from
  `request.params` positionally or by keyword — same shapes, one fallback
  order fixed.
- The handlers return the raw JSON body; the JSON-RPC
  `{"jsonrpc": "2.0", "id": ..., "result": ...}` envelope is the
  JsonRPCDispatcher's (unit http-dispatch).
- `save_session=False` is the typed `Route.save_session` field;
  `readonly` is written as the decorator's default (`auth == 'none'`) — the
  same values `_check_and_complete_route_definition` computes.

## Dependencies added
- none (the unit compiles with the scratch crate's existing dependency list;
  `log` is not a dependency, so `_logger` is `odoo::logging::Logger::new`
  with the Python logger name).

## For the integrator
- Replace the `_check_apikey_credentials` todo with
  `odoo_addon_base::models::res_users_2::res_users::check_apikey_credentials(
  &cr, "rpc", api_key, "res_users_apikeys")` once the base addon crate is a
  dependency (the real crate manifest already carries `odoo_addon_base`).
- Replace the `_get_kpi_providers` todo with the manifest scan (unit
  modules-loading) plus a static provider registry; wire `current_test` to
  the modules crate's test flag.

## Integration pass (base_setup-integration, 2026-12-25)
- `_check_apikey_credentials` is no longer a `todo!()`: it calls
  `odoo_addon_base::models::res_users_2::res_users::check_apikey_credentials`
  (`&cr, "rpc", api_key, "res_users_apikeys"` — async: the wrapper gained
  `async` and the caller inside `Cursor::autoclose` awaits it), exactly as
  the note above spelled out.
- The crate compiled and tested as a whole: `u.cmd base_setup-integration
  check` zero errors / zero warnings; `u.cmd base_setup-integration test`
  9 passed, 0 failed, 1 ignored (the pre-existing needs-PostgreSQL probe).
- `_get_kpi_providers` and `current_test` stay `todo!()`: they need
  odoo-modules (not a dependency of the crate — the lead adds the line) and,
  for the provider loading, a static registration convention; see
  base_setup-integration.md "For the integrator".
