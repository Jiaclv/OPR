# mail-mdl-mail_thread_2
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/mail_thread_2.rs` + `mail_thread_2/` submodule directory)
- Source: addons/mail/models/mail_thread.py L76-1576, methods part — the 49 methods
  of `mail.thread` whose `def` lies in L186-1576 (the class head with meta and fields
  is unit mail-mdl-mail_thread)
- Status: partial — every one of the 49 methods is registered with a ported body;
  the gaps are the three todo!() seams listed below (`cr.precommit.data` and the
  email-parser dependency)

## Ported
- mail_thread_2.rs: the pure-extension `ModelDef` (`ModelMeta::extending(&["mail.thread"])`)
  registering the 49 methods in Python file order, with their decorators
  (`@api.model` × 17, `@api.model_create_multi` on `create`,
  `@api.depends('message_follower_ids')` on the two followers computes, `.private()`
  kept on the `_compute_field_value` override).
- mail_thread_2/computes.rs (mail_thread.py:186-340): `_compute_message_partner_ids`,
  `_inverse_message_partner_ids` (message_subscribe/unsubscribe with postponed
  unsubscription), `_search_message_partner_ids` (portal guard + mail.followers
  `_search` + id-in-query), `_compute_message_is_follower` / `_search_message_is_follower`,
  `_compute_has_message` (raw SQL) / `_search_has_message` (query-token leaf),
  `_compute_message_needaction` / `_search_message_needaction` (Domain OR with the
  falsy-relation branch), `_compute_message_has_error` (named-param SQL) /
  `_search_message_has_error` (`('message_ids', 'any', domain)` leaf),
  `_compute_message_attachment_count` (`ir.attachment._read_group`).
- mail_thread_2/crud.rs (:346-536): `create` (nosubscribe propagation, uid subscription
  through `mail.followers._insert_followers`, `_message_auto_subscribe` per record,
  subtype/creation-message logging, `_message_log_batch`, `_track_prepare_for_template`),
  `write`, `unlink` (message/follower/scheduled-message cleanup around the super call),
  `get_empty_list_help` (alias lookup + the four help-message branches),
  `get_views` (`has_activities` flag), `_compute_field_value` (stored-computed group
  via `registry.field_computed` → `_track_prepare`), `_creation_subtype`,
  `_creation_message`, `_check_can_update_message_content`.
- mail_thread_2/track.rs (:546-791): `_track_clear` (super + precommit seam),
  `_track_execute` (super + `_track_log` + per-record `_track_post_template`),
  `_track_add` / `_track_record` (super + author/body side channels),
  `_track_log_get_default_body` (empty string), `_track_log_get_default_subtype`
  (empty `mail.message.subtype` recordset), `_track_post_template` (MissingError
  guard, composition_mode/message_type/notify_author_mention defaults,
  `message_mail_with_source` vs `message_post_with_source`),
  `_track_template_parameters` (empty dict). The precommit-backed ones are the
  todo!() seams below.
- mail_thread_2/routing.rs (:797-1170): `_routing_warn` (log + ValueError →
  internal error with the short message only), `_routing_create_bounce_email`
  (bounce email via `mail.mail.create().send()`, MAILER-DAEMON from / catchall
  fallbacks — header reads are the todo seam),
  `_routing_handle_bounce` (blacklist-enabled models loop, notification write),
  `_routing_check_route` (full model/thread_id/alias validation incl. the author
  lookup through `_partner_find_from_emails_single` and `_alias_get_error` /
  `_alias_bounce_incoming_email`), `_routing_reset_bounce`, `_detect_is_bounce`,
  `_detect_loop_sender_domain`, `_detect_loop_sender` (loop.minutes /
  loop.threshold counters, create-date window, `_read_group` on mail.message,
  qweb bounce), `_detect_loop_headers`, `_detect_write_to_catchall`.
- mail_thread_2/gateway.rs (:1172-1576): `message_route` (the four heuristics:
  bounce short-circuit, reply via References/In-Reply-To with the 32-ref limit,
  alias matching with `const_eval` of `alias_defaults`, fallback model, catchall
  bounce, final ValueError), `_message_route_process` (per-route
  message_update/message_new with access check through
  `_mail_get_operation_for_mail_message_operation`, alias bounce on failure through
  a fresh committed pool cursor, odoobot thread_root, subtype resolution, post
  params cleanup, message_notify vs message_post, partner_ids post-update),
  `message_process` (message_parse through the chain, duplicate Message-Id check
  with `pg_try_advisory_xact_lock`, loop guards,
  `_message_parse_post_process` merge, `_message_route_process`).
- mail_thread_2/shared.rs: the `Value`-boundary plumbing (ids of a value,
  rec-ids value, `ret_value`, `id_key`, `Route` + `RouteCheck`, the registry-level
  stand-ins for `hasattr` / `isinstance(..., mail.thread)`), and the two todo seams
  (`precommit_data`, `message_headers_of`, `message_content_type_of`).
- Tests (5, all passing): extension meta/registration, the 49 method names and
  their decorators in Python order, `Route` round-trip through the `Value` boundary,
  `_detect_loop_headers` on the three reference shapes, `_routing_warn`
  raise/no-raise.

## Not ported (todo!() in code)
- `cr.precommit.data` readers/writers — `tools.misc.Callbacks.data` (the aggregation
  dict cleared by `run()`) has no equivalent on `odoo::sql_db::Callbacks` yet. The
  seam is `shared::precommit_data()`; the bodies behind it are
  `_track_clear` (mail_thread.py:549-550), `_track_set_log_author` (:573),
  `_track_set_log_message` (:581), `_track_set_log_message_for_target` (:589),
  `_track_log` (:647-653 + the whole posting tail), `_track_clear_for_template`
  (:723), `_track_prepare_for_template` (:727-729, also `precommit.add` of the
  bound callback), `_track_finalize_for_template` (:734-747).
- The raw-message header reads of `_routing_create_bounce_email` —
  `decode_message_header(message, 'Return-Path')`, `message.get('subject')`,
  `message['To']` (:808-824) — need the `mail-parser` crate
  (`odoo_tools::mail::decode_message_header`), which is not in this unit's
  dependency list. The seam is `shared::message_headers_of()`.
- `message.get_content_type()` of `_detect_is_bounce` (:1036) — same dependency.
  The seam is `shared::message_content_type_of()`.

## Dropped (no Rust equivalent needed)
- `if typing.TYPE_CHECKING` imports and annotations — type-hint plumbing.
- `isinstance(message, EmailMessage)` in `message_route` (:1208) — messages cross
  the `Value` boundary as raw RFC 2822 bytes (the ported `ir.mail_server`
  convention), so the type check has no meaning; `message_process` hands the raw
  value to `message_parse` instead of `email.message_from_bytes` (the parse step
  lives in the `message_parse` unit).
- `ast`/`lxml`/`email`/`hmac`/... module imports of L1-54 — owned by the units of
  the tools they use.

## Deviations from the Python behaviour
- Recordsets that Python keeps inside `message_dict` (`bounced_partner`,
  `bounced_message`, qweb `res_company`) cross the `Value` boundary as ids; within
  the unit the typed bodies keep the dict mutations in place (author_id,
  popped keys), exactly like the Python dict updates.
- Gateway routes: the alias recordset travels as its id; `thread_id`/`user_id`/alias
  values `0`/`False`/`None` all normalize to `None` (`Route.thread_id`), so Python's
  `0 in thread_ids` becomes "falsy thread id" — only observable for an API caller
  passing `thread_id=None` explicitly (`search_new` would be False in Python).
- `('id', 'in', followers.subselect(SQL('res_id')))` (:240, :261) and the raw-SQL
  subselect of `_search_has_message` (:278) are carried as a query token
  (`query.to_token()`), which the domain machinery resolves to the same
  `id IN (SELECT ...)` — the port has no SQL tokens.
- Search methods that return `NotImplemented` return `Ret::None` (the convention of
  the ported account units).
- The `isinstance` tests against registry classes have no ancestry API yet:
  `isinstance(self.env[self._name], self.env.registry['mail.activity.mixin'])`
  (:497) → the class's method chain contains `activity_schedule`;
  `isinstance(bounced_record, self.pool['mail.thread'])` (:867) → the chain contains
  `_message_auto_subscribe`.
- `get_views` skips the `has_activities` injection silently when `res["models"]` or
  the model key is absent (Python would KeyError).
- `_detect_loop_headers` tolerates falsy `references`/`in_reply_to` (Python would
  raise TypeError on `'x' in False`); `False in operand` of
  `_search_message_needaction` becomes "any falsy item".
- `_routing_check_route`'s two `assert`s are structural invariants of the typed
  `Route` (5 fields, list/tuple) and dropped.
- The `with self.pool.cursor() as new_cr` branch of `_message_route_process`
  commits the fresh cursor after `_alias_bounce_incoming_email` (the Python context
  manager commits on its clean exit; the port's cursor must commit explicitly).
- Dicts keyed by record id (`bodies` of `_message_log_batch`, the precommit data)
  travel as `Object`s with the decimal id strings as keys.
- `ast.literal_eval(alias.alias_defaults)` → `odoo_tools::safe_eval::const_eval`.
- Same-file methods that are override seams (`_creation_subtype`,
  `_track_*`, `message_subscribe`/`message_unsubscribe`,
  `_routing_create_bounce_email`, `_detect_write_to_catchall`, …) are invoked
  through `recs.call(...)`, so concrete-model overrides dispatch; private helpers
  (`Route`, the `*_impl` bodies) are called directly.

## Dependencies added
- none (the unit compiles with the crate's existing dependencies; `mail-parser`
  is listed under "For the integrator" because the unit crate's Cargo.toml is
  generated).

## For the integrator
- Add `mail-parser = { workspace = true }` to `crates/addons/mail/Cargo.toml`,
  then replace `shared::message_headers_of` /
  `shared::message_content_type_of` with
  `odoo_tools::mail::decode_message_header(mail_parser::Message::parse(&bytes), ..)`
  and the parsed content type; the message value is the raw RFC 2822 bytes
  (`Value::Binary`), matching the `ir.mail_server` port.
- Add a `data` dict to `odoo::sql_db::Callbacks` (the port of
  `tools.misc.Callbacks.data`, cleared by `run()` and able to hold `Value`s — the
  Python stores recordsets there, the port should store ids), then replace the
  `shared::precommit_data()` todo and fill in the eight `_track_*` bodies listed
  above. `_track_prepare_for_template` also needs `Callbacks::add` to carry the
  bound `_track_finalize_for_template` callback (the port's `add` already accepts a
  `'static` closure — clone the recordset into it).
- `recs.call` seams that need the other units/models at runtime: `message_post`,
  `message_mail_with_source`, `message_post_with_source`, `message_notify`,
  `message_parse`, `_message_parse_post_process` (mail_thread_3/4/5),
  `_message_auto_subscribe`, `_message_log_batch` (mail_thread_3/4),
  `_track_discard` / `_track_disabled` / `_track_get_fields` / `_track_prepare`
  (mail.track.mixin unit), `message_subscribe` / `message_unsubscribe`
  (mail_thread_4), `message_update`, `message_new` (mail_thread_3),
  `_mail_find_user_for_gateway`, `_partner_find_from_emails_single`,
  `_message_receive_bounce`, `_message_reset_bounce` (mail_thread_3),
  `_mail_get_primary_email_field` (mail_thread_3/4/5),
  `_mail_get_operation_for_mail_message_operation` (another mail unit),
  `_insert_followers` (mail_followers unit), `_get_operation`-style access via
  `check_access`, plus the cross-model calls `mail.followers._search`,
  `mail.message._read_group` / `flush_model` / `search_count` / `search`,
  `ir.attachment._read_group`, `ir.config_parameter.get_int` / `get_str`,
  `ir.qweb._render`, `ir.model._get` / `_get_id`, `ir.model.data._xmlid_to_res_id`,
  `mail.alias._alias_get_error` / `_alias_bounce_incoming_email`,
  `mail.gateway.allowed.search_count`, `res.users.has_group`,
  `mail.mail.create().send()`, `res.lang`-free. All go through `recs.model(..).call(..)`
  already — nothing to rewrite, they only need the target units to exist.
- `MessageHeaders`/`Route`/`RouteCheck` and the `*_impl` bodies are
  `pub(super)`/`pub(crate)`-shaped for reuse by mail_thread_3/4/5 once the units
  merge into one crate (`mail_thread_2::gateway::message_process_impl` is the
  entry point the fetchmail/mail-gateway code calls).
