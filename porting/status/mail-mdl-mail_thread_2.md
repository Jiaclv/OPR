# mail-mdl-mail_thread_2
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/mail_thread_2.rs` + `mail_thread_2/` submodule directory)
- Source: addons/mail/models/mail_thread.py L76-1576, methods part — the 49 methods
  of `mail.thread` whose `def` lies in L186-1576 (the class head with meta and fields
  is unit mail-mdl-mail_thread)
- Status: complete — all 49 methods registered with ported bodies, no `todo!()`
  left in this unit (verified 2026-12-23 after the precommit-data / mail-parser
  gaps were closed)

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
- mail_thread_2/track.rs (:546-791): `_track_clear` (super + the two precommit
  pops), `_track_execute` (super + `_track_log` + per-record `_track_post_template`),
  `_track_set_log_author` / `_track_set_log_message` /
  `_track_set_log_message_for_target` (the `precommit.data.setdefault(...)`
  writers through `Callbacks::data_mut` + `shared::data_entry`),
  `_track_add` / `_track_record` (super + author/body side channels),
  `_track_log` (the bodies/authors precommit branches, per-record
  `_track_log_get_default_subtype` / `_track_log_get_default_body`,
  message_post for subtypes, the author-grouped batching through
  `split_every(mail.batch_size or 50)` + `_message_log_batch`),
  `_track_log_get_default_body` (empty string), `_track_log_get_default_subtype`
  (empty `mail.message.subtype` recordset), `_track_clear_for_template` (pop),
  `_track_prepare_for_template` (`precommit.add` of the bound finalize callback +
  the filtered data write), `_track_finalize_for_template` (cleaned-context sudo
  browse + `_fallback_lang`, per-record `_track_post_template`, clear, returns the
  data), `_track_post_template` (MissingError guard, composition_mode /
  message_type / notify_author_mention defaults, `message_mail_with_source` vs
  `message_post_with_source`), `_track_template_parameters` (empty dict).
- mail_thread_2/routing.rs (:797-1170): `_routing_warn` (log + ValueError →
  internal error with the short message only), `_routing_create_bounce_email`
  (bounce email via `mail.mail.create().send()`, MAILER-DAEMON from / catchall
  fallbacks, the headers read from the parsed message), `_routing_handle_bounce`
  (blacklist-enabled models loop, notification write), `_routing_check_route`
  (full model/thread_id/alias validation incl. the author lookup through
  `_partner_find_from_emails_single` and `_alias_get_error` /
  `_alias_bounce_incoming_email`), `_routing_reset_bounce`, `_detect_is_bounce`
  (bounce aliases / mailer-daemon local part / `message.get_content_type()`),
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
  rec-ids value, `ret_value`, `id_key`, the `Route` + `RouteCheck` types, the
  registry-level stand-ins for `hasattr` / `isinstance(..., mail.thread)`), the
  raw-message readers (`message_headers_of` through
  `odoo_tools::mail::decode_message_header` + the parser's decoded subject /
  content type, `message_content_type_of`), and the precommit-data helpers
  (`data_entry` = `setdefault(key, {})`, `model_and_ids_of_value` /
  `model_ids_to_value` for the `[model_name, [ids...]]` recordset references).
- Logging goes through `log::info!(target: "odoo.addons.mail.models.mail_thread", ..)`
  (the Python `_logger` name, mail_thread.py:67).
- Tests (12, all passing): extension meta/registration, the 49 method names and
  their decorators in Python order, `Route` round-trip through the `Value`
  boundary, `_detect_loop_headers` on the three reference shapes, `_routing_warn`
  raise/no-raise, `_track_clear` pops only its two keys,
  `_track_set_log_message`/`_track_set_log_author` writes (author as id),
  `_track_log` message_post branch (logged body priority, author id, subtype,
  tracking values, the initial-values projection the subtype override receives),
  `_track_log` batching branch (default bodies, author_id null, message_type,
  tracking values map, no message_post), the `mail.tracking.target.message.*`
  shape of `_track_set_log_message_for_target` + the target branch of `_track_log`,
  `_track_prepare_for_template` data + `_track_finalize_for_template`
  (sudo browse, `_fallback_lang`, clear, returned data), and the raw-message
  header/content-type reads (`Return-Path` join, decoded `Subject`, first `To`,
  `multipart/report` / `text/plain` default). The fixtures run over
  `Cursor::null` with stub methods installed in the chains; the capture slots are
  serialized with a test mutex because they are process-global.

## Not ported (todo!() in code)
- none.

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
  travel as `Object`s with the string form of the ids as keys (`Id::Db` decimals;
  `Id::New` keeps its `<NewId …>` display — `_track_finalize_for_template` only
  browses the decimal keys, Python would browse the new ids too).
- `ast.literal_eval(alias.alias_defaults)` → `odoo_tools::safe_eval::const_eval`.
- **precommit data shapes** (the contract the other track units must follow):
  - `mail.tracking.author.{model}`: `{record_id_str: author_id_int}` — Python
    stores the author *recordset*; the port's data carries `Value`s, so the id is
    stored (`_track_log` only reads `authors[record.id].id`).
  - `mail.tracking.message.{model}`: `{record_id_str: body_value}`.
  - `mail.tracking.target.message.{target_model}`:
    `{target_id_str: {parent_model: {parent_id_str: body}}}`.
  - `mail.tracking.create.{model}`: `{record_id_str: field_names}`.
- **recordset references that Python reads `._name` on** (`track_records` of
  `_track_execute` / `_track_log` / `_track_set_log_message_for_target`, `records`
  of `_track_record`): the port carries them as `[model_name, [ids...]]`
  (`shared::model_and_ids_of_value` / `model_ids_to_value`); a plain id list is
  parsed with an unknown model and the target-key readers raise a loud internal
  error naming the convention. See "For the integrator" — the committed
  `track_mixin.rs:608` currently passes plain ids.
- The header reads of the raw message: `Return-Path` through
  `odoo_tools::mail::decode_message_header` (a raw scan that unfolds but does not
  RFC2047-decode — equivalent for the address headers Python reads there);
  `subject`/`To` through the parser's decoded values (`subject()` is RFC2047
  decoded like Python's `message.get`; `To` takes the first value like
  `message['To']`); `get_content_type()` is the lowercased `maintype/subtype`
  with the `text/plain` default.
- Same-file methods that are override seams (`_creation_subtype`, `_track_*`,
  `message_subscribe`/`message_unsubscribe`, `_routing_create_bounce_email`,
  `_detect_write_to_catchall`, …) are invoked through `recs.call(...)`, so
  concrete-model overrides dispatch; private helpers (`Route`, the `*_impl`
  bodies) are called directly.

## Dependencies added
- none (the unit compiles with the crate's existing dependencies; `mail-parser`,
  `log` and the `Callbacks::data_*` API arrived with the regenerated snapshot).

## For the integrator
- **Contract conflict to resolve with unit mail-mdl-mail_thread_blacklist
  (track_mixin.rs)**: its `_track_finalize` calls
  `parents._track_execute(..., track_records = rec_ids_value(&record))`
  (track_mixin.rs:608) — plain ids. This unit reads `track_records._name` for the
  `mail.tracking.target.message.{model}` precommit key (mail_thread.py:647) and
  therefore expects `[model_name, [ids...]]`; with plain ids it raises an internal
  error naming the convention. Fix at integration: wrap the call site with
  `mail_thread_2::shared::model_ids_to_value(model, ids)` (one line), or relax
  this unit to a fallback. The same convention applies to `records` of
  `_track_record` (mail_thread.py:613) and to the `records._name` reads inside
  the mixin's own `_track_record` / `_track_add`.
- **precommit data contract**: the mixin unit writes `mail.tracking.{model}`,
  `mail.tracking.end_values.{model}`, `mail.tracking.target.{model}`,
  `mail.tracking.target.fnames.{model}` with recordsets inside — the port's data
  carries `Value`s, so those recordsets must travel as ids as well (the mixin
  already browses them back by model, track_mixin.rs:590). The author entries of
  `mail.tracking.author.{model}` are ids in this port (see Deviations).
- `recs.call` seams that need the other units/models at runtime: `message_post`,
  `message_mail_with_source`, `message_post_with_source`, `message_notify`,
  `message_parse`, `_message_parse_post_process`, `_message_log_batch`
  (mail_thread_3/4/5), `_message_auto_subscribe` (mail_thread_4),
  `_track_discard` / `_track_disabled` / `_track_get_fields` / `_track_prepare` /
  `_track_finalize` (mail.track.mixin port, unit mail-mdl-mail_thread_blacklist),
  `_fallback_lang` (mail_thread_3), `message_update`, `message_new`
  (mail_thread_3), `_mail_find_user_for_gateway`,
  `_partner_find_from_emails_single`, `_message_receive_bounce`,
  `_message_reset_bounce`, `_mail_get_primary_email_field` (mail_thread_3),
  `_mail_get_operation_for_mail_message_operation` (models unit),
  `_insert_followers` (mail_followers unit), plus the cross-model calls
  `mail.followers._search` / `_insert_followers`,
  `mail.message._read_group` / `flush_model` / `search_count` / `search`,
  `ir.attachment._read_group`, `ir.config_parameter.get_int` / `get_str`,
  `ir.qweb._render`, `ir.model._get` / `_get_id`,
  `ir.model.data._xmlid_to_res_id`, `mail.alias._alias_get_error` /
  `_alias_bounce_incoming_email`, `mail.gateway.allowed.search_count`,
  `mail.alias.domain.search`, `res.users.has_group`, `mail.mail.create().send()`,
  `res.partner` / `res.users` reads. All already go through
  `recs.model(..).call(..)` — nothing to rewrite, they only need the target
  units to exist.
- `MessageHeaders`/`Route`/`RouteCheck`, `data_entry`,
  `model_and_ids_of_value`/`model_ids_to_value` and the `*_impl` bodies are
  `pub(super)`-shaped for reuse by mail_thread_3/4/5 once the units merge into
  one crate (`mail_thread_2::gateway::message_process_impl` is the entry point
  the fetchmail/mail-gateway code calls).
