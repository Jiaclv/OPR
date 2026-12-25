# mail-ctl-attachment
- Crate: odoo_addon_mail
- Source: addons/mail/controllers: attachment.py (351), google_translate.py (94),
  guest.py (19), home.py (13), im_status.py (17), link_preview.py (33),
  mail.py (464), mailbox.py (45), message_reaction.py (31),
  messaging_menu.py (120), poll.py (115), store.py (36)
- Status: partial — every Python symbol is ported to a Rust function with its
  Python shape; 12 call seams stay `todo!()` (see Not ported). The route table
  (30 routes over 12 paths), the pure control flow and the store plumbing are
  complete and tested (88 tests passing, 0 warnings).

## Ported
- attachment.rs (entry): the module map, `defs()` collecting every submodule's
  routes in the unit-table file order.
- attachment/shared.rs: `endpoint_of` (the `http_route!` wrapper over an async
  fn, in the digest-controller closure shape), `make_route` (the
  `route(...) + route_wrapper` pair with the `filter_kwargs` kwarg filter),
  the Value-boundary helpers (`py_int`, `ret_value`, `ret_object`,
  `ret_to_recs`, `ids_of_value`, `rec_ids_value`, `recs_eq`), `current_persona`
  (todo, below) and `store_as_dict` (the Send bridge over the discuss
  snapshot's `as_dict`, see Deviations).
- attachment/attachment.rs (attachment.py): `AttachmentController` —
  `TEXTUAL_THUMBNAIL_SIZE`, `SUPPORTED_TEXT_MIMETYPES`, `_make_zip` (todo),
  `mail_attachment_upload` (the thread seam + the portable tail: the
  `ufile` `{filename, content_type, data}` object, the company of
  `_mail_get_companies` / the `cids` cookie, the pending placeholder vals, the
  AccessError catch, the `Store().add(attachment, lambda res: ...)` with the
  two `from_method`s and the `{"data": {"store_data": as_dict,
  "attachment_id"}}` answer), `mail_attachment_delete` (the int-keyed token
  map, the `_has_attachments_ownership` / `has_access` / message-read
  `visible` filter, the `postrollback` deletion notifications with the
  psycopg2 catch, the keep-on-messages / update-content / delete-and-notify
  split, `posted` / `orphans`, the kept-ids answer), `mail_attachment_get_zip`
  (the `file_ids.split(',')` parse + `check_access('read')`), the
  pdf-first-page route (the ownership fallback, `_get_pdf_first_page_response`
  through `odoo_tools::pdf::extract_page` over an `ir.attachment`-shaped
  `PdfAttachment` adapter, the UnsupportedMediaType and the headers incl.
  `content_disposition`), `mail_attachement_update_thumbnail` (the
  write-access/ownership gate, the PDF/video mimetype UserError, the strict
  base64 thumbnail with the unknown.svg `file_open` fallback, the thumbnail
  write and the `Store(bus_channel=...)` add), `mail_attachment_render_text`
  (the `replace_exceptions` around `ir.binary._find_record`, `str2bool(head)`,
  `_render_text_attachment` — the mimetype gate with the BadRequest, the
  immutable flag, the html/json `Stream` branch through the
  `_get_stream_from` token, the raw text branch with `errors='replace'`, the
  `mail.content_text` lazy render inlined like the digest port, and
  `_set_render_with_headers` with the CSP / nosniff / private + immutable +
  max-age cache policy).
- attachment/google_translate.rs: `GoogleTranslateController` — `translate`
  (the config-parameter gate, the not-found, the public-author skip, the
  frontend_lang request language, the target language, the translation search,
  the advisory-lock + committed-translation re-read through a fresh registry
  cursor, the create with the RequestException catch and the
  "Translation service unavailable" answer, the already-in-target early
  return, the body + lang_name answer), `_get_committed_translation`,
  `_detect_source_lang` (the API response navigation),
  `_get_translation`, `_post` (reqwest with the form body, the 3s timeout,
  `raise_for_status`, the `RequestException:` tag).
- attachment/guest.rs: `GuestController.mail_guest_update_name` (the context
  guest, the sudo browse+exists, the `!=`/`_is_admin` gate,
  `_update_name`).
- attachment/home.rs: the `Home(WebHome).web_client` override — the four
  parent paths re-declared with a routing mapping that only carries `type`
  (the no-argument `@http.route()`), the handler wrapped in
  `add_guest_to_context`, the `super().web_client` seam.
- attachment/im_status.rs: `ImStatusController.set_manual_im_status` (the
  status validation with the ValueError text, the
  `manual_im_status = False if online else status` write, the presence
  store).
- attachment/link_preview.rs: `LinkPreviewController` — `mail_link_preview`
  (the enabled gate, the context guest, the author/admin gate,
  `_create_from_message_and_notify` with the `url_root` request_url),
  `mail_link_preview_hide` (the sudo search, the admin/author gate,
  `_hide_and_notify`), the `url_root` helper.
- attachment/mail.rs: `MailController` — `_redirect_to_generic_fallback`,
  `_redirect_to_messaging`, `_redirect_to_login_with_mail_view` (the
  `_get_action_link_params` + sorted `url_encode`), `_check_token`
  (`_encode_link` + consteq over the params minus the token),
  `_check_token_and_record_or_redirect` (the dead third value dropped, see
  Deviations), `_redirect_to_record` (the session uid / sudo user, the
  model-and-id gates, the suggested company, the cids cookie +
  `allowed_company_ids` access checks with the AccessError heuristic, the
  future-response cookie, the access action, the act_url redirect with the
  `highlight_message_id` query append, the act_window tail with the menu /
  formview / cids), `finish_redirect_to_record`, `append_query_param`,
  `url_encode_sorted`, `IconRenderingInfo` + `_get_icon_rendering_info`
  (the fa branch; the oi/material branches todo), `py_isdecimal`, `py_chr`,
  `mail_action_view` (the message_id backward-compat redirect, the res_id
  coercion), `mail_action_unfollow` (the token check, the AccessError, the
  unsubscribe, the display_link, the lazy render with its qcontext), the
  `mail_thread_message_redirect` (+ add_guest_to_context), the legacy icon
  routes (`oi_font_char_codes` table, `normalize_color`,
  `image_color_getrgb`, the size normalization, `export_icon_to_png_core`
  with the PIL todo, `export_icon_to_png`), and the 24-route `defs()`.
- attachment/mailbox.rs: `MailboxController` — `_update_bookmark` (the
  `_get_message_with_access` seam, the `Command.link/unlink(partner_id)`
  write, the bookmark store update), `_get_message_with_access` (todo),
  `_send_bookmark_update` (the `["is_bookmarked"]` add on the request store
  and the user bus store), the three store handlers
  (`store_add_bookmark`, `store_remove_bookmark`,
  `store_remove_all_bookmarks` with the `search_fetch(is_bookmarked)` +
  Command.unlink), `register_store_handlers` (todo with the exact
  registrations in the doc comment), the `command_value` helper.
- attachment/message_reaction.rs: `MessageReactionController` —
  `mail_message_reaction` (the sudo search_fetch, the falsy-model guard, the
  `getattr(thread_model, "_mail_message_reaction_access", "create")` probe
  over `class().method_chain`, the access seam, `_get_reaction_author` (the
  persona seam + the partner browse), the NotFound gates, the
  `_message_reaction` call with the store token and the persona ids, the
  store answer through `as_dict`).
- attachment/messaging_menu.rs: `MessagingMenuController` —
  `_get_menu_tab_domain` (the bookmark / notification leaves on the user's
  partner id, Domain.FALSE for the unknown tabs), `_get_menu_tab_filter_domain`
  (the notification_unread leaf), `_get_menu_tab_full_domain` (the AND chain
  with the BadRequest of the unknown tab / filter),
  `store_messaging_menu_initialize_counters` (the `mail.message` filter map,
  the per-tab search, the `add_model_values("MessagingMenuTab", ...)` with
  the `id_data`), `get_menu_counter_domain_by_tab_id`,
  `_add_menu_tab_counters_to_store` (the `filtered_domain` counters),
  `_get_menu_load_more_domain` (the exclude_ids leaf),
  `store_messaging_menu_mail_message_load_more` (the domain, the
  `_resolve_messages` seam, the `update_context(add_inbox_fields=True)`, the
  `resolve_data_request` lambda as a `Fields::Fn` closure with the
  `is_fully_loaded` attr), `register_store_handlers` (todo with the exact
  registrations).
- attachment/poll.rs: `PollController` — `poll_create` (the `_is_internal`
  gate, the thread seam, the `end_dt = now + timedelta(minutes=duration)`,
  the `PollValues` object with the `Command.create` option triples, the
  `mail_create_poll_values` context, the `message_post`, the
  `started_poll_ids` poll, the `ir_cron_mail_end_polls._trigger`, the store
  target seam, the poll id answer), `poll_end` (the id & end_message_id &
  create_uid domain chain, `_end_and_notify`), `poll_delete` (the same
  domain shape + `unlink`), `poll_vote` (the options domain, the
  start-message thread seam, the persona, the vote creations with the
  falsy ids, the `user or guest`-style bus channel through `_is_public`,
  the `selected_by_self` add, the store target seam), `poll_remove_vote`
  (the dotted `option_id.poll_id` domain, the empty branch with the poll
  options resend, the unlink, the `selected_by_self` bus store, the thread
  browse through the start message, the number_of_votes/vote_percentage add,
  the `many("vote_ids", [], mode="DELETE", value=votes)` relation with the
  ids value), the `command_value` / `params_with_value` helpers.
- attachment/store.rs: `StoreController` — `mail_store` (the
  context_user_id / logged-out gate, the `update_context(**context)`, the
  `_process_request_loop` seam, the store answer), `mail_fetch_readonly`
  (the readonly callable reading the task-local request),
  `_is_mail_fetch_readonly` (the OPTIONS shortcut, the
  `get_json_data().params.fetch_params` navigation),
  `fetch_params_of`, `fetch_readonly` (todo), `_process_request_loop` (todo).

## Not ported (todo!() in code)
- `AttachmentController._make_zip` — needs the `zip` crate (workspace
  dependency of the addon list, not in this unit crate's Cargo.toml);
  attachment.py:40.
- `ThreadController._get_thread_with_access_for_post` — unit mail-ctl-thread
  (attachment.rs, attachment.py:69; poll.rs, poll.py:23/68).
- `res.users._get_current_persona` — returns a (user, guest) *tuple of
  recordsets* that cannot cross a dynamic `Records::call` as a Value (the ORM
  contract carries recordsets as ids); waits for the res.users port to define
  the convention — `shared::current_persona` (attachment.py:72, 158;
  message_reaction.py:30; poll.py:71, 94).
- the markdown rendering of `_render_text_attachment` — needs the
  `markdown2` crate (attachment.py:332).
- `MailController._get_icon_rendering_info` oi / material branches — read
  `web.icons.ICONS` (unit web); mail.py:205, 209.
- `MailController.export_icon_to_png` rendering — PIL (ImageColor /
  ImageFont / ImageDraw / alpha masks) + werkzeug `send_file`; no image/font
  crate in the unit dependency list; mail.py:402-460 (the legacy route
  reaches it through `export_icon_to_png_core`).
- `WebclientController._get_message_with_access` — unit mail-ctl-thread
  (mailbox.rs, mailbox.py:15; message_reaction.rs, message_reaction.py:18).
- `WebclientController._resolve_messages` — unit mail-ctl-thread
  (messaging_menu.py:103).
- `Store(*thread._store_target())` — the `(self, "thread")` pair of
  mail.thread._store_target cannot cross a dynamic call as a tuple; waits for
  the mail-mdl-mail_thread_* port's convention — poll.rs
  (`_store_target_store`, poll.py:42, 85, 109).
- `mail.tools.store_handler.store_handler_registry` — the `tools.rs`
  aggregator belongs to the integrator, so the unit crate does not compile
  the module: `register_store_handlers` (mailbox.py:30/34/38,
  messaging_menu.py:55/92), `fetch_readonly` (store.py:33) and
  `_process_request_loop` (store.py:36) keep a `todo!` at the seam (the
  exact `registry.add(...)` calls are written in the doc comments).

## Dropped (no Rust equivalent needed)
- `AttachmentController` / `MailController` / ... class nesting — the port's
  controllers are free functions plus `Route` data (HTTP contract §3); the
  Python `_cp_path` of MailController has no port shape (the routes carry
  their paths).
- the third return value of `_check_token_and_record_or_redirect` — in Python
  it is a redirect *coroutine* the only caller unpacks into `__` and never
  awaits (dead value); the port returns `(comparison, Option<Records>)`.
- `mail_store` returning the `Store` object to the dispatcher — the port
  serializes through `as_dict` and answers with `make_json_response` (the
  `json_default` hook of the Python dispatcher is a dispatcher concern).
- the `try/finally` font-file handling of `export_icon_to_png` — inside the
  PIL todo seam.

## Deviations from the Python behaviour
- **`store_as_dict` (Send bridge)**: the discuss snapshot's `as_dict` holds
  the version `MutexGuard` across `get_formatted_version(...).await`
  (store.rs of the snapshot, 914-918), so its future is `!Send` and unusable
  in an HTTP handler; `shared::store_as_dict` wraps it in a documented
  `SendFuture` (the guard crosses awaits one poll at a time, over a
  `std::sync::Mutex`). The integrator should fix `as_dict` itself, then this
  helper folds back into a plain `store.as_dict()`.
- **HTTP statuses without an OdooError variant**: `UnsupportedMediaType`
  (415) and `BadRequest` (400) have no port error constructor
  (`facade::abort(415)` is itself a `todo!` of http-core), so they are
  internal errors carrying the werkzeug status text ("415 Unsupported Media
  Type: ...", "400 Bad Request: ..."); the client sees 500 instead of
  415 / 400.
- **`isdecimal`**: `str.isdecimal()` → `char::is_numeric` (slightly wider:
  `'²'.isdecimal()` is False in Python, `is_numeric` here accepts it); used
  for the legacy icon codes and the `message_id` backward-compat redirect.
- **`normalize_color` / `ImageColor.getrgb`**: only the specifiers the file
  builds are parsed (`#rgb` digit doubling, `#rrggbb`, `#rrggbbaa`,
  `rgb(...)`, `rgba(...)` with the PIL float/int alpha); PIL's named colors
  ('red', ...) fall back to `default` instead of parsing.
- **legacy icon sizes**: `size = max(width, height, 1) if width else size`
  with `height` missing while `width` is given is a `TypeError` in Python;
  the port falls back to 0 for the missing height.
- **`urlparse` query append** (`highlight_message_id`): the `url` crate only
  parses absolute URLs; relative `act_url` targets split on the first `?` and
  re-encode the pairs with `form_urlencoded` (same order and quoting shape).
- **`_mail_get_companies()[thread.id]`**: the returned dict crosses the
  dynamic call as an object with stringified keys (ORM contract §14), so a
  missing key reads as falsy where Python would raise `KeyError`.
- **the web_client override routing**: the `@http.route()` with no argument
  is expressed as a routing mapping carrying only `type` (plus the `routes`
  key `route()` adds), so the routing-map merge keeps the parent's `auth`,
  `methods` and callable `readonly` from web's `Home.web_client`.
- **the `mail_store` readonly callable**: the fn-pointer signature cannot
  raise, so a failure of `get_json_data()` (a broken body) answers
  "writable" where the Python lambda would raise.
- `mail_attachment_upload`'s `is_pending` check compares with the Python
  truthiness / string inequality over the raw `Value` (bool and str shapes
  both behave like the Python `is_pending and is_pending != "false"`).
- the `access_token_by_attachment_id` map keeps the request's pair order in a
  `Vec` (the `indexmap` crate is not in the unit dependency list); the
  lookups are linear, the iteration order is the JSON body order like the
  Python dict.
- the filtered `visible` predicate of `mail_attachment_delete` clones the
  token table and the messages per record (the boxed async predicates must be
  `'static`); behaviour is identical.

## Dependencies added
- none. The unit crate's list already carried `reqwest` (the `requests` of
  google_translate) and `url` (the urlparse/urlencode of mail.py). Missing
  for the `todo!()` seams, to add at integration: `zip` (`_make_zip`,
  workspace dependency of the addon list), a markdown crate
  (`markdown2`), an image/font crate (PIL) for the icon rendering.

## For the integrator
- **Store handler registration**: call
  `controllers::attachment::mailbox::register_store_handlers()` and
  `controllers::attachment::messaging_menu::register_store_handlers()` once
  at startup (the Python class bodies register through `__set_name__`). Both
  are `todo!()` until `crate::tools::store_handler` is compiled into this
  crate (the aggregator `tools.rs` already declares it); the exact
  `registry.add(name, func_name, audience, readonly)` calls are in their doc
  comments. Same for the two `store_handler_registry` seams of
  `attachment/store.rs` (`fetch_readonly`, `_process_request_loop` — the
  latter dispatches to the `store_*` functions of this unit, which are `pub`
  for that call).
- **mail-ctl-thread lands**: fill the `todo!`s for
  `_get_thread_with_access_for_post` (attachment.rs, poll.rs),
  `_get_message_with_access` (mailbox.rs, message_reaction.rs) and
  `_resolve_messages` (messaging_menu.rs) — the signatures here take
  `(&Request/&Environment, ...)`; the handlers of this unit are written
  against them already.
- **`_get_current_persona`**: decide how the (user, guest) recordset tuple
  crosses a dynamic call (two ids with a model tag? a per-model pair call?)
  with the base-res-users port, then fill `shared::current_persona` — five
  call sites in this unit use it.
- **`_store_target`**: with the mail-mdl-mail_thread_* port, give
  `mail.thread._store_target()` a crossing convention for its
  `(self, "thread")` result (e.g. a two-call protocol: the subchannel as a
  Value plus a browse of the target ids), then fill
  `poll.rs::_store_target_store` (three call sites).
- **`web.icons.ICONS`**: the oi / material icon branches of
  `_get_icon_rendering_info` need the web port's icon table; the rendering
  itself additionally needs an image/font crate (PIL) and the `send_file`
  path.
- **`as_dict` Send**: prefer fixing the discuss snapshot's `as_dict` (release
  the version lock before the await), then replace `shared::store_as_dict`
  with plain `store.as_dict()` and drop the `SendFuture` bridge.
- the pdf response of `_get_pdf_first_page_response` keeps the
  `Content-Length` of the buffered body; when `Response` gains a streamed
  form the header can move to the dispatcher.
- `attachment.rs` tests use `Registry::init` per fixture; the mock
  `res.users` / `res.partner` / `mail.message` classes of the fixtures are
  `#[cfg(test)]` only — the real model ports replace them at integration
  time, no wiring needed.
