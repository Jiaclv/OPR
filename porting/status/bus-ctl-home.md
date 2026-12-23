# bus-ctl-home
- Crate: odoo_addon_bus (`crates/addons/bus/src/controllers/home.rs`)
- Source: addons/bus/controllers/home.py (38), main.py (13), websocket.py (72)
- Status: partial — all 6 `@route`s are registered as `Route`s with their
  decorator arguments, `home.py`'s `_admin_password_warn` is fully ported; the
  `todo!()` seams are the websocket server (unit bus-tls-websocket), the
  notification batches (unit bus-tls-notifications), the assets bundle object
  (unit base-assets) and the `web` Home super call (unit web-ctl-session).

## Ported
- home.py: `_admin_password_warn(uid)` — the `params['password'] != 'admin'`
  check (KeyError semantics through `req()`), the private-address guard
  (`ipaddress.ip_address(...).is_private` as a std composition, see
  Deviations), the SUPERUSER env (`req.env()?.derived(Some(SUPERUSER_ID),
  None, Some(true))`), `base.user_admin` ref, the uid check, the demo-module
  search_count guard, and the `_bus_send("simple_notification", {...})` on
  `admin.with_context(request.env(user=uid)['res.users'].context_get())`
  (the context replace through `ContextReplace`). The `_login_redirect`
  override is the `login_success` guard + the todo'd super call.
- main.py: the `/bus/get_model_definitions` route (`POST`, http, user) —
  `json.loads(model_names_to_fetch)` with the TypeError message for a missing
  parameter, the dynamic `ir.model._get_model_definitions` call, and
  `request.make_response(json.dumps(...))` — `py_json_dumps` (the Python
  default separators) and the default html content type, as in Python.
- websocket.py: all 5 routes with their decorator arguments:
  `/websocket` (http, public, cors='*', websocket=True routing entry),
  `/websocket/health` (http, none, save_session=False — the
  `json.dumps({'status': 'pass'})` body with the Content-Type/Cache-Control
  headers), `/websocket/peek_notifications` (jsonrpc, public, cors='*' — the
  `is_websocket_session` session flag, the `SessionExpiredException` mapped
  onto `session::session_expired(SESSION_TOO_OLD)`, the
  `_prepare_subscribe_data` call, the first batch of
  `fetch_bus_notification_batches`, the `itemgetter('id')` sort, the
  make_json_response of channels/notifications/has_more),
  `/websocket/on_closed` (jsonrpc, public, cors='*' — the async
  `request.cookies()` passed to `_on_websocket_closed`), and
  `/bus/websocket_worker_bundle` (http, public, cors='*' — the
  `"assets" in request.session.debug` substring check, the
  `_get_asset_bundle` call, the `_get_stream_from` token handling and the
  `stream.get_response(content_security_policy=None)` shape).
- Tests (3, all passing): the 6 routes' decorator metadata (paths, methods,
  types, auth, cors, save_session, the websocket routing flag) in file order,
  and `ip_is_private` against Python's `ipaddress.is_private` expectations.

## Not ported (todo!() in code)
- `WebsocketConnectionHandler.open_connection(request, version)`
  (websocket.py:24) — unit bus-tls-websocket (the `/websocket` handler body).
- `fetch_bus_notification_batches` (websocket.py:45) — unit
  bus-tls-notifications (the local helper `first_fetch_bus_notification_batch`
  returns the first `(notifications_by_channel, has_more)` pair; an exhausted
  iterator must yield the Python `NotificationBatch({}, False)` default).
- The assets bundle object `bundle.js()` (websocket.py:71) — the bundle cannot
  cross a dynamic call typed; the local helper `bundle_js` is the seam (needs
  the token convention of the assets unit — `bundle_js` currently calls
  `_get_asset_bundle` dynamically and then todos on the `.js()` access).
- `web.controllers.home.Home._login_redirect(uid, redirect)` (home.py:38) —
  unit web-ctl-session: the controller override chain has no Rust mechanism
  for non-route helpers, so the `web` Home port must call
  `odoo_addon_bus::controllers::home::_login_redirect` (see For the
  integrator).

## Dropped (no Rust equivalent needed)
- `class Home(WebHome)` / `class BusController(Controller)` /
  `class WebsocketController(Controller)` — controllers are data (`Route`s);
  the class structure is the `defs()` list.
- `from odoo.http.session import SessionExpiredException` — the port's
  `session::session_expired` constructor (the exception *type* is lost, see
  the http-session status file).
- `pylint: disable=unused-argument` — the `v` parameter is filtered by the
  route wrapper and unused, like in Python.

## Deviations from the Python behaviour
- The `http_route!` macro is NOT used: its route_wrapper emits `::log::warn!`
  and the `log` crate is not a dependency of this unit crate. The routes are
  built with the shim's own `odoo_http::routing_map::route(...)` (the same
  decorator sanitization) plus a local `make_route` that inlines the
  route_wrapper's `filter_kwargs` (logging through `odoo::netsvc::Logger`
  under the `odoo.http` name). The `Response::load` step of the wrapper is an
  identity for `Ok(Response)` handlers, so it is omitted.
- `ipaddress.ip_address(...).is_private` is the std composition
  (`is_private`/`is_loopback`/`is_link_local`/`is_unspecified`/`is_broadcast`
  for IPv4; loopback, unspecified, fc00::/7, fe80::/10 for IPv6). Python's
  list also covers 0.0.0.0/8, 192.0.0.0/29, 198.18.0.0/15, 100.64/10,
  2001:db8::/32, 3fff::/20, 5f00::/16 — edge ranges that do not matter for a
  login warning are treated as public. A malformed address raises the same
  internal error as Python's `ValueError`.
- `SessionExpiredException()` is raised with the canonical
  `SESSION_TOO_OLD` message so that `session::is_session_expired` recognizes
  it (the port identifies the exception by message).
- The `health` headers are built through `TryFrom<&str>` inference on
  `HeaderValue` (no `http` crate import); identical result.
- `get_model_definitions`' `**kwargs` are accepted and ignored (the Python
  signature has `**kwargs`); `health` / `on_websocket_closed` drop every
  query/form parameter with the route_wrapper warning, like Python's
  `filter_kwargs` does for their empty signatures.

## Dependencies added
- none (not allowed to edit Cargo.toml). Nothing missing for the ported
  parts. The integrator may want `http` (to build the health headers with
  `http::HeaderMap` explicitly) and `log` (if the route wrapper warning is
  moved to a `log::warn!`) — both are workspace deps, neither is in this
  unit crate's Cargo.toml.

## For the integrator
- Fill `first_fetch_bus_notification_batch` (unit bus-tls-notifications) and
  the two websocket seams (unit bus-tls-websocket: `open_connection` and the
  assets-bundle token convention of `bundle_js` — the `_get_asset_bundle`
  result must come back as an `odoo::tokens` token that the assets unit can
  take back, or the convention must be adjusted).
- Wire the `Home._login_redirect` override: `web`'s Home port (unit
  web-ctl-session) must call `bus`'s
  `controllers::home::_login_redirect(req, uid, redirect)` where its own
  `_login_redirect` would call super (the Python MRO
  `bus.controllers.home.Home -> web.controllers.home.Home`), and
  `_admin_password_warn` is already exported for it.
- If `http_route!` is later usable from addon crates (the `log` dependency
  question), the local `make_route`/`endpoint_of` can be replaced by the
  macro one-to-one (same filter_kwargs and fname strings).
