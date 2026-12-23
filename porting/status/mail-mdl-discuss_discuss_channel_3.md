# mail-mdl-discuss_discuss_channel_3
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/discuss_discuss_channel_3.rs` + `discuss_discuss_channel_3/` submodule directory)
- Source: addons/mail/models/discuss/discuss_channel.py L1586-2181 (the file
  end), methods part — the 30 methods of `discuss.channel` whose `def` lies
  between L1586 (`_broadcast`) and L2181 (the end of `web_read_group`); the
  class head (meta, fields) and the methods of L85-1579 are the
  discuss_discuss_channel / _2 units
- Status: partial — every one of the 30 methods is registered; 23 bodies are
  fully ported, 6 `_store_*` bodies and 2 Store call points are `todo!()`
  until `mail.tools.discuss::Store` is ported (the task's contract)

## Ported
- discuss_discuss_channel_3.rs: the pure-extension `ModelDef`
  (`ModelMeta::extending(&["discuss.channel"])`) registering the 30 methods in
  Python file order with their decorators (`@api.model` on `_get_or_create_chat`,
  `_create_channel`, `_create_group`, `web_read_group`).
- discuss_discuss_channel_3/shared.rs: the `Value`-boundary plumbing (db ids of
  a value, recordset-of-a-value browse, rec-ids value, `id_or_false`,
  ids-value list, legacy domain value, the `Command.create` triple builder),
  the `tools.format_list` wrapper (same `Value::Null` env placeholder as the
  mail_message_link_preview unit), `substitute_member_links` (the plain-`str`
  `% {member_<id>: link}` substitution of execute_command_help/who) and
  `striptags` (the `Markup.striptags()` port: comment/tag strip, entity
  decode, whitespace collapse).
- discuss_discuss_channel_3/members.rs (:1586-1672, 1805-1870, 1907-2008):
  `_broadcast` (per-user `with_user` + `allowed_company_ids=[]` + `has_access`
  — the `Store(...)` broadcast inside is a todo), `_find_or_create_member_for_self`,
  `_find_or_create_persona_for_channel` (the `(partner, guest)` tuple as ids,
  the invitation_sent_dt reset, `_get_or_create_guest` + the `guest` context),
  `_get_or_create_chat` (partners search + user partner union, the >2 UserError,
  the member_indices/channel_type sudo search_fetch, the shared `now` with the
  1s-earlier last_interest_dt, self/other member data, the write-through-chain
  self member restore, the found-channel unarchive/command-assign/broadcast
  branch, the create with the UniqueViolation → `ConcurrencyError("chat created
  concurrently")` catch and the broadcast to `partners.user_ids`),
  `channel_join`, `_create_group` (the per-partner `owner` channel_role, the
  member commands, the broadcast) and `_create_sub_channel` (the message
  search, the New Thread / removed-message / striptags[:30] name fallback,
  the sub-channel create, `_add_members(users, partners=message.author_id,
  post_joined_message=False)` — the Store update is a todo — and the
  thread_creation notification post).
- discuss_discuss_channel_3/channels.rs (:1605-1613, 1787-1802, 1872-1936,
  2010-2072): `set_message_pin` (the read-only guard, the super seam, the pin
  notification with the markupsafe operand-escaping semantics),
  `action_view_recordings` (discuss.call.history search limit 2, the
  `_for_xml_id` action with the domain/res_id/view_mode/views mutation),
  `_allow_invite_by_email`, `_types_allowing_seen_infos`,
  `_types_allowing_unfollow`, `_member_based_naming_channel_types`,
  `_lazy_load_members_channel_types`, `channel_rename` (write + the escaped
  channel_rename notification post), `channel_change_description` (write),
  `_create_channel` (create + the optional res.groups lookup + group_public_id
  set + the "created this channel." post), `_get_last_messages` /
  `_get_last_needaction_messages` (the `model`/`res_id`/needaction domains with
  the `Domain::custom` `"%s = discuss_channel.id"` condition, `mail.message`
  `_search` through the chain taken back as a query token, the
  `LEFT JOIN LATERAL %s` SQL with the `subselect()` splice and the id tuple,
  `execute_query` rows unpacked like `for mid, in rows` with falsy ids
  skipped) and `_clean_empty_message` (super + the parent_id clear).
- discuss_discuss_channel_3/store.rs (:1674, 1677-1783, 1913-1915, 2074-2079):
  `_store_target` ported (the `(self, None)` pair as `[id-or-False, null]`, the
  mail_thread_5 convention) and the five Store-driven methods kept in shape
  with `todo!()` bodies (`_store_rtc_update_fields`, `_store_channel_fields`,
  `open_chat_window_action`, `_store_message_update_extra_fields`,
  `_store_open_chat_window_fields`).
- discuss_discuss_channel_3/commands.rs (:2085-2181): `execute_command_help`
  (the `#channel` / private-conversation / alone branches, the escaped
  format_list placeholder substitution with the verbatim member links, the
  `_execute_command_help_message_extra` seam through `recs.call`,
  `_bus_send_transient_message` on env.user), `_execute_command_help_message_extra`
  (the `<br>`/`<b>` Markup message), `execute_command_who` (the 30-member cut,
  the "more"/"you" tail) and `web_read_group` (the discuss_category_id
  "None"-group opening_info injection with the unfold default limit, the
  six positional parameters and the keyword-only ones forwarded to the super).
- Tests (10, all passing): extension meta/registration, the 30 method names
  and their `@api.model` decorators in Python order, the four channel-type
  helper tables, the help-extra HTML message, `_store_target` on empty and
  singleton recordsets, the empty-recordset short circuit of
  `_get_last_messages` / `_get_last_needaction_messages`, the
  `web_read_group` opening_info injection and pass-through (captured through a
  stub base in the chain over a null cursor), the `Command.create` triple
  shape, the member-link substitution and the `striptags` behaviour. The
  fixtures build `discuss.channel` / `discuss.channel.member` / `mail.message`
  / `mail.guest` / `res.users` classes with this unit's methods installed and
  run over `Environment::null_cursor`.

## Not ported (todo!() in code)
- `_broadcast` — the `Store(bus_channel=user).add(channel,
  "_store_channel_fields")` broadcast at discuss_channel.py:1593 (the loop,
  the env change and the access check are ported; only the Store call is the
  todo) — `mail.tools.discuss::Store` is not ported.
- `_create_sub_channel` — the `Store(bus_channel=self).add(message, ...)` pair
  at discuss_channel.py:1996 (everything before and after it is ported) —
  same reason.
- `open_chat_window_action` — the whole body is
  `Store().add(self, "_store_open_chat_window_fields").get_client_action()`
  (discuss_channel.py:1915) — same reason.
- `_store_rtc_update_fields` — `res.many(...)` on the Store field list
  (discuss_channel.py:1679-1681) — same reason.
- `_store_channel_fields` — the whole field-extractor body
  (discuss_channel.py:1687-1783) — same reason.
- `_store_message_update_extra_fields` — `res.one("parent_id",
  "_store_message_fields")` (discuss_channel.py:2075) — same reason.
- `_store_open_chat_window_fields` — `_store_channel_fields(res)` + the
  `open_chat_window` attr (discuss_channel.py:2078) — same reason.

## Dropped (no Rust equivalent needed)
- The `Markup` type — a pre-rendered body crosses to `message_post` as a
  string with `body_is_html=True` (the mail_thread_3 convention); the
  plain-`str` operands of the Python `Markup % (...)` are escaped explicitly
  at the call sites (`set_message_pin`, `channel_rename`, `_create_channel`,
  `_create_sub_channel`).
- `self.env._(...)` / `_(...)` translation calls — the English source strings
  (the port's translations are data), per the porting guide.
- The `from e` cause chain of `raise ConcurrencyError(...) from e`
  (_get_or_create_chat) — `OdooError::concurrency` carries no cause; the
  message is identical.

## Deviations from the Python behaviour
- Recordsets returned by this unit cross the `Value` boundary as ids where the
  Python returns them inside tuples/dicts: `_find_or_create_persona_for_channel`
  returns `[partner_ids, guest_ids]` (`False` for an empty recordset); every
  recordset argument (`users` of `_broadcast`/`_add_members`/`_create_group`,
  `message` of `_clean_empty_message`) travels as ids and is browsed back on
  the model the receiver knows.
- `sub_channel` create vals use `from_message_id=False` for an empty message
  where Python carries `message.id` (i.e. `None`); both are the NULL falsy
  value for the m2o.
- `striptags` decodes only the common named entities (`amp`, `lt`, `gt`,
  `quot`, `apos`, `nbsp`) and the numeric references — markupsafe uses the
  full `html.unescape` HTML5 table; unknown entities are left as written.
  The tag/comment strip and the whitespace collapse follow markupsafe's two
  regexes exactly.
- The `_get_last_messages` row unpacking raises an internal error on rows with
  more than one column (Python `for mid, in rows` would raise ValueError on
  unpacking).
- `set_message_pin` returns the super's result as a `Value` (`False`/`True`),
  like the Python `return result`.
- Explicit writes go through the method chain (`recs.call("write", ...)`: the
  self-member restore of `_get_or_create_chat`, `channel_rename`,
  `channel_change_description`), while Python's `rec.field = value`
  assignments use the cache `set` (`last_interest_dt` of `channel_join`, the
  invitation_sent_dt reset, the sub-channel `channel_member_ids` command
  assignment, `group_public_id` of `_create_channel`, `parent_id` of
  `_clean_empty_message`) — exactly the Python distinction between `write()`
  and `__setitem__`.
- `web_read_group`'s keyword-only parameters can also be bound positionally by
  `Params` (Python would TypeError); the six leading parameters and the
  keyword-only forwarding behave like the Python otherwise.

## Dependencies added
- none (the unit compiles with the crate's existing dependencies: `regex` for
  the striptags regexes, `chrono` for the timedelta arithmetic, `odoo-tools`,
  `log` unused so far).

## For the integrator
- The seven `todo!()` sites above need `mail.tools.discuss::Store` (unit of
  `mail/tools/discuss.py`): `_broadcast` and `_create_sub_channel` splice the
  Store calls into already-ported bodies; `_store_channel_fields` needs the
  full Store field-list API (`res.attr` / `res.one` / `res.many` with
  `mode`/`value`/`sort`/`predicate`/`sudo`/`only_data`, `res.from_method`,
  `res.extend`, `res.is_for_current_user`, `Store._build_result`,
  `bus_channel`/`bus_subchannel`) and the `is_channel` / `is_videocall` /
  `is_meeting` / `is_channel_or_group` module-level predicates of
  discuss_channel.py:48-82; `open_chat_window_action` needs
  `Store.get_client_action`.
- Dynamic-call targets this unit relies on at runtime (all already through
  `recs.call(...)` / typed searches, nothing to rewrite): `_add_members`,
  `_member_indices`, `_execute_command_help_message_extra` and
  `_get_last_messages` (seams into this same unit's registrations and the
  earlier discuss_channel units), `message_post`, `write`, `create`,
  `action_unarchive`, `_filter_empty` (mail.message unit), `_get_html_link_title` /
  `_get_member_html_link` (discuss.channel.member unit), `_get_guest_from_context`
  / `_get_or_create_guest` (mail.guest unit), `_bus_send_transient_message`
  (bus mixin), `has_access` (ORM), `search` / `search_fetch` / `_search`
  (ORM + the mail.message `_search` override), `_for_xml_id`
  (ir.actions.act_window, base), plus the comodels `res.partner`, `res.users`,
  `res.groups`, `discuss.channel.member`, `discuss.call.history`, `mail.message`,
  `mail.guest` — they only need the target units to exist.
- `format_list` (odoo_tools::i18n) is itself a `todo!()` upstream (CLDR list
  patterns, unit tools-a): `execute_command_help` / `execute_command_who`
  panic there until it lands; the surrounding bodies are complete.
- The `_store_target` pair convention is `[id-or-False, null]` — the same
  recordset-travels-as-id shape as `mail_thread_5::store::_store_target`
  (`[id-or-False, "thread"]` there), to keep when the Store lands.
