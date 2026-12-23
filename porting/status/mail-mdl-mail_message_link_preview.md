# mail-mdl-mail_message_link_preview
- Crate: odoo-addon-mail
- Source: addons/mail/models/mail_message_link_preview.py, mail_message_reaction.py, mail_message_schedule.py, mail_message_subtype.py, mail_message_translation.py, mail_notification.py, mail_poll.py, mail_poll_option.py, mail_poll_vote.py, mail_presence.py, mail_push.py, mail_push_device.py
- Status: partial (all models and methods declared; the discuss `Store` callers, the web-push tools and the two babel helpers are `todo!()`)
## Ported
- mail_message_link_preview.rs (entry): module map, shared dynamic-call helpers (`ids_of_value`, `ret_value`, `ret_records`, `value_of_records`, `records_of_value`, `ids_value_list`, `records_ids_eq`, `current_persona`, `format_list`), `defs()` with the twelve classes, tests.
- mail_message_link_preview/mail_message_link_preview.rs: `MessageMailLinkPreview` (`mail.message.link.preview`) — fields, `_unique_message_link_preview`, `_bus_channels` (dynamic call), `_hide_and_notify` / `_unlink_and_notify` (the field writes and the `unlink()` are real; the `Store` notifications are todo), `_store_message_link_preview_fields` (todo).
- mail_message_link_preview/mail_message_reaction.rs: `MailMessageReaction` (`mail.message.reaction`) — fields, the two partial unique indexes and the CHECK constraint (no methods in Python).
- mail_message_link_preview/mail_message_schedule.rs: `MailMessageSchedule` (`mail.message.schedule`) — fields; `create` (super + `_trigger_list` on the deduplicated scheduled dates), `_send_notifications_cron`, `force_send`, `_send_notifications` (grouping, `exists()` filter, JSON `notification_parameters` merge, `record._notify_thread(...)` through dynamic calls, unlink), `_send_message_notifications`, `_update_message_scheduled_datetime` (`_trigger`), `_group_by_model`.
- mail_message_link_preview/mail_message_subtype.rs: `MailMessageSubtype` (`mail.message.subtype`) — 10 fields; `_get_auto_subscription_subtypes` (ormcache 'model_name'), `default_subtypes`, `_default_subtypes` (ormcache uid/su/model_name), `write` (master-data protection), `_unlink_except_protected` (@api.ondelete), `_get_model_info_by_xmlid`.
- mail_message_link_preview/mail_message_translation.rs: `MailMessageTranslation` (`mail.message.translation`) — fields (incl. the `create_date` index redeclaration), `GOOGLE_LANG_CODES`, `target_lang_of`, `_gc_translations` (@api.autovacuum), `_get_request_lang`, `_get_target_lang`; `_get_source_lang_name` is todo.
- mail_message_link_preview/mail_notification.rs: `MailNotification` (`mail.notification`) — 11 fields, 2 CHECK constraints, 2 indexes + 1 partial unique index; `create` (message `check_access('read')`, `read_date` stamping), `write` (admin check, `read_date` stamping), `_gc_notifications` (GC_UNLINK_LIMIT, `(done, remaining)` tuple), `format_failure_reason` (through `fields_selection::selection_description_selection`), `_filtered_for_web_client`; `_store_notification_fields` is todo.
- mail_message_link_preview/mail_poll.rs: `MailPoll` (`mail.poll`) — 7 fields, 2 UNIQUE constraints; `_compute_winning_option_ids`, `_check_option_ids` (@api.constrains), `_end_expired_polls` (search_fetch with the `"now"` domain leaf); `_store_poll_fields`, `_end_and_notify`, `_poll_on_delete` are todo.
- mail_message_link_preview/mail_poll_option.rs: `MailPollOption` (`mail.poll.option`) — 7 fields, CHECK constraint; `write` (poll immutable), `_compute_selected_by_self` (persona + Domain + search_fetch), `_compute_number_of_votes` (`_read_group`), `_compute_vote_percentage` (largest remainder method extracted into the pure, tested `largest_remainder_percentages`); `_store_poll_option_fields` is todo.
- mail_message_link_preview/mail_poll_vote.rs: `MailPollVote` (`mail.poll.vote`) — 4 fields, CHECK constraint + 2 unique indexes with messages; `create` (closed-poll ValidationError), `_check_allow_multiple_options` (`_read_group` with having), `_compute_is_self_vote`, `_search_is_self_vote` (`NotImplemented` → internal error); `_store_vote_fields` is todo.
- mail_message_link_preview/mail_presence.rs: `MailPresence` (`mail.presence`) — the four timer constants, 5 fields (datetime defaults as `DefaultFn` closures), 2 partial unique indexes + CHECK constraint; `create`, `write` (status-change tracking), `unlink`, `_try_update_presence` (commit on success, rollback on the three PG concurrency classes, others propagate), `_update_presence` (write-or-create on `presence_ids`), `_gc_bus_presence` (@api.autovacuum); `_send_presence` is todo.
- mail_message_link_preview/mail_push.rs: `MailPush` (`mail.push`) — fields; `_push_notification_to_endpoint` ported up to the `requests.Session()` creation, then todo.
- mail_message_link_preview/mail_push_device.rs: `MailPushDevice` (`mail.push.device`) — 4 fields (the `partner_id` lambda default as a `DefaultFn`), UNIQUE constraint; `get_web_push_vapid_public_key` (everything but `generate_vapid_keys`), `register_devices` (everything but the `InvalidVapidError` raise), `unregister_devices`, `_verify_vapid_public_key`, `json_dumps`.
## Not ported (todo!() in code)
- `MailMessageTranslation._get_source_lang_name` — `babel.Locale(...).get_display_name(...)` needs the babel crate (not in the unit dependencies) (mail_message_translation.py:61).
- `MailNotification._store_notification_fields` — needs `mail.tools.discuss.Store.FieldList` (mail tools unit) (mail_notification.py:133).
- `MailPoll._store_poll_fields` — same (mail_poll.py:54).
- `MailPoll._end_and_notify` — `mail.message._record_by_message` (unit mail-mdl-mail_message_2) returns `{message_id: [ids]}` without the model name, so the thread recordsets cannot be decoded, and the body then needs `Store.Stores` (mail_poll.py:61).
- `MailPoll._poll_on_delete` — same two gaps (mail_poll.py:81).
- `MailPollOption._store_poll_option_fields` — needs `Store.FieldList` (mail_poll_option.py:99).
- `MailPollVote._store_vote_fields` — needs `Store.FieldList` (mail_poll_vote.py:79).
- `MailPresence._send_presence` — needs `Store.Stores`; the Python body is a no-op on an empty recordset, which the port keeps before the todo (mail_presence.py:101).
- `MailPush._push_notification_to_endpoint` — needs `requests.Session` and `mail.tools.web_push.push_to_end_point` / `DeviceUnreachableError` (no requests crate in the unit dependencies; web push unit) (mail_push.py:34).
- `MailPushDevice.register_devices` — the `raise InvalidVapidError` branch (the exception class lives in mail.tools.jwt) (mail_push_device.py:52).
- `generate_vapid_keys` helper — mail.tools.jwt (mail tools jwt unit) (mail_push_device.py:41).
- `MessageMailLinkPreview._hide_and_notify` / `_unlink_and_notify` per-record notification — `Store(bus_channel=self).delete(...)` helpers `hide_and_notify_impl` / `unlink_and_notify_impl` (mail_message_link_preview.py:31, 37).
- `MessageMailLinkPreview._store_message_link_preview_fields` — needs `Store.FieldList` (mail_message_link_preview.py:40).
## Dropped (no Rust equivalent needed)
- `mail.message.subtype._clear_cache_name = 'default'` — no slot in `ModelMeta` (the ORM resolves the cache through `models_cached::cached_spec` only); kept for the integrator in the module docs of the entry file and of mail_message_subtype.rs.
- `PollValues(dict)` (mail_poll.py:8) — a dict subclass whose server-set flag is part of the discuss `Store`; mentioned in the mail_poll.rs module docs.
- `tools.mute_logger("odoo.sql_db")` in `_try_update_presence` (mail_presence.py:72) — Python logging machinery; the concurrency classes themselves are ported (`SqlError::is_concurrency_error` covers exactly `PG_CONCURRENCY_EXCEPTIONS_TO_RETRY`).
- `requests.Session` object threading in `_push_notification_to_endpoint` — dropped with the todo (no HTTP client in the unit dependencies).
## Deviations from the Python behaviour
- `_group_by_model` keys the model-less schedules by the empty string instead of `False`, and returns first-seen key order (Python dict order) as a `Vec<(String, Records)>` — the unit crate has no `indexmap` dependency; the registered `_group_by_model` returns `{model: [model, [ids]]}`.
- `create` of mail.message.schedule preserves first-seen order for the deduplicated `scheduled_datetime` set passed to `_trigger_list` (Python's `set(...)` order is hash-arbitrary).
- `_get_auto_subscription_subtypes` returns `(child_ids, def_ids, all_int_ids, parent, relation)` as a `Value::Tuple`; `parent` keys are decimal id strings, `relation` values are first-seen order lists (Python: `set`), and the `False` relation key is the empty string. `parent[subtype.id]` carries `null` when `parent_id` is unset (Python: `None`).
- `default_subtypes` returns three recordsets in the `[[model, [ids]], ...]` wire shape (a `Value` cannot hold recordsets, contract §14); `poll_end_dt`-less searches pass `"now"` as the domain leaf like the Python string.
- `_search_is_self_vote` raises an internal error for operators other than `in` where Python returns `NotImplemented` (surfaces as `TypeError` in Python).
- `_send_notifications`: a `notification_parameters` value decoding to a non-dict JSON raises an internal error (Python raises TypeError/AttributeError in the `else` branch, which is not swallowed); a non-dict `default_notify_kwargs` silently degrades to `{}` (Python raises TypeError on `dict(...)`).
- `_send_presence` on an empty recordset is a no-op before the todo (Python: an empty `Store.Stores()` — no observable side effect).
- `mail.message.reaction` has no `use odoo::prelude::*;` header — the file declares fields only and nothing from the prelude is used (the import warns when unused; same shape as `mail_message_3.rs`).
- `MailPushDevice.register_devices` compares `mail_push_device.partner_id != self.env.user.partner_id` through `records_ids_eq` (Python `__eq__` ignores the environment, models.py:6125).
- `GOOGLE_LANG_CODES` is a `HashMap`; `target_lang_of` falls back on the language part before the first `_`, like `request_lang.split("_")[0]`.
## Dependencies added
- None (the unit's Cargo.toml already lists everything used: serde_json, chrono, regex-less, log, odoo-tools; `indexmap` is deliberately not added — see Deviations).
## For the integrator
- Replace every `todo!` listed under "Not ported" once `mail.tools.discuss.Store` (mail tools unit), `mail.tools.jwt` / `mail.tools.web_push` (mail tools units), babel (tools-a) and `requests` exist.
- `mail.message._record_by_message` (unit mail-mdl-mail_message_2) must carry the model name in its wire form before `MailPoll._end_and_notify` / `_poll_on_delete` can be ported (`{message_id: [ids]}` → e.g. `{message_id: [model, [ids]]}`).
- `res.users._get_current_persona` (unit mail-mdl-res_role) must keep the `[[model, [ids]], [model, [ids]]]` wire shape decoded by `current_persona`.
- `_notify_thread` / `_trigger` / `_trigger_list` / `get_str` / `set_str` / `message_post` receivers must decode the `[model, [ids]]` recordset shape of `value_of_records` (see `models.rs` of the same crate for the mirror helper).
- `ModelMeta` (or the cached-spec table) needs a slot for `_clear_cache_name = 'default'` on `mail.message.subtype` to clear the `'default'` registry cache on create/write/update.
- `odoo_tools::i18n::format_list` (tools-a) is itself a `todo!()`; the UserError/ValidationError messages of mail.message.subtype, mail.poll.option and mail.poll.vote call it and will surface its todo.
