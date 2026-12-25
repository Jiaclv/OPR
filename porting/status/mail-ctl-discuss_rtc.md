# mail-ctl-discuss_rtc
- Crate: odoo_addon_mail (`crates/addons/mail/src/controllers/discuss_rtc.rs`
  + the `discuss_rtc/` submodule directory: `shared.rs`, `rtc.rs`,
  `search.rs`, `settings.rs`, `voice.rs`)
- Source: addons/mail/controllers/discuss/rtc.py (269), search.py (71),
  settings.py (50), voice.py (19)
- Status: complete — every Python symbol is ported; the only `todo!()` is
  the `tools.jwt.verify` seam of `_check_jwt` (see Not ported)

## Ported
- discuss_rtc.rs (entry): the module map of the Python directory and
  `defs()` — every route of the four files in the Python file order.
- discuss_rtc/shared.rs: the unit's plumbing — `endpoint_of`, `make_route`
  (the `route` decorator with its kwargs-filtering `route_wrapper`),
  `make_mail_route` (the same stack wrapped with
  `tools/discuss::routes::mail_route` = `@route(...) @add_guest_to_context`),
  `py_int`, `ret_value`, `ret_to_recs` / `ids_of_value`, `rec_ids_value`,
  `recs_eq`, `browse_scalar` (Python `browse(0)` is the empty recordset),
  `new_store`, `store_as_dict` (see Deviations) and the werkzeug
  `BadRequest` description. Tests for the helpers.
- discuss_rtc/rtc.rs: `_check_jwt` (rtc.py:25, with the pure claim helpers
  `has_recording_claims` for the `{"exp","iat"} <= set(claims) <=
  {"exp","iat","user_id"}` chain and `recording_user_id_is_valid`) and the
  ten routes of `RtcController` in decorator order —
  `session_call_notify` (the unpacking factored into
  `parse_peer_notifications`, the session filter into `drop_notification`,
  the `defaultdict(list)` into an insertion-ordered `Vec`),
  `session_update_and_broadcast` (the public/guest branches),
  `channel_call_join` (search_fetch → not_found → is_readonly UserError →
  `_find_or_create_member_for_self` → `Store()` + `_rtc_join_call` with the
  store as token → store as the JSON-RPC result),
  `channel_call_leave`, `channel_call_remove_member` (`_is_admin` or
  `channel_role in ("owner","admin")`, the `filtered(lambda m: m.id ==
  member_id)`), `channel_upgrade` (`_join_sfu(force=True)`; plain `@route`,
  no guest context), `channel_call_cancel_invitation`,
  `audio_worklet_processor` (`file_open` + `Cache-Control:
  max-age={STATIC_CACHE}`), `channel_ping` (the write_date touch through
  `filtered_domain(...).write({})`, `_rtc_sync_sessions` → `Store().add(...,
  fields_params={"added":…, "removed":…})`), `_get_recording_destination`
  (base raises NotFound), `_get_recording_offsets` (the arithmetic factored
  into the pure `recording_offsets` + `call_start_ms`), `get_routing` (the
  sudo `discuss.call.history` search, the JWT check, the destination JSON
  response). Tests: route table vs the Python decorators (methods, type,
  auth, cors, csrf, readonly, order), the peer_notifications unpacking, the
  claim checks, the offsets (string/int/bad-value/ordering cases).
- discuss_rtc/search.rs: `SearchController.search` (search.py:12) — the
  `Domain` objects are built in their legacy list form (`leaf` / `or` /
  `and`, Python's `__or__` = `['|'] + self + other`), the member-based
  naming branch (`_member_based_naming_channel_types`, the sudo search of
  the nameless channels, the `channel_member_ids any` filtered_domain over
  `partner_id.name | guest_id.name`), the three `priority_searches` through
  `model._search(Domain("id","not in",…)&domain, limit=remaining_limit)`
  (the typed wrapper; sudo for the first two), `channels |= Channel.browse`
  (union), the two `store.add`s (`_store_channel_fields`,
  `self_member_id` + `["is_favorite"]`), `_search_for_channel_invite` with
  the store as token, the store as the JSON-RPC result. Tests: route
  metadata, the domain shapes parsed back with `Domain::new` (fields,
  operators, condition counts of `readable_own_domain`, the `|=` and `&`
  combinations), the term truthiness gate.
- discuss_rtc/settings.rs: `discuss_mute` (settings.py:13 — the scalar
  browse, `_find_or_create_member_for_self`, the `mute_until_dt` arithmetic
  factored into the pure `mute_until_dt_value` with a Python-exact
  `datetime_max()`, `_set_cron_for_unmute`), `discuss_custom_notifications`
  (settings.py:33 — the channel branch and the `res.users.settings`
  branch with `_find_or_create_for_user(request.env.user)` /
  `set_res_users_settings`). Tests: the mute arithmetic (-1 → datetime.max,
  0 → False, ±minutes → relativedelta), datetime_max, route metadata
  (both auth="user").
- discuss_rtc/voice.rs: `voice_worklet_processor` (voice.py:11, the
  `file_open` + `Content-Type: application/javascript` response) and its
  route. Test: route metadata.

## Not ported (todo!() in code)
- `verify(jwt, channel_key, algorithm=Algorithm.HS256)` (rtc.py:44) — the
  `tools.jwt` port (`crates/addons/mail/src/tools/jwt.rs`, unit
  mail-tls-web_push) is not compiled into this unit crate; the seam is the
  `jwt_verify_hs256` helper in rtc.rs, the rest of `_check_jwt` (header
  parsing, the derived key, the ValueError→NotFound, the claim checks) is
  fully ported.

## Dropped (no Rust equivalent needed)
- `_logger` (rtc.py:22) — declared but never used by the Python file; the
  `log::` target is documented in the module header.
- The controller classes (`RtcController`, `SearchController`,
  `DiscussSettingsController`, `VoiceController`) — the port's controllers
  are free endpoint functions plus `Route` data (docs/HTTP_DESIGN.md §3);
  none of the four classes carries a helper or state beyond its routes.
- The `@route(...)` + `@add_guest_to_context` pair of `session_call_notify`
  as a distinct decorator stack — it is exactly `@mail_route`; the port
  builds it with `make_mail_route` like the others.

## Deviations from the Python behaviour
- **`store.as_dict()` is driven through `registry::block_on`**
  (`shared::store_as_dict`): the tools port holds the
  `MutexGuard<StoreVersion>` across an await (store.rs:914-918), so its
  future is not `Send` and cannot cross the handler's `Send` future. Same
  seam as thread/shared.rs (unit mail-ctl-thread); the store data and the
  `__store_version__` injection are unchanged.
- **`browse(0)`** — Python's scalar `browse` maps a falsy id onto the empty
  recordset, the port's `browse` panics on the falsy real id 0; the
  controllers use `shared::browse_scalar`, which restores the scalar
  semantics (`discuss_mute`, `session_update_and_broadcast`,
  `session_call_notify`).
- **`Channel.browse(query)`** — Python keeps the `Query` in the recordset;
  the port materializes its ids first (`Query::get_result_ids`) — same
  records, one eager query.
- **`any!` → `any` in the legacy list domains** — Python writes
  `Domain(field, "any!", [leaves])` (the `!` form only exists on `Domain`
  objects); the port's controllers build the legacy list form the typed
  search wrappers parse, where `any!` is an internal operator and `any`
  with a list value is the same condition. `filtered_domain` gets the
  `any` form too.
- **`raise BadRequest()`** — the port has no error variant with HTTP 400
  (`http_status()` has no 400 arm); the werkzeug description is kept in
  `shared::BAD_REQUEST` and carried by `OdooError::internal` (the
  dispatcher renders its own status).
- **`self.env._("Cannot join a call in a read-only channel.")`** — the
  English text, no translation call (the unit convention).
- **JSON-RPC handlers returning `None`** — `make_json_response(null)`
  (the envelope is the dispatcher's), like the bus controller unit.
- **`raise NotFound()` / `raise request.not_found()`** — `req.not_found()`
  (an `OdooError::missing`), the convention of the sibling mail controller
  units; its description is the short form (the werkzeug body text).
- **`store.add` boundary** — the `Store` crosses the dynamic calls as its
  object token (`Store::to_value`): `_rtc_join_call`, `_join_sfu` (no store
  there), `_search_for_channel_invite` receive the token and the model
  units convert it back with `Store::from_value`.
- **`_rtc_sync_sessions` result** — read as a `Value` pair (`rtc_updates[0]`
  / `rtc_updates[1]`): the model method returns `[added, removed]` through
  the value boundary (ids lists, per the ORM contract), not recordsets.
- **`member.id` in the `channel_ping` domain** — the scalar int
  (`Id::as_i64`), as Python; `rec_ids_value` (the id *list*) is used only
  where a recordset crosses a call.

## Dependencies added
- none (everything the unit uses — `odoo-http`, `odoo-orm`, `odoo-tools`,
  `base64`, `chrono`, `log` — was already in the unit crate's Cargo.toml).

## For the integrator
- **`jwt_verify_hs256`** (rtc.rs): replace the `todo!` body with
  `crate::tools::jwt::verify(jwt, key, crate::tools::jwt::Algorithm::Hs256)`
  (unit mail-tls-web_push owns `tools/jwt.rs`) and delete the local seam;
  `_check_jwt` already handles the error → NotFound conversion.
- **`shared::store_as_dict`** (shared.rs): once the tools/discuss unit keeps
  the `MutexGuard` out of the await of `Store::as_dict`
  (store.rs:914-918), call `store.as_dict().await?` directly at the four
  response sites (rtc.rs ×2, search.rs ×1) and delete the helper — same
  note as thread/shared.rs (unit mail-ctl-thread).
- **Dynamic-call targets this unit relies on** (all through
  `Records::call`, nothing to rewrite, listed for the model units' sake):
  `mail.guest._get_guest_from_context` / `_get_guest_from_token` (through
  `add_guest_to_context`), `res.users._is_public` / `_is_admin` /
  `all_group_ids`, `discuss.channel._find_or_create_member_for_self` /
  `_rtc_cancel_invitations` / `is_readonly`,
  `discuss.channel.member._rtc_join_call` (first arg = the store token) /
  `_rtc_leave_call` / `_join_sfu(force=True)` / `_rtc_sync_sessions`
  (returns `[added, removed]`) / `_notify_peers([(target_ids, content), …])`
  / `_update_and_broadcast(values)` / `_set_cron_for_unmute`,
  `discuss.channel.rtc.session._update_and_broadcast`,
  `discuss.channel._member_based_naming_channel_types`,
  `res.partner._search_for_channel_invite(store_token, search_term=…,
  limit=…)`, `res.users.settings._find_or_create_for_user(user_ids)` /
  `set_res_users_settings`, `discuss.call.history` (a `discuss.channel`
  channel_id and a `start_dt` Datetime).
- **`rec_ids_value` returns the id list** (an `Array`, `False` when empty) —
  the same convention as thread/shared.rs; consumers browse it through
  `ids_of_value`-style helpers, scalar ids are passed with
  `Id::as_i64` where Python uses `record.id`.
- The unit crate compiles `controllers/discuss_rtc.rs` as a root module
  (`crate::discuss_rtc`), while the real crate wires it under
  `crate::controllers::discuss_rtc`; the files only use `super::…` /
  `crate::tools::…`, so both wirings work unchanged.
