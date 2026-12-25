# iap-mdl-iap_account
- Crate: odoo_addon_iap (`crates/addons/iap/src/models/iap_account.rs`)
- Source: addons/iap/models/iap_account.py (384), iap_enrich_api.py (39),
  iap_service.py (21), iap_service_pack.py (23), res_config_settings.py (8)
- Status: partial — all 5 classes are registered with their fields and all 22
  methods; the `todo!()` seams are the calls into `iap_tools`, the `requests`
  HTTP posts, `hashlib.sha1`, `uuid.uuid4()` and `odoo.modules.module.current_test`
  (the crates are missing from this unit crate's Cargo.toml / belong to other units).

## Ported
- iap_account.rs: the 5 `ModelDef`s in Python file order — `IapAccount`
  (`iap.account`, 15 fields incl. the related/computed ones and the implicit
  m2m tables, 19 methods with their decorators: 2 computes + depends, the
  constrains, `create_multi` create, the 8 `@api.model` ones),
  `IapEnrichApi` (`iap.enrich.api`, AbstractModel, `_DEFAULT_ENDPOINT` as an
  associated const), `IapService` (`iap.service` + `_unique_technical_name`
  constraint, the name is the class attribute name per `TableObject
  __set_name__`), `IAPServicePack` (`iap.service.pack` + its constraint +
  `_compute_display_name`), `ResConfigSettings` (pure `res.config.settings`
  TransientModel extension with `iap_action_view_my_services`).
- The bodies: `_compute_balance` / `_compute_is_balance_below_warning_threshold`
  / `validate_warning_alerts` (the Python reads `self.warning_user_ids` inside
  the loop, kept as written) / `web_read` (super passthrough) / `action_manage`
  / `action_rotate_token` (try_lock_for_update, both HTTP legs, the
  `test_enable` + `current_test` commit gate) / `write` (the disable_iap_update
  guard, the warning_emails build with `user.lang or get_lang(env).code`,
  iap_jsonrpc with the warning log) / `_get_account_information_from_iap`
  (current_test guard, the per-token `filtered` with `hmac.compare_digest` —
  `odoo_tools::misc::hash::consteq_str`, the `link_to_service_page` pop, the
  write with `disable_iap_update` context, the service pack reset with
  `Command.create` triples) / `_get_account_info` / `create` (the sudo name
  default and the `+disabled` neutralization) / `get` (both `with
  self.pool.cursor()` blocks through `Registry::cursor(false)` +
  `Cursor::autoclose`, the env-with-other-cursor via `Environment::new`,
  the token smuggled into `self`'s cache with `Cache::set(..., dirty=false)`,
  the `force_create` paths, the company filter) / `get_account_id` /
  `get_credits_url` / `_hash_iap_token` / `action_buy_credits` /
  `action_open_iap_account` / `action_view_my_services` /
  `get_config_account_url` / `get_credits`, `_contact_iap` / `_request_enrich`,
  `_compute_display_name`.
- Tests (7, all passing): the balance display (rounding + Python `str(float)`
  shape), the `get()` domain shape, the neutralized token, the
  `_get_account_info` mapping, the `_DEFAULT_ENDPOINT` const, the `defs()`
  order (the pure extension has no `_name`), and the `iap.account` field set
  in class order through a `Registry::init` + `Environment::detached` fixture.

## Not ported (todo!() in code)
- `iap_tools.iap_get_endpoint` / `iap_tools.iap_jsonrpc` (iap_account.py:96,
  155, 175, 379; iap_enrich_api.py:20) — unit iap-tls-iap_tools (the
  coordinator confirmed it is ported: `iap_jsonrpc` is async, errors are
  `IapError`, the test switch is `CURRENT_TEST`). The port wraps them in local
  helpers `iap_get_endpoint` / `iap_jsonrpc` whose only job is the seam; the
  `except RequestException` branches are ported around them (they currently
  treat *any* error as a transport error — Python re-raises non-RequestException,
  not distinguishable through `OdooError`).
- `requests.post` + `raise_for_status` + `resp.json()` (iap_account.py:100,
  122, 296, 340) — the `reqwest` crate is missing from this unit crate's
  Cargo.toml (it IS already in `crates/addons/iap/Cargo.toml` under the
  porting marker). The four call sites go through the local helper
  `requests_post_json(url, json, timeout)` which merges the three Python lines
  and must be filled with reqwest.
- `hashlib.sha1(...).hexdigest()` (iap_account.py:314, `_hash_iap_token`) —
  the `sha1` crate is missing from the unit crate's Cargo.toml and from
  `crates/addons/iap/Cargo.toml`; the helper `sha1_hexdigest` is the seam.
- `uuid.uuid4().hex` default of `account_token` (iap_account.py:36) — the
  `uuid` crate is missing from the unit crate's Cargo.toml (it IS in the addon
  crate's Cargo.toml); the field default closure (`DefaultFn`) is the seam.
- `odoo.modules.module.current_test` (iap_account.py:116, 255, 290) — unit
  modules-loading; the helper `module_current_test` is the seam. The
  `tools.config['test_enable']` halves of the conditions are ported
  (`odoo::config::config().get("test_enable")`), so the Python short-circuit
  order is preserved.

## Dropped (no Rust equivalent needed)
- `if typing.TYPE_CHECKING` — none in these files.
- The `_()` / `self.env._(...)` translation calls — the English text as written.
- `_logger.exception(...)` — the port logs the message at error level through
  `odoo::netsvc::Logger` without the traceback argument.

## Deviations from the Python behaviour
- Logging: `_logger = logging.getLogger(__name__)` becomes `odoo::netsvc::Logger`
  instances named like the Python loggers (`odoo.addons.iap.models.iap_account`),
  because the `log` crate is not a direct dependency of this unit crate. When
  the integrator adds `log` (already in the addon crate's Cargo.toml), these
  can become `log::warn!(target: ...)` macros.
- `secrets.compare_digest` is ported as `odoo_tools::misc::hash::consteq_str`
  (byte comparison, ASCII-only semantics like Python); a non-string account
  token filters out instead of raising the Python `TypeError`.
- `round(x, 4)` of the balance computations is
  `odoo_tools::float_utils::float_round(x, Some(4), None, HalfEven)` — the
  epsilon tie-break of Odoo's own `float_round` may differ from CPython's
  builtin `round` on exact decimal ties.
- `f"{balance_amount} ..."` uses `Value`'s Python-shaped `str(float)`
  (`py_float_repr`), so `2.0` renders as `2.0`.
- `account_token.split('+')[0]` on a non-string token raises an internal error
  (Python: `AttributeError`); `get_config_account_url`'s `env.ref` raises an
  internal error when `iap.iap_account_menu` is missing (Python: `ValueError`).
- The first `with self.pool.cursor()` block returns the updated `accounts`
  recordset from the autoclose closure; the Python assigns inside the with
  block — same effect.
- `write()`'s iap_jsonrpc failure is logged for *any* error (see the todo list).

## Dependencies added
- none (not allowed to edit Cargo.toml). Needed by the integrator:
  - `reqwest` and `uuid` — already in `crates/addons/iap/Cargo.toml`, missing
    from the generated unit crate's Cargo.toml (a regeneration fixes it);
  - `sha1` — missing from BOTH `crates/addons/iap/Cargo.toml` and the unit
    crate (add `sha1 = { workspace = true }` to the addon crate, then
    regenerate);
  - `log` — already in the addon crate's Cargo.toml (optional: only needed if
    the `Logger` helpers are converted to `log::` macros).

## For the integrator
- Fill the seams `iap_get_endpoint` / `iap_jsonrpc` (unit iap-tls-iap_tools:
  the ported functions are async, `iap_jsonrpc(url, params, timeout) ->
  OdooResult<Value>` — map `IapError` onto `OdooError`), `requests_post_json`
  (reqwest: POST json + raise_for_status + resp.json()), `sha1_hexdigest`,
  the `account_token` default closure and `module_current_test` (unit
  modules-loading). All seams are single-helper functions at the top of the
  file, everything else around them is ported.
- The unit crate's Cargo.toml predates the reqwest/log/uuid additions to
  `crates/addons/iap/Cargo.toml` — regenerate the unit crates (or add the
  three deps) before filling the seams; `sha1` must be added to the addon
  crate first.

## Integration pass (iap-integration, 2026-12-25)
- **All six seams of this file are filled** exactly as the note above
  spelled out (`reqwest`/`uuid`/`sha1` were meanwhile added to
  `crates/addons/iap/Cargo.toml` below the marker, and the integration
  scratch crate carries the same four deps):
  `iap_get_endpoint` / `iap_jsonrpc` call
  `crate::tools::iap_tools::*` (same crate now; the `IapError` →
  `OdooError` mapping through the tools unit's `From` impl, Python defaults
  `method='call'`, `timeout=15`, `raise_user_error=False`),
  `requests_post_json` is reqwest POST-json + `error_for_status()` +
  `.json()`, `sha1_hexdigest` is the `sha1` crate, the `account_token`
  default is `uuid::Uuid::new_v4().simple()`, and `module_current_test`
  reads `crate::tools::iap_tools::current_test()` (the tools unit's
  stand-in for `modules.module.current_test`).
- The unused module-local `DEFAULT_ENDPOINT` (iap_account.py:22) is NOT
  mirrored anymore: Python never uses this copy in iap_account.py (the
  resolution reads `iap_tools.DEFAULT_ENDPOINT`) — the port keeps only the
  owner in `tools::iap_tools`, with a comment at the old site (this was the
  one dead-code warning of the first integrated build).
- The crate compiled and tested as a whole: `u.cmd iap-integration check`
  zero errors / zero warnings; `u.cmd iap-integration test` 15 passed,
  0 failed. No `todo!()` remains in this file.
