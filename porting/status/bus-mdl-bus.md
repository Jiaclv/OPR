# bus-mdl-bus
- Crate: odoo_addon_bus (`crates/addons/bus/src/models/bus.rs` + `bus/`
  submodule directory: `extensions.rs`, `ir_websocket.rs`, `res_extensions.rs`)
- Source: addons/bus/models/bus.py (184), bus_listener_mixin.py (25),
  ir_attachment.py (11), ir_http.py (28), ir_model.py (36), ir_qweb.py (11),
  ir_websocket.py (108), res_groups.py (8), res_partner.py (12),
  res_users.py (8), res_users_settings.py (11)
- Status: partial — all 11 classes are registered with fields and all 24
  methods; the `todo!()` seams are the websocket server / dispatcher (unit
  bus-tls-websocket / bus-tls-bus_dispatcher) and the notification fetcher /
  json dump (unit bus-tls-notifications).

## Ported
- bus.rs (entry): the module level of bus.py — `DEFAULT_GC_RETENTION_SECONDS`,
  `ODOO_NOTIFY_FUNCTION` (env var, `LazyLock`), `get_notify_payload_max_length`
  (the ValueError warning path), `NOTIFY_PAYLOAD_MAX_LENGTH`, the
  `SKIP_NOTIFICATION` sentinel and `channel_with_db` / `get_notify_payloads`.
- bus.rs: `BusBus` (`bus.bus`: channel/message fields + `create_date`
  `index=True`): `_gc_messages` (`@api.autovacuum` — get_int with default,
  `fields.Datetime.now() - timedelta` via `odoo_orm::fields_temporal::datetime_now`,
  the direct DELETE), `_sendone` (`@api.model` — `_ensure_hooks`, the
  res.partner deprecation warning, the `precommit.data` tuple list),
  `_prepare_payload` (the identity default returning the payload, the
  `SKIP_NOTIFICATION` contract in the docstring), `_ensure_hooks` (the
  precommit hook installed through `Callbacks::add`, data key
  `bus.bus.values`), `_ensure_notify_hook` (the postcommit `OrderedSet` merge
  and the `notify` hook), `_poll` (`@api.model` — fetch +
  `sorted(..., key=notif["id"])`), `_bus_last_id` (search order id desc
  limit 1, `last.id if last else 0`). The hook bodies `create_bus_hook` /
  `notify_hook` are ported verbatim (payload prep through the dynamic
  `_prepare_payload` call, the `values` build, the sudo create, the
  NOTIFY query `SQL("SELECT %s('imbus', %s)", SQL.identifier(ODOO_NOTIFY_FUNCTION), payload)`
  through `odoo_tools::sql` on a fresh `db_connect(config['db_system'])`
  cursor with `autoclose`).
- bus.rs: `BusListenerMixin` (`bus.listener.mixin`, AbstractModel) —
  `_bus_send(notification_type, message, /, *, subchannel=None)` (the assert +
  ensure_one mapped onto the record-channel encoding, the `(record, subchannel)`
  tuple) and `_bus_channels()` (`return self`, one record channel per record).
- bus/extensions.rs: `IrAttachment` (`_name = _inherit = ["ir.attachment",
  "bus.listener.mixin"]`, `_bus_channels` → `env.user._bus_channels()`),
  `IrHttp` (pure extension of `ir.http`: `_get_bus_session_info(with_last_id)`,
  `get_frontend_session_info` `@api.model` and `session_info` inserting
  `bus_info` into the super dict), `IrModel` (pure extension:
  `_get_model_definitions` — the `fields_get(attributes={...})` call, the
  relation filter, `pool.field_inverses` via `Registry::field_inverses()`, the
  `has_field_access(field, 'read')` check on the inverse models, the
  `many2one_reference` `model_name_ref_fname`), `IrQWeb` (pure extension:
  `_get_bundles_to_pregenarate` with the super tuple and the
  `bus.websocket_worker_assets` set union).
- bus/ir_websocket.rs: `IrWebsocket` (`ir.websocket`, AbstractModel) —
  `_build_bus_channel_list` ('broadcast', `all_group_ids`, the session.uid
  branch with partner + user channels), `_serve_ir_websocket` (the documented
  no-op), `_prepare_subscribe_data` (the all-strings ValueError, the
  `_bus_last_id` sudo read, the invalid/bool `last` warning, the
  `last > bus_last_id` clamp, the OrderedSet of `channel_with_db`-ed channels),
  `_subscribe` (the check_outdated search, the two `send_worker_internal_message`
  seams, `dispatch.subscribe` seam), `_on_websocket_closed` (no-op),
  `_authenticate` (the `@classmethod` registered as a model method — every line
  uses `wsrequest`, so the body is the todo).
- bus/res_extensions.rs: `ResGroups` (`_name = _inherit = ["res.groups",
  "bus.listener.mixin"]`, mixin only), `ResPartner` (extension +
  `_bus_channels` → `sudo().with_context(active_test=True).user_ids._bus_channels()`),
  `ResUsers` (extension, mixin only), `ResUsersSettings` (extension +
  `_bus_channels` → `user_id._bus_channels()`).
- Tests (5, all passing): `channel_with_db` (string / record / record+sub /
  passthrough), `get_notify_payload_max_length` (default, garbage, valid env
  var), the `SKIP_NOTIFICATION` marker, the `defs()` order with the
  name/extension mix of the 11 classes, and the `bus.bus` field set/order
  through a registry fixture.

## Not ported (todo!() in code)
- `bus.tools.notifications.json_dump` (bus.py:63, 131-132) and
  `fetch_bus_notifications` (bus.py:174) — unit bus-tls-notifications. The
  seams are the local helpers `json_dump` / `fetch_bus_notifications`; the
  `create_bus_hook` / `notify_hook` / `_poll` bodies around them are fully
  ported and light up when the helpers are filled.
- `bus.websocket.wsrequest` — unit bus-tls-websocket: `req = request or
  wsrequest` of `_build_bus_channel_list` (ir_websocket.py:29), the whole
  `_authenticate` body (ir_websocket.py:104), and
  `wsrequest.ws.send_worker_internal_message` (ir_websocket.py:91, 95, the
  local helper `send_worker_internal_message`).
- `bus.bus_dispatcher.dispatch.subscribe` (ir_websocket.py:96) — unit
  bus-tls-bus_dispatcher (the stub of `bus_dispatcher.rs` names that unit).
- `WebsocketConnectionHandler._VERSION` (ir_http.py:14) — unit
  bus-tls-websocket (the local helper `websocket_connection_handler_version`).

## Dropped (no Rust equivalent needed)
- Python `OrderedSet` for the channel sets — the port keeps an insertion-ordered
  dedup map (`Object` keyed by `py_repr`); `Value` is not `Hash`, so
  `odoo_tools::misc::OrderedSet<Value>` is not usable. Insertion order and
  dedup semantics are kept.
- `_logger` of bus.py / ir_websocket.py — `odoo::netsvc::Logger` instances
  (see Deviations).

## Deviations from the Python behaviour
- Record channels cross the dynamic calls as `("model_name", id)` tuples
  (`("model_name", id, subchannel)` for the Python `(record, subchannel)`
  tuples) — a `Records` cannot be stored in a `Value`. `channel_with_db`
  converts them to the Python shape `(dbname, model, id[, sub])`. A 2-tuple
  channel that is not a record passes through unchanged in Python; in the
  port a 2-tuple `(str, int)` is indistinguishable from a record channel and
  is converted. All in-tree producers go through `_bus_send`/`_bus_channels`
  (this unit), so the convention is internally consistent; external `_sendone`
  callers (mail.discuss, html_editor, ...) must encode record channels the
  same way.
- `SKIP_NOTIFICATION = object()` crosses as the string
  `bus::models::bus::SKIP_NOTIFICATION = "__bus_skip_notification__"`;
  `mail.models.discuss.bus._prepare_payload` (unit mail) must return that
  marker to cancel a notification.
- Logging through `odoo::netsvc::Logger` named like the Python loggers (the
  `log` crate is not a dependency of this unit crate).
- The `notify_hook`'s NOTIFY connection is
  `odoo::sql_db::db_connect(config().get("db_system"), false, false)` + one
  cursor per hook run (`Cursor::autoclose` = the Python `with ... .cursor()`).
- `_prepare_subscribe_data` returns `{"channels": [..], "last": int}` — the
  Python `OrderedSet` serialises as an ordered array.

## Dependencies added
- none (not allowed to edit Cargo.toml). Nothing missing: the unit compiles
  with the existing deps (`odoo-tools`, `odoo-orm`, `odoo-http`, `chrono`).
  Optional for the integrator: `log` (to turn the `Logger` helpers into
  `log::` macros — the bus crate's Cargo.toml does not have it yet).

## For the integrator
- Fill `json_dump` / `fetch_bus_notifications` once unit bus-tls-notifications
  lands (keep the compact `separators=(",", ":")` + `json_default` shape of
  `json_dump` — NOT `py_json_dumps`), and the three websocket seams
  (`wsrequest`, `WebsocketConnectionHandler._VERSION`,
  `send_worker_internal_message`) plus `dispatch.subscribe` (unit
  bus-tls-bus_dispatcher per the `bus_dispatcher.rs` stub).
- The `SKIP_NOTIFICATION` and record-channel conventions of this file must be
  adopted by the units overriding `_prepare_payload` (mail/discuss) and by
  every `_sendone` / `_bus_send` caller passing record channels.
- `IrWebsocket._authenticate` is registered as a model method (the Python
  `@classmethod` is called by the websocket layer through the registry; `recs`
  stands for `cls`).
