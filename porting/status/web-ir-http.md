# web-ir-http
- Crate: crates/addons/web (odoo_addon_web)
- Source: addons/web/models/ir_http.py
- Status: complete

## Ported
- ir_http.rs: the `IrHttp` extension of the abstract `ir.http` model (one
  `ModelDef`, `ModelMeta::extending(&["ir.http"]).abstract_()`), the 12 Python
  methods registered in file order, plus the tested request-independent
  helpers:
  - `is_a_bot` (user agent read from `odoo_http::root::request()`); the match
    itself is `is_bot_user_agent` (`IrHttp::BOTS` class attribute).
  - `_get_debug_modes` (the four mode names; Python returns a set, the port a
    list).
  - `_handle_debug` (query `debug` parameter → normalized session debug
    modes; the comprehension is `debug_modes_string`, using
    `odoo_tools::misc::str2bool`).
  - `webclient_rendering_context`, `color_scheme`.
  - `lazy_session_info` (`ir.module.module` demo flag).
  - `session_info`: `res.users.context_get()`, the
    `request.session.context = user_context` write-back, and the full dict
    (`session_info_dict`): uid/device salt/is_* flags, `hmac` registry hash
    (`odoo_tools::misc::hmac`, secret read from `database.secret` like
    `misc.hmac` does), user settings, partner fields,
    `web.max_file_upload_size` (default `DEFAULT_MAX_CONTENT_LENGTH`),
    `active_ids_limit` (`or 20000`), currencies, bundle params,
    translation hash (base `ir.http` methods called by name), `test_mode`,
    `view_info`, `groups`; the internal-user branch computes `user_companies`
    exactly like `web/tests/test_session_info.py` expects (allowed companies,
    disallowed ancestor companies, `child_ids` restricted to the hierarchy,
    `show_effect`).
  - `get_frontend_session_info` (`frontend_session_info_dict`).
  - `get_currencies` (deprecated; calls `res.currency.get_all_currencies`).
  - `SessionInfoRequest::from_session` packs the `request.session` fields the
    dicts read (uid, context, debug, device salt, profile keys).
- Tests (17, no database): pure helpers (bot user agents, cids, debug modes,
  session-debug truthiness, `from_session`), the model methods that do not
  need the request, the key order of both session info dicts, the
  debug-mode/`bundle_params` branches, the device-salt condition,
  `active_ids_limit` fallback, the `user_companies` structure of
  `web/tests/test_session_info.py`, and the "needs a bound request" behavior.
  Fixture: `Registry::init` + `Environment::detached` + stub methods reading
  canned answers from the environment context + caches primed with
  `Cache::set` (`update_cache` still panics on relational fields in
  odoo-orm); async driven by a local no-op-waker `block_on` (the unit crate
  has no tokio dev-dependency).

## Not ported (todo!() in code)
- `_sanitize_cookies` (ir_http.py:29) — needs odoo-http: `Request::cookies`
  is a read-only `OnceLock` cache with no write-back; http-core already skips
  the base hook (requestlib.rs:798). The `cids` normalization itself is
  `sanitize_cids()` (tested).
- `_pre_dispatch` (ir_http.py:63) — the dispatcher calls the model's
  `_pre_dispatch` with the matched `Route` and the route args, a calling
  convention that does not flow through the `method!` convention yet (unit
  http-dispatch); the body must call `super()._pre_dispatch(rule, args)`
  (unit base-ir-http) then `_handle_debug`.
- `_post_logout` (ir_http.py:68) — needs odoo-http: `FutureResponse` has no
  cookie setter yet (see odoo-http dispatcher.rs) —
  `request.future_response.set_cookie('cids', max_age=0)`.

## Dropped (no Rust equivalent needed)
- The `@deprecated` decorator of `get_currencies` — dropped like
  `odoo_tools::func` does; the deprecation note is kept in the doc comment
  (Python's call-time `DeprecationWarning` has no equivalent here).

## Deviations from the Python behaviour
- `_get_debug_modes` returns a list instead of a set (only membership is
  consumed).
- `bundle_params.lang` reads `user_context['lang']`, equivalent to the
  Python `request.session.context['lang']` read after the session-context
  write-back (documented at the read site).
- `server_version_info` is the 5-element tuple of `odoo::release` constants,
  like the already-ported web controllers (Python carries a trailing 6th
  `''` dist element that `release.rs` does not model).
- The unit tests run against a stub registry, not a database; the canned
  answers mirror the Python behavior (ICP parameters, `context_get`,
  `_get_cached_web_translations_hash` returning `''` on a cold cache, ...).

## Dependencies added
- None (`odoo-http` was already in the crate's dependency table).

## For the integrator
- `session_info_dict` calls these base `ir.http` methods by name — they must
  exist in the composed class (unit base-ir-http):
  `_get_web_translations_modules`, `_get_web_translations_lang`,
  `_get_cached_web_translations_hash`. No code change needed here once they
  are ported.
- Replace the `_pre_dispatch` `todo!` once http-dispatch defines how the
  matched rule/args reach the model method; it calls `cx.call_super` then
  `recs.call("_handle_debug", ...)`.
- `_sanitize_cookies` needs a cookies write-back (or a sanitize hook in the
  http-core cookie parsing); `_post_logout` needs `FutureResponse::set_cookie`
  — both are odoo-http gaps, not web code.
- `is_a_bot`/`_handle_debug`/`session_info`/`get_frontend_session_info` panic
  outside a bound request, exactly like reading `odoo.http.request` outside a
  worker; web-ctl-session's controllers call them through the request env.

## Integration pass (2026-12-23)
- `_pre_dispatch` is implemented (`cx.call_super` then `_handle_debug` — the
  base addon now carries the super) and `_post_logout` sets the `cids` cookie
  on `request.future_response()` (odoo-http's `FutureResponse::set_cookie`);
  both registrations gained `.model()` like the base classmethods.
- `_sanitize_cookies` calls super and keeps its `todo!` body (the request's
  parsed cookies are a read-only cache with no write-back in odoo-http).
