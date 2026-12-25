# mail-ctl-thread
- Crate: odoo_addon_mail (`crates/addons/mail/src/controllers/thread.rs` + the
  `thread/` submodule directory: `shared.rs`, `webclient.rs`, `webmanifest.rs`,
  `websocket.rs`, `discuss_channel.rs`, `discuss_gif.rs`,
  `discuss_messaging_menu.rs`, `discuss_public_page.rs`, `tests.rs`)
- Source: addons/mail/controllers: thread.py (306), webclient.py (236),
  webmanifest.py (19), websocket.py (25), discuss/channel.py (372),
  discuss/gif.py (122), discuss/messaging_menu.py (186),
  discuss/public_page.py (155)
- Status: complete — every Python symbol of the eight files is ported; the
  remaining `todo!()`s are the cross-unit call seams listed below (their
  functions keep the Python shape and everything around them is ported).

## Ported
- thread.rs (entry, thread.py): the `ThreadController` classmethods
  `_get_message_with_access` (22), `_get_thread_with_access_for_post` (43,
  the `_mail_get_operation_for_mail_message_operation` loop with the
  `filtered_domain` break / `else` fallthrough), `_get_thread_with_access`
  (57, the `_get_allowed_access_params` strong-parameter filter),
  `_prepare_message_data` (159: the allowed-params filter, the create-branch
  access_mode resolution, the `_is_internal` / sudo-`has_access` branches with
  the `comment`/`mt_comment` fallback and the `setdefault`, the attachment
  ownership `UserError`, the recipients/CC/role_ids resolution with the
  `verify_limited_field_access_token` mention tokens), `_can_edit_message`
  (289) and `_store_thread_follow_fields` (305, the
  `from_method("_store_thread_fields", request_list=...)`); the eight
  `@mail_route` routes in decorator order (`/mail/thread/recipients`,
  `.../get_suggested_recipients`, `/mail/partner/from_email`,
  `/mail/read_subscription_data` with the subtype store + the
  `relation_field` parent resolution + the 4-key sort,
  `/mail/message/post` with the store context token, the canned-response
  `UPDATE ... FOR NO KEY UPDATE SKIP LOCKED`, the discuss.channel persona
  branch and the autofollow context,
  `/mail/message/update_content`, `/mail/thread/unsubscribe`,
  `/mail/thread/subscribe` — each returning the store as its JSON data); the
  unit-level `defs()` (all routes of the eight files, in Python file order)
  and `store_handler_specs()` (all `@store_handler` registrations).
- thread/shared.rs: the dynamic-call plumbing (`ret_value` / `ret_object` /
  `ret_records`, `ids_of` / `rec_ids_value` / `record_dict_key`), the domain
  leaf builders (`leaf` / `domain` — the `v!` macro cannot carry `Value`
  elements), `py_int`, `filter_kwargs` / `without_keys` (the
  `filter_kwargs(endpoint, params)` of the route wrapper),
  `config_param_str` / `config_param_bool`, `current_persona`
  (`res.users._get_current_persona` read back as recordsets),
  `context_value` (the Python `request.env.context[key]` subscript with its
  `KeyError`), `endpoint_of` / `make_route` / `make_mail_route` (the `route`
  decorator + kwargs filter; `make_mail_route` wraps the handlers with
  `tools/discuss::routes::mail_route`), `one_with_value` / `many_with_value`
  / `many_with_ids_value` (the `res.one(field_name, fields, value=<recordset>)`
  / `res.many(...)` shapes: the relation is built on the records and carried
  by an `Attr` under the data key, exactly the `_copy_with_records` outcome),
  `new_store`, `store_as_dict` (see Deviations) and `class_inherits_model`
  (the `isinstance(records, registry["mail.thread"])` check of
  webclient.py:31 as the `_inherit`/`_inherits` closure over
  `registry.models_meta`).
- thread/webclient.rs: `_process_request_loop` (16: the messages context
  aggregation, the super dispatch seam, the inbox branch with the
  `mail.thread` isinstance filter, the `_records_by_model_name` walk and the
  two `attr`s on the thread data), the eleven `@store_handler` methods
  (`store_mail_thread`, `store_init_messaging` with the odoobot chat union
  and the channels context, `store_get_res_partner`, `store_get_res_users`,
  `store_get_mail_activity`, `store_poll_option_votes`, `store_get_failures`
  with the found/existing/valid/lost notification cleanup,
  `store_get_thread_messages` with `SHARE_DOMAIN & message_types &
  ~_get_empty_domain` and the `set_message_done`,
  `store_systray_get_activities`, `store_mail_canned_response`,
  `store_avatar_card`) and `_resolve_messages` (211: the `_message_fetch`
  pop, the messages context union and the `resolve_data_request` lambda with
  the fetch_res attrs and the `many("messages", value=messages)`).
- thread/webmanifest.rs: `_get_service_worker_content` (the internal-user
  branch appending `mail/static/src/service_worker.js` through
  `odoo_tools::misc::paths::file_open`); no routes (the `/web/manifest` route
  is the parent controller's).
- thread/websocket.rs: the `@route()` override of `peek_notifications`
  (the parent options + `add_guest_to_context`, the `super()` delegation is a
  seam) and `update_bus_presence` (the `is_websocket_session` session check
  with `session_expired(SESSION_TOO_OLD)`, the `_update_mail_presence` call).
- thread/discuss_channel.rs: `DiscussChannelWebclientController._process_request_loop`
  (18: the channels context aggregation, the `self_member_id` favorites, the
  last-message / last-needaction branches) and its eleven store handlers
  (hidden channels, add-to-context, members with the composed Domain,
  favorite, meeting→group chat with the notification body, channel messages
  with the `recordset <= recordset` subset check
  (`discuss_channel::recordset_is_subset`), pin with
  `fields.Datetime.now()`, get_or_create_chat / create_channel / create_group
  with the `resolve_data_request` one-relations, add_members with the email
  invitation and the guest persona branch); `ChannelController`'s eleven
  `@mail_route` routes (avatar update, mark_as_read,
  set_new_message_separator, notify_typing, load_attachments with the
  readonly flag, sub_channel create/fetch — the `ROW_NUMBER() OVER
  (PARTITION BY channel_id ...)` SQL — delete with the creator check and the
  notification body, remove_member, resend_invitation, set_role with the two
  AccessError guards).
- thread/discuss_gif.rs: `_request_gifs` (reqwest with the 3s timeout, the
  `raise_for_status` / `MaxRetryError` mapping onto the same warning and the
  werkzeug BadRequest description), `search` / `categories` (the
  `werkzeug.urls.url_encode` queries through
  `odoo_http::requestlib::url_encode`, the `discuss.use_klipy_api` guards),
  `add_favorite`, `_gif_posts`, `get_favorites` (the Python `([],)` 1-tuple
  shape), `remove_favorite`.
- thread/discuss_messaging_menu.rs: `_get_menu_tab_domain` (the notification
  / chat / channel / meeting tab domains, the pinned-channel members, the
  `_read_group` needaction ids), `_get_menu_tab_filter_domain`,
  `_get_menu_tab_priority_domain`, `store_messaging_menu_initialize_counters`
  (the override body), `store_messaging_menu_discuss_channel_load_more` (the
  priority domain, the two search_fetch calls with the
  `last_interest_dt DESC NULLS LAST, id DESC` order, the context update and
  the `is_fully_loaded` attr), `store_messaging_menu_get_most_popular_channels`
  (the `_read_group` with `__count DESC, channel_id DESC` and the
  `add_global_values` many-relation).
- thread/discuss_public_page.rs: the five `@mail_route` route groups (two
  paths per chat/meet decorator), `_response_discuss_channel_from_token`
  (the `mail.chat_from_token` guard, the create-on-miss with the
  `UniqueViolation` commit-and-retry), `_response_discuss_channel_invitation`
  (the group-public restriction, the pending-member auth cookie, the
  `replace_exceptions(UserError, by=NotFound())` wrapper around the persona
  call, the guest email write, the welcome-page values, the internal-user
  redirect), `_response_discuss_public_template` (the global values, the
  channel fields, the `create_uid` avatar-card one-relation with sudo, the
  `DiscussApp` thread model values, the lazy render inlining of
  `mail.discuss_public_channel_template` with the session_info and the store
  dict).
- Tests (11, all passing): the route table of all 33 routes against the
  Python decorators (paths, methods, type, auth, cors, readonly, csrf, file
  order), the `@store_handler` specs (names, function names, audiences,
  readonly, the registry invariants), `py_int`, `filter_kwargs`,
  `without_keys`, `ids_of` / `record_dict_key`, the recordset subset check,
  the `class_inherits_model` chain walk, the store shapes of
  `store_thread_follow` (the `Fields::Fn` → `from_method` token round trip →
  `mail.thread` record), the resolve one/many shapes (`one_with_value` /
  `many_with_ids_value` through `resolve_data_request` and
  `add_global_values`) and `_can_edit_message` (author flag vs admin
  fallback, on a null-cursor environment with mock models).

## Not ported (todo!() in code)
- `WebclientController._process_request_loop` →
  `StoreController._process_request_loop` (webclient.py:20) — the store
  dispatch of controllers/store.py (unit mail-ctl-attachment). The sibling
  unit's `attachment/store.rs` already ports that function; the integrator
  points the seam at it.
- `WebsocketControllerPresence.peek_notifications` →
  `WebsocketController.peek_notifications` (websocket.py:16) — the parent
  endpoint of bus/controllers/websocket.py (unit bus-ctl-home); the ported
  `bus_peek_notifications` keeps the `(req, args)` shape.
- `WebManifest._get_service_worker_content` → the parent helper
  (webmanifest.py:13) — web/controllers/webmanifest.py (unit web-ctl-session);
  the ported `web_get_service_worker_content` keeps the `(req)` shape and the
  internal-user branch around it runs.
- `DiscussMessagingMenuController` → `MessagingMenuController`
  (discuss/messaging_menu.py:15, 86, 100, 132, 133, 145 — unit
  mail-ctl-attachment): `_get_menu_tab_domain` fallback,
  `_get_menu_tab_filter_domain` fallback, the registered
  `store_messaging_menu_initialize_counters` super call,
  `get_menu_counter_domain_by_tab_id`, `_add_menu_tab_counters_to_store` and
  `_get_menu_load_more_domain`. The sibling unit's
  `attachment/messaging_menu.rs` already ports these; the integrator rewires
  the six seam functions.
- `persona_for_channel` (discuss/public_page.py:121) —
  `request.env["mail.guest"]._get_timezone_from_request(request)` passes the
  whole request to a model method, which cannot cross a dynamic call: the
  same seam as `tools/discuss/routes.rs:68` (unit mail-tls-discuss / the
  mail.guest port). The ported shape (guest_name, geoip country_code,
  `_find_or_create_persona_for_channel` and the persona read-back) is
  documented on the function.

## Dropped (no Rust equivalent needed)
- The controller class machinery (`StoreController` /
  `ThreadController` / ... as classes) — controllers are data (`Route`
  entries + `store_handler_specs()`), docs/HTTP_DESIGN.md §3.
- `request.env.cr.dbname` etc. — the cursor's `dbname()`.
- The `fullscreen` / `debug` / `highlight_message_id` / `active_id` query
  parameters of the public pages are declared in the routes' accepted lists
  but not bound (Python only documents them as JS-side query-string state).
- The `readonly=True` parameter of `DiscussGifController.search` (gif.py:33)
  is accepted and dropped, like the Python signature that binds it without
  using it.

## Deviations from the Python behaviour
- **Store handlers as functions + specs**: the `@store_handler` machinery is
  the tools unit's (`mail-tls-store_handler`), not compiled into this unit
  crate. The handler methods are `pub async fn store_*` functions taking
  `(req, store, <python params...>)`; the decorator data is the
  `(name, func_name, audience, readonly)` tuples of
  `thread::store_handler_specs()` (webclient / channel / messaging_menu
  modules). The integrator registers them
  (`store_handler_registry().add(...)` + `set_name`) and dispatches.
- **`store_as_dict`**: `Store::as_dict` (tools/discuss/store.rs:914-918)
  holds a `MutexGuard` across the `get_formatted_version()` await, so its
  future is not `Send` and cannot cross a handler future; the controllers
  call `shared::store_as_dict(&store)`, which drives it through
  `odoo_orm::registry::block_on` (the documented §11 seam). INTEGRATION: call
  `store.as_dict()` directly once the tools unit keeps the guard out of the
  await.
- **`SHARE_DOMAIN`** (webclient.py:156) is transcribed from
  models/mail_message.py:33 into `webclient::share_domain()` — the model
  module belongs to another unit. Keep the two in sync.
- **`isinstance(records, registry["mail.thread"])`** is
  `shared::class_inherits_model`: a walk over `registry.models_meta`
  compositions (the `_base_classes__` closure). Models registered without a
  composition entry only compare equal by name.
- **Domains carrying dynamic values** are built with `shared::leaf` /
  `shared::domain` instead of `v!([...])` (the macro's `Value::from`
  conversion rejects `Value` elements) — the mail_message_2 convention.
- **`UniqueViolation`** (public_page.py:85) is detected by the
  "duplicate key value violates unique constraint" text of the error (the
  port has no per-pgstate error type); the commit-and-retry behaves the same
  for the uuid unique constraint.
- **`request.geoip`** (public_page.py:120) is
  `odoo_http::geoip::GeoIP::new(req.remote_addr().unwrap_or_default())` —
  the shim's Request carries no geoip attribute (requestlib.py:132 builds it
  from the remote address).
- **`Markup` bodies** (channel.py:106, 331) cross as their plain HTML
  strings, per the mail_thread_3 convention (the store's `["markup", str]`
  shape only applies to store values, which these are not).
- **The `/websocket/peek_notifications` override** declares the parent's
  options (`type='jsonrpc'`, `auth='public'`, `cors='*'`) inline — the
  Python `@route()` inherits them; the routing map's override-chain merge
  resolves the same options at integration.
- **`activityCounter`** (webclient.py:178) sums `total_count` as i64 (the
  Python `sum` would return a float if a group carried one).
- **`request.env.context["channels"]` / `["messages"]`** read the recordsets
  as ids (contract §14: `update_context` stores `rec_ids_value`); a missing
  key is the Python `KeyError` as an internal error.
- **`ret_records`** reads recordset results of dynamic calls as ids on the
  expected comodel (a falsy value → the empty recordset), so the handlers
  work whichever way the model units return them.

## Dependencies added
- none (`reqwest`, `base64`, `chrono`, `log`, `odoo-http`, `odoo-orm`,
  `odoo-tools` were already in the unit crate's Cargo.toml).

## For the integrator
- **Wire the seams** (replace the `todo!` bodies, keep the signatures):
  - `thread/webclient.rs::store_controller_process_request_loop(req, store,
    fetch_params)` → `attachment::store::_process_request_loop` (same
    shape).
  - `thread/websocket.rs::bus_peek_notifications(req, args)` → the bus
    unit's `peek_notifications` endpoint handler
    (`bus::controllers::home::peek_notifications_endpoint`'s inner body,
    reachable as the `/websocket/peek_notifications` Route of the bus
    addon's `routes()`).
  - `thread/webmanifest.rs::web_get_service_worker_content(req)` → the web
    unit's `WebManifest._get_service_worker_content`.
  - `thread/discuss_messaging_menu.rs` six seams → the
    `attachment::messaging_menu` functions (`_get_menu_tab_domain`,
    `_get_menu_tab_filter_domain`,
    `store_messaging_menu_initialize_counters`,
    `get_menu_counter_domain_by_tab_id`,
    `_add_menu_tab_counters_to_store`, `_get_menu_load_more_domain`).
  - `thread/discuss_public_page.rs::persona_for_channel(req, channel,
    guest_email)` → once the mail.guest port defines how
    `_get_timezone_from_request` receives the request data (the same
    decision as `tools/discuss/routes.rs:68`); the documented body is on the
    function.
- **The sibling unit's seams into this unit** (their `todo!` stubs, unit
  mail-ctl-attachment): `attachment.rs::_get_thread_with_access_for_post(req,
  thread_model, thread_id, kwargs)` →
  `thread::_get_thread_with_access_for_post(req.env()?, thread_model,
  thread_id, &kwargs)`; `mailbox.rs` / `message_reaction.rs`
  `_get_message_with_access` → `thread::_get_message_with_access(env,
  message_id, mode, kwargs)` (the Python method is
  `ThreadController._get_message_with_access`, thread.py:22);
  `attachment::messaging_menu.rs::_resolve_messages(env, store, domain,
  fetch_params)` → `thread::webclient::_resolve_messages(req, store,
  Some(domain), None, Some(&fetch_params), true, false)`.
- **Store handler registration**: call
  `store_handler_registry().add(name, func_name, Audience::parse(audience),
  readonly)` for every tuple of `thread::store_handler_specs()` (the
  `set_name` owner validation wants a StoreController subclass name — e.g.
  the module path of the specs source). The sibling unit registers its own
  handlers the same way (`attachment/store.rs::register_store_handlers`).
- **Dynamic-call targets** this unit relies on at runtime (all through
  `Records::call`, nothing to rewrite): `_get_allowed_access_params`,
  `_get_allowed_message_params`, `_get_with_access`,
  `_mail_get_operation_for_mail_message_operation`,
  `_get_thread_with_access`, `_message_get_suggested_recipients`,
  `_mail_get_partners`, `_partner_find_from_emails_single`,
  `_mail_get_message_subtypes`, `_store_model_name_fields`,
  `_store_thread_fields`, `_get_current_persona`, `_is_internal`,
  `_is_public`, `_is_admin`, `has_group`, `has_access` (inherent),
  `message_post` / `message_subscribe` / `message_unsubscribe`,
  `_message_update_content`, `_has_attachments_ownership`,
  `_get_customer_portal_message_types`, `_get_empty_domain`,
  `_records_by_model_name`, `_message_fetch`, `set_message_done`,
  `_bus_last_id`, `_get_activity_groups`,
  `_get_activities_to_assign_count`, `_get_company_ids`, `session_info`
  (ir.http), `_store_channel_fields` / `_store_message_fields` /
  `_store_member_fields` / `_store_attachment_fields` / `_store_vote_fields`
  / `_store_notification_fields` / `_store_canned_response_fields` /
  `_store_partner_fields` / `_store_user_fields` / `_store_activity_fields`
  / `_store_avatar_card_fields` (the `_store_*_fields` family — they
  receive the field list as a token), `_get_or_create_chat` /
  `_create_channel` / `_create_group` / `_add_members` /
  `_allow_invite_by_email` / `invite_by_email` / `_create_sub_channel` /
  `can_self_editable_channel` / `_get_last_messages` /
  `_get_last_needaction_messages` / `_find_or_create_member_for_self` /
  `_mark_as_read` / `_set_new_message_separator` / `_notify_typing`,
  `_get_guest_from_context` / `_set_auth_cookie` / `_get_current_persona`,
  `_get_meeting_today_domain` / `_get_meeting_ongoing_domain`,
  `_update_mail_presence` (ir.websocket), `create` / `write` / `unlink` /
  `search` / `search_fetch` / `exists` / `read_group` (the ORM).
- **Switch the public-page render** back to
  `req.render("mail.discuss_public_channel_template", qcontext, true)` once
  the shim's `Request::render` future is `Send` (the lazy-branch inlining is
  the digest-ctl-portal pattern).
- The `store_as_dict` `block_on` wrapper (see Deviations) — remove once
  `Store::as_dict` is `Send`.
