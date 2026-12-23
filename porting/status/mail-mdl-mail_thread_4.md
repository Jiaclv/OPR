# mail-mdl-mail_thread_4
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/mail_thread_4.rs` + `mail_thread_4/` submodule directory)
- Source: addons/mail/models/mail_thread.py L3043-4519 — the 33 methods of
  `mail.thread` whose `def` lies in that range: the message helpers
  (`_message_log_batch`, `set_message_pin`, `_message_compute_*`,
  `_message_create`), the parameter / source validation
  (`_get_message_create_*`, `_get_source_from_ref`, `_raise_for_invalid_parameters`,
  `_is_notification_scheduled`, ...), the notification API
  (`_notify_thread` + inbox/email/web-push dispatches,
  `_notify_get_classified_recipients_iterator`, `_notify_cancel_by_type_generic`,
  `notify_cancel_by_type`), the email rendering values
  (`_notify_by_email_prepare_rendering_context`, `_notify_by_email_render_layout`,
  `_notify_by_email_get_*_values`), the web push (`_notify_thread_by_web_push`,
  `_web_push_*`, `_notify_by_web_push_prepare_payload`) and the recipients
  (`_notify_get_recipients`, `_notify_get_recipients_groups`)
- Status: partial — all 33 methods are registered with ported bodies; the gaps
  are the three todo!() seams below (`mail.tools.discuss.Store` twice and the
  web-push direct send) plus the convention seams documented here

## Ported
- mail_thread_4.rs: the pure-extension `ModelDef`
  (`ModelMeta::extending(&["mail.thread"])`) registering the 33 methods in
  Python file order with their decorators (`@api.model` on
  `_is_notification_scheduled` and `notify_cancel_by_type`), plus the
  meta/methods/constants tests.
- mail_thread_4/shared.rs: the `Value`-boundary plumbing following the
  mail-mdl-mail_thread_2 conventions — `db_id` / `db_ids_of_value` /
  `rec_ids_value` / `recs_value` (the `(model_name, [ids])` tuple) /
  `recs_parts_of_value` / `message_of_value` (message as ids) / `self_key`
  (the `self.id if self else 0` key) / `falsy_key_value` (the
  `dict[False]` read) / `ret_value` / `ret_records` / `id_value` (`.id`
  giving `null` on an empty recordset) / `dict_get` / `splitlines`
  (the Python boundary set) / `json_dumps`; tests.
- mail_thread_4/textwrap.rs: the CPython `textwrap.shorten` port (the two
  Odoo uses are mail_thread.py:3234 and :3956) — the whitespace collapse
  (`' '.join(text.strip().split())`), the `wordsep_re` chunk scanner
  reimplemented by hand (the `regex` crate has no lookbehind/lookahead):
  whitespace runs, em-dash runs between word-punct characters, and word
  chunks split after a hyphen per the Python lookbehind/lookahead rules, and
  the `_wrap_chunks` algorithm with `max_lines=1` / `drop_whitespace` /
  `break_long_words` / `break_on_hyphens`, all length arithmetic in
  characters like Python's `len`; the placeholder-too-large `ValueError`
  becomes an internal error. Tests pin 11 behavior probes and 7 chunk cases
  verified against the local CPython 3.13.
- mail_thread_4/messages.rs: `_message_log_batch` (the per-document dict
  guards, the kwargs raise through `_raise_for_invalid_parameters` +
  `_get_log_valid_parameters`, `_message_compute_author`, the base values
  with `generate_tracking_message_id('message-notify')` and the
  `mail.thread._notify_get_reply_to(...)[False]` read, the per-record
  values with escaped bodies, the tracking-body generation through
  `_message_compute_body_with_trackings`, `sudo()._message_create`),
  `set_message_pin` (the search_fetch + raw UPDATE of pinned_at), the
  `_message_compute_author` / `_message_compute_body_with_trackings` /
  `_message_compute_real_author` (base.partner_root guard) /
  `_message_compute_parent_id` (the `_mail_flat_thread` fork, the
  date desc/limit-200 search, the tuple-key `sorted_by`) /
  `_message_compute_subject` (textwrap 100/`...`), `_message_create`
  (ignore-name filter, the invalid-parameter raise, the `Command.link`
  conversion of partner_ids/partner_cc_ids, `clean_context` +
  `ContextReplace` before `mail.message.create`); the 28 valid field names
  kept in written order; tests.
- mail_thread_4/parameters.rs: `_get_message_create_valid_field_names` /
  `_get_message_create_ignore_field_names` /
  `_get_message_parameters_updated_for_rendering` (the
  `(render_values, kwargs)` pair) / `_get_source_from_ref` (xmlid string or
  `(model, ids)` tuple, the three error branches incl. the empty-source
  check) / `_get_log_valid_parameters` / `_get_notify_valid_parameters`
  (the 15 names + `mail_headers` for internal users) /
  `_is_notification_scheduled` (`@api.model`, through
  `mail.mail._parse_scheduled_datetime` and `cr.now()`) /
  `_raise_for_invalid_parameters` (the free `invalid_parameters_error` body);
  tests.
- mail_thread_4/notify.rs: `_notify_cancel_by_type_generic` (the verbatim
  SQL, the notif write and the `_notify_message_notification_update` call),
  `notify_cancel_by_type` (`@api.model`, `_is_internal` guard,
  `browse().check_access('read')`), `_notify_thread` (`_fallback_lang`
  rebind, the kwargs raise, `_notify_get_recipients`, the `uid2pid` map
  pre-filled into the `partner_id` field cache through `Cache::update`
  (Python `Field._insert_cache`), `_notify_thread_with_out_of_office`, the
  empty-recipients shortcut, the `scheduled_date` pop + the
  `mail.message.schedule` create with `json.dumps(kwargs)`, the inbox /
  email / web-push dispatches), `_notify_thread_by_inbox` (the sorted
  inbox pids/uids, the mail.notification create, the users fetch; the bus
  loop is the Store seam), `_notify_thread_by_email` (partners_data filter,
  base values, SafeMail/SafeNotification with `clean_context`, the batch
  size from `mail.batch_size or 50`, the classified-recipients iteration,
  the dedup maps (the `sorted(..., reverse=True)` dict comprehension), the
  `split_every` chunks, the duplicate-notification cancellation for
  partners and email-only recipients, `emails.send_after_commit()` /
  `send()`, the `mail_notify_force_send` context override and the
  `mail.mail.force.send.limit` check), `_notify_get_classified_recipients_iterator`
  (the lang grouping through `res.lang._lang_get`, the per-lang context,
  `_get_model_description` / `_notify_get_recipients_classify` /
  `_notify_by_email_prepare_rendering_context` calls, the `show_unfollow`
  update, the list-of-triples return).
- mail_thread_4/notify_email.rs: `_notify_by_email_prepare_rendering_context`
  (author/signature with the `Markup` string, the company resolution with
  the `company_id`-field guard, the website_url `http:` prefixing, the
  `_get_model_description` fallback, the record_name through textwrap, the
  `mt_comment` is_discussion check, the subtitles from context, the four
  display switches with their context `or`s), `_notify_by_email_render_layout`
  (the layout xmlid fallback, the subtitles str-ing, the `{**render_values,
  **recipients_group}` merge, `ir.qweb._render` with minimal_qcontext /
  raise_if_not_found / lang, the empty-body warning + `message.body`
  fallback, `mail.render.mixin._replace_local_links` with `get_base_url`),
  `_notify_by_email_get_base_mail_values` (the subject chain with the
  `hasattr` guard and the splitlines join, the 32-ancestors search and the
  tuple-key sort, the references string, `formataddr` external emails, the
  incoming to/cc dedup with `email_normalize`, the
  `_CUSTOMER_HEADERS_LIMIT_COUNT` threshold, the `Return-Path` from
  `record_alias_domain_id.bounce_email`, `_notify_by_email_get_headers`,
  `repr(headers)` through `py_repr`), `_notify_by_email_get_final_mail_values`
  (`(4, pid)` links), `_notify_by_email_get_base_notification_values`; tests.
- mail_thread_4/web_push.rs: `_notify_thread_by_web_push` (the unit-5 calls,
  the empty-devices return), `_web_push_get_partners_parameters` (the
  `(devices ids, private key, public key)` triple, the vapid keys from
  ir.config_parameter), `_web_push_send_notification` (the
  `MAX_DIRECT_PUSH` fork; the queue branch creates the `mail.push` records
  with `json.dumps(payload_by_lang and payload_by_lang[lang] or payload)`
  and triggers `mail.ir_cron_web_push_notification`), the
  `pick_payload` and/or-chain helper, `_notify_by_web_push_prepare_payload`
  (the title/icon, the tracking subtype body prefix, the poll branches
  through `ended_poll_ids` / `started_poll_ids` /
  `winning_option_id`, the voice-attachment labels, the
  `html2plaintext` body, the data dict); tests.
- mail_thread_4/recipients.rs: `_notify_get_recipients` (the pids union of
  partner_ids/partner_cc_ids, the `notify_skip_followers` user_notification
  fork, the `_get_recipient_data` call with the (model, ids) encoding and
  the `self.id if self else 0` key, the outgoing_email_to
  `email_split_and_normalize` emails, the skip-author computation through
  `_message_compute_real_author` with the mention exception, the
  `email_normalize_all` incoming guard, the `is False` active check, the
  is_cc flag from partner_cc_ids, the fixed email-only recipient dicts, the
  `skip_existing` existing-notification filter), `_notify_get_recipients_groups`
  (the four default groups with `_is_thread_message` for the user group's
  has_button_access); tests.
- mail_thread_4/tests.rs: defs/extension meta, the 33 method names in
  Python order with their decorator flags, the local constant copies.

## Not ported (todo!() in code)
- `set_message_pin` tail — `Store(bus_channel=message).add(message,
  ["pinned_at"])` needs `mail.tools.discuss.Store`
  (mail_thread.py:3141; mail/tools/discuss.py is unit mail-tls-discuss, planned 2026-12-23,
  same gap as the mail_message_2 unit's `_store_*` methods). The pin SQL and
  the cache invalidation already ran.
- `_notify_thread_by_inbox` bus loop — the `Store.LazyValue` /
  `Store(user, notification_type=..., notification_payload=...)` /
  `store.add(message, "_store_message_fields", fields_params=batch_vals)` /
  `modules.module.current_test` block (mail_thread.py:3591-3619). The
  inbox notifications and the users fetch already ran; the LazyValue
  followers search never executes before the seam, exactly like Python.
- `_web_push_send_notification` direct-send branch (`len(devices) <
  MAX_DIRECT_PUSH or force_direct_send`) — needs
  `mail.tools.web_push.push_to_end_point` / `DeviceUnreachableError` (the
  mail tools unit) and an HTTP client for `requests.Session`
  (mail_thread.py:4199-4225; `reqwest` is in `[workspace.dependencies]`,
  not in the unit crate). The queue branch (mail.push create + cron
  trigger) is ported.

## Dropped (no Rust equivalent needed)
- The `is_html_empty` entry of `render_values` (mail_thread.py:3985) — a
  Python function object given to the layout templates; the port's
  `render_values` travel as `Value`s, so the future ir.qweb engine owns the
  template helpers. All the other keys are kept.
- `raise ... from e` cause-chaining of `_get_source_from_ref` — the port
  returns the new error alone.

## Deviations from the Python behaviour
- The `message` recordset of the notify chain travels through the dynamic
  calls as its ids (`mail.message` browse on the receiving side), and the
  recordsets inside `render_values` / `_get_source_from_ref` /
  `_notify_get_recipients_groups`' thread as `(model_name, [ids])` tuples
  (`False` when empty) — the conventions of the mail-mdl-mail_thread_2 unit
  and of `mail.followers._get_recipient_data`.
- `_message_compute_author` returns the `[author_id, email_from]` tuple
  `Value`; Python `None` is `null`, a passed `False` author id stays
  `False` (the `is None` check is strict).
- `self.env['mail.thread']._notify_get_reply_to(...)[False]` reads the
  `"false"` key of the returned object (Python `False` key), with `"0"`
  accepted as the alternate encoding — the unit porting
  `_notify_get_reply_to` must use one of these two keys.
- `textwrap.shorten` is reimplemented (see textwrap.rs): the `regex`
  crate cannot express the `wordsep_re` lookarounds, so the chunking is a
  hand-written scanner with the same rules; the whitespace collapse covers
  `_munge_whitespace`; the placeholder-too-large `ValueError` is an
  internal error. Behavior verified against the local CPython 3.13
  (whose `shorten` docstring example is stale: `width=10` with the default
  placeholder gives `'[...]'`, not `'Hello [...]'`).
- `_mail_flat_thread`, `_CUSTOMER_HEADERS_LIMIT_COUNT` and `MAX_DIRECT_PUSH`
  are read from local constant copies (the mail_thread.rs unit keeps the
  originals as associated constants; unit crates cannot name each other).
  Subclass overrides of `_mail_flat_thread` (`discuss.channel`,
  `res.partner` set it False) are not visible until the integrator moves
  these attributes onto `ModelMeta`/`ModelClass`.
- `'show_unfollow': getattr(self, '_partner_unfollow_enabled', False)` is
  written as the constant `false` — the port has no model class-attribute
  store (nothing in the mail addon defines the attribute; other addons may).
- `_notify_get_classified_recipients_iterator` is a generator in Python;
  the port returns the list of `(lang, render_values, recipients_group)`
  triples, snapshotting the mutated `render_values` per group (the only
  in-file consumer reads it right away; the `show_unfollow` mutation
  happens before the yield as in Python).
- `_notify_get_recipients_groups` carries the group predicates as their
  Python source expressions (`pdata['type'] == 'user'`, `pdata['type'] ==
  'portal'`, `pdata['is_follower']`, `True`) — the classifier
  (`_notify_get_recipients_classify`, unit mail-mdl-mail_thread_5)
  evaluates them with `pdata` bound (e.g. through
  `odoo_tools::safe_eval::safe_eval`).
- The Python `set` values (valid-parameter names, the incoming-email
  dedup set, `msg_ids = list(set(...))`) keep the written / first-seen
  order in the port.
- `json.dumps(kwargs)` of the scheduled notifications keeps Python's
  value shapes but not the default `", "` separators (serde_json writes
  `","`) — `json.loads` is whitespace agnostic.
- `_web_push_send_notification`'s `payload_by_lang[device.partner_id.lang]`
  falls back on the plain payload when the lang is missing from the map
  (Python would raise KeyError); the falsy-per-lang fallback matches the
  `and/or` chain.
- `self.env.ref('mail.ir_cron_web_push_notification')._trigger()` is
  skipped when the xmlid is missing (Python's `_trigger` on an empty
  recordset is a no-op).
- `except ValueError` of `_get_source_from_ref` matches
  `OdooError::Internal` (the port's `ValueError` shape); the lookup call
  only does the xmlid resolution, so no other internal error is expected
  there.
- The `_get_*_valid_field_names` sets return their written order (Python
  set order is arbitrary and the only consumer joins them into a message).
- `with_context(clean_context(...))` uses `ContextReplace` (Python
  `with_context(dict)` replaces the context).

## Dependencies added
- none (the unit compiles with the generated unit-crate list: chrono /
  serde_json / log / mail-parser / regex — `mail-parser` is not used by
  this unit: no raw-email header is read in this range).

## For the integrator
- Replace the three `todo!()`s above: the two `mail.tools.discuss.Store`
  seams (mail_thread_4/messages.rs `set_message_pin`, mail_thread_4/notify.rs
  `_notify_thread_by_inbox`) once mail/tools/discuss.py is ported (re-wire
  `_users` of `_notify_thread_by_inbox` into the loop), and the web-push
  direct-send branch of mail_thread_4/web_push.rs `_web_push_send_notification`
  once a `mail.tools.web_push` port and an HTTP client exist (add
  `reqwest = { workspace = true }` to the mail crate then).
- Deduplicate the local constant copies with the mail_thread.rs unit:
  `messages::MAIL_FLAT_THREAD` (= `MailThread::MAIL_FLAT_THREAD`),
  `notify_email::CUSTOMER_HEADERS_LIMIT_COUNT` (=
  `MailThread::CUSTOMER_HEADERS_LIMIT_COUNT`), `web_push::MAX_DIRECT_PUSH`
  (= `MAX_DIRECT_PUSH`). Subclass overrides of `_mail_flat_thread`
  (discuss.channel, res.partner) still need a `ModelMeta`/`ModelClass`
  slot; same for `_partner_unfollow_enabled`.
- Runtime dependencies of the dynamic calls (they need the owning units to
  exist, no code to rewrite): `_fallback_lang` + `_track_*` (mail.track.mixin
  unit), `_partner_find_from_emails_single`, `_notify_get_reply_to`
  (mail_thread_3), `_notify_thread_with_out_of_office`,
  `_notify_get_recipients_for_extra_notifications`,
  `_web_push_truncate_payload`, `_get_model_description`,
  `_notify_get_recipients_classify`,
  `_notify_get_recipients_groups_fillup` (mail_thread_5),
  `_notify_by_email_get_headers` (only called here; defined by another mail
  model / enterprise addon), `mail.followers._get_recipient_data`
  (mail_followers unit — keep the `(model, ids)` `records` encoding and the
  `"0"` no-record key), `mail.message._is_thread_message` (mail_message_2 —
  keep the `thread` + `thread_model` keyword convention),
  `mail.message._notify_message_notification_update` (mail_message_2),
  `mail.mail._parse_scheduled_datetime` / `send` / `send_after_commit` /
  `create` (mail_mail unit), `ir.model.data._xmlid_to_res_id` /
  `_xmlid_to_res_model_res_id`, `ir.qweb._render`,
  `mail.render.mixin._replace_local_links`, `res.lang._lang_get`,
  `ir.config_parameter.get_int` / `get_str`, `res.users._is_internal`,
  `mail.message.schedule.create`, `mail.notification.create` / `write` /
  `search`, `mail.push` / `mail.push.device` models, `ir.cron._trigger`.
- Return-shape contracts this unit defines for its callers: the `message`
  parameter is the mail.message ids; `_message_compute_author` returns
  `[author_id, email_from]` (`null` for Python `None`); `_message_create`
  returns the created mail.message recordset; `_get_source_from_ref`
  returns `(template, view)` with `(model, ids)` tuples or `False`;
  `_message_compute_parent_id` returns the parent id or `null`;
  `_notify_thread` / `_notify_get_recipients` return the recipients_data
  list of dicts; `_notify_get_classified_recipients_iterator` returns the
  list of `(lang, render_values, recipients_group)` triples;
  `_web_push_get_partners_parameters` returns
  `(devices ids, private key, public key)`.
- `_notify_get_reply_to`'s no-record entry must be keyed `"false"` (or
  `"0"`; `shared::falsy_key_value` accepts both) — align with the unit
  that ports it.
