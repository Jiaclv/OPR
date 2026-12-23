# mail-mdl-discuss_discuss_channel_2
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/discuss_discuss_channel_2.rs`
  + `discuss_discuss_channel_2/` submodule directory)
- Source: addons/mail/models/discuss/discuss_channel.py L85-1579, methods part —
  the 72 methods of `discuss.channel` whose `def` lies between L96
  (`_generate_random_token`) and L1579 (the end of `_get_access_action`); the
  class head with meta and fields is unit mail-mdl-discuss_discuss_channel, and
  L1586-2181 belongs to mail-mdl-discuss_discuss_channel_3
- Status: complete — all 72 methods registered with ported bodies (the Store
  seams below stay `todo!()`)

## Ported
- discuss_discuss_channel_2.rs: the pure-extension `ModelDef`
  (`ModelMeta::extending(&["discuss.channel"])`) registering the 72 methods in
  Python file order with their decorators (`@api.model` on
  `_generate_random_token` / `_get_allowed_channel_member_create_params` /
  `_setup_builtin_channels`, `@api.model_create_multi` on `create`,
  `@api.ondelete(at_uninstall=False)` on `_unlink_channel`, `@api.readonly` on
  `get_invite_partner_domain`, the four `@api.constrains` and the compute
  `@api.depends` / `@api.depends_context('uid', 'guest')` metadata).
- discuss_discuss_channel_2/computes.rs (discuss_channel.py:96-512): the random
  token, the four constraint checks, `_compute_display_name` (member-name parts +
  the "N others" tail + `format_list`), `_compute_channel_name_member_ids` (the
  JOIN LATERAL SQL), `can_join` / `can_leave` / `is_editable`, the avatar computes
  (`_compute_avatar_128` → `_generate_avatar` with the group SVG replacement and
  the meeting day-of-month, `_compute_avatar_cache_key`,
  `_get_avatar_128_access_token` through
  `odoo_tools::misc::limited_field_access_token` + the `database.secret` fetch),
  `channel_partner_ids` compute/inverse/search, `_member_indices` (sorted
  `p{id},g{id}` string), `_compute_member_indices`, `is_member`
  compute/search, `self_member_id` compute (`_read_group` `id:max`) / search,
  `_compute_can_self_edit_readonly_channel`, `_compute_invited_member_ids`
  (`_read_group` `id:array_agg`), `_compute_meeting_dt` (grouped call histories),
  `_compute_member_count` / `_compute_message_count` (`_read_group` `__count`),
  `_compute_group_public_id`, `_compute_invitation_url`.
- discuss_discuss_channel_2/crud.rs (:518-845): `_get_allowed_channel_member_create_params`,
  `create` (the 4/6 and 0-command validation, the owner role attribution, the
  current-user membership injection, the `mail_create_bypass_create_check` /
  `mail_create_nolog` / `mail_create_nosubscribe` context propagation around the
  super call, `_subscribe_users_automatically`), `action_reset_invitation_uuid`,
  `_setup_builtin_channels` (the admin-language environment, the two builtin
  channels and the welcome message), `_unlink_channel` (`_bus_send`
  "discuss.channel/delete"), `write` (the nine guard blocks in Python order —
  channel type, read-only state, member combination, name/description/avatar,
  initial-message/parent, authorized group, active state with the owner/system
  check, default display mode — then the super call and the
  `_subscribe_users_automatically` for `group_ids`), `_sync_field_names`
  (Store seam), `_update_last_interest_dt` (the synchronous test/install branch,
  the `discuss.channel.last.interest.update` queue, the postcommit data key, the
  cron `_trigger` and the fresh-cursor superuser postcommit hook with the
  OperationalError-class swallow), `_sync_last_interest_dt`
  (`try_lock_for_update(allow_referencing=True)`, the pending max per channel,
  the guarded writes, the muted unlink), `_cron_sync_last_interest_dt`.
- discuss_discuss_channel_2/members.rs (:851-1139): `_subscribe_users_automatically`
  (the member rows then the Store seam), `_subscribe_users_automatically_get_members`
  (group users minus current partners, keyed by the string channel id),
  `action_unfollow` (the `_types_allowing_unfollow` seam, the
  `post_leave_message` sentinel unlink, the persona bus channels / Store seam,
  the `unpin_dt` fallback), `_add_members` (partner/guest/user normalization,
  the existing-member search, `new_message_separator`, the sudo create through
  the parent-channel access check, the joined-message post, the web-push payload
  build with the per-language titles, the rtc invitation), `_get_member_join_notification`,
  `_get_invite_urls_by_emails` (`hash_sign("mail.invite_email", ...)` with the
  `database.secret`), `get_invite_partner_domain` (the `_get_channel_invite_domain`
  seam), `invite_by_email` (email normalization, the `=ilike` member domain, the
  qweb-rendered invitations, the mail.mail batch + the delivery-error UserError,
  `_find_or_create_from_emails`, the guest backfill, the two `_add_members`
  calls, the resent-member `invitation_sent_dt` write).
- discuss_discuss_channel_2/rtc.rs (:1145-1239): `_get_today_bounds` (the
  env-timezone UTC day bounds), `_get_meeting_today_domain` /
  `_get_meeting_ongoing_domain` (legacy domain lists), `_get_call_notification_tag`,
  `_has_recording_feature` / `_has_transcription_feature` (False),
  `_get_recording_address`, `_rtc_cancel_invitations` (the member domain, the
  `rtc_inviting_session_id` reset, the Store seam, the web-push cancellation).
- discuss_discuss_channel_2/notify.rs (:1245-1440): `_notify_get_recipients`
  (the user-input filter with `mail.mt_important_notification`, the SQL recipient
  query through `SQL::format_named` + `CursorSqlExt`, the member domain with the
  notification-preference branches, the web_push recipients), `_notify_get_recipients_groups`
  (the non-customer groups get the always-false predicate, following the
  mail_thread_4 expression-string convention), `_get_notify_valid_parameters`
  (+ "silent"), `_notify_thread` (payload build, the Store seam),
  `_bus_send_attachment_ownership` (the author checks, the Store seam),
  `_notify_by_web_push_prepare_payload` (the options/data/action mutation and
  the per-channel-type titles), `_notify_thread_by_web_push` (the
  web_push-recipient filter around the super call), `_message_receive_bounce`
  (the MAX_BOUNCE_LIMIT unsubscription).
- discuss_discuss_channel_2/post.rs (:1442-1579): `_get_allowed_message_params`
  (+ special_mentions/parent_id), `_get_allowed_message_partner_ids` (the
  group-public intersection or the member search), `message_post` (the
  `_update_last_interest_dt` gate, the special_mentions expansion, the allowed
  partner ids, the `mail_post_autofollow*` context, the super call with the
  rebuilt kwargs), `_message_post_after_hook` (the seen-message bookkeeping, the
  sub-channel invitation with `wants_channel_notifications`), `_message_update_content`,
  `_check_can_update_message_content` (comment-only, no super),
  `_mail_get_operation_for_mail_message_operation` (the read-only channel guard),
  `_create_attachments_for_post` (the voice-metadata collection),
  `_message_subscribe` (always the followers-refused UserError),
  `_should_invite_members_to_join_call`, `_get_access_action`.
- discuss_discuss_channel_2/shared.rs: the Value-boundary plumbing (ids /
  rec_ids / ret_value / ret_records / records_of_value / value_of_records /
  current_persona — the `[[model, [ids]], ...]` wire shape of
  mail_message_link_preview.rs), local copies of the module predicates and
  `avatar_initials` / `GROUP_AVATAR`, the `POST_LEAVE_MESSAGE` and
  `BYPASS_CREATE_CHECK` sentinel strings, and `is_operational_error` (the
  psycopg2.OperationalError stand-in over `SqlErrorKind`).
- Tests (see discuss_discuss_channel_2/tests.rs): the extension meta, the 72
  method names with their decorators in Python order, the domain leaves of the
  meeting domains and of `_mail_get_operation_for_mail_message_operation`, the
  `_message_subscribe` refusal, the shared-helper shapes (ids round trip, leaf,
  sentinels, the operational-error classification) and the computes-module tests
  (`avatar_initials`, `member_indices_impl`, the search leaves of
  `_search_channel_partner_ids` / `_search_self_member_id` including the
  `in` → `any` rewrite and the NotImplemented answer).

## Not ported (todo!() in code)
- `_sync_field_names` — uses `bus.sync.mixin._sync_field_names` (unit
  mail-mdl-res_role) and `mail.tools.discuss::Store` (discuss_channel.py:724).
- `create` — the final `Store(bus_channel=self.env.user).add(channels,
  "_store_channel_fields")` (discuss_channel.py:581).
- `_subscribe_users_automatically` — the `_get_member_store_list` / Store loop
  (discuss_channel.py:861).
- `action_unfollow` — the no-member branch's `Store(bus_channel=...).add(...)`
  (discuss_channel.py:887).
- `_add_members` — the per-member `Store(bus_channel, ...).add(...)` loop
  (discuss_channel.py:949).
- `_rtc_cancel_invitations` — the `Store(bus_channel=self).add(self, ...)` of the
  invitation cancellation (discuss_channel.py:1220).
- `_notify_thread` — the `Store(self, ...).add(message, "_store_message_fields")`
  (+ the parent-channel `message_count` add) after `_bus_send_attachment_ownership`
  (discuss_channel.py:1385).
- `_bus_send_attachment_ownership` — the `Store(bus_channel=...).add(
  message.attachment_ids, "_store_ownership_fields")` (discuss_channel.py:1401).
- All nine Store seams need `mail.tools.discuss.Store`
  (`mail/tools/discuss.py`), which has no Rust port yet.

## Dropped (no Rust equivalent needed)
- `if typing.TYPE_CHECKING` imports / annotations — type-hint plumbing.
- `tools.mute_logger('odoo.models.unlink')` is ported through
  `odoo_tools::misc::mute_logger` (the guard is held across the two unlinks of
  `_sync_last_interest_dt` and the postcommit hook).

## Deviations from the Python behaviour
- Recordsets crossing a dynamic call travel as ids (`rec_ids_value`) or as
  `[model, [ids]]` (`value_of_records` — the conventions of the mail_message_2 /
  mail_message_link_preview ports); `_add_members`' `partners` / `guests` /
  `users` / `inviting_partner` keywords and `_get_last_messages`' result use the
  `[model, [ids]]` shape.
- The Python sentinels that cross the context (`POST_LEAVE_MESSAGE` =
  `object()` in discuss_channel_member.py, `discuss.channel.member.
  _bypass_create_check` = a per-class dict compared by identity) travel as the
  marker strings `__post_leave_message__` / `__bypass_create_check__`
  (`shared.rs`); the discuss.channel.member unit must compare against the same
  markers.
- `list(set(partner_ids + [user.partner_id.id]))` in `create` keeps the
  first-seen order instead of Python's arbitrary set order.
- The ordered `last_interest_dt` postcommit set is an `Array` of ids in
  `cr.postcommit.data` (dedup on append) instead of an `OrderedSet` object.
- `_subscribe_users_automatically_get_members` returns its dict with the string
  form of the channel ids as keys (`Object` keys are strings).
- `_search_is_member` / `_search_self_member_id` returning `NotImplemented`
  return `Ret::None` (the convention of the ported account/mail units).
- `_notify_get_recipients_groups` carries the group predicates as their Python
  source expressions (the mail_thread_4 convention); the neutralized groups get
  the expression `"False"`.
- `invite_by_email`: the `MailDeliveryException` special case
  (`isinstance(mde.args[1], ConnectionRefusedError)`) is not recognizable on the
  port's `OdooError`, so every send failure raises the generic
  "There was an error when trying to deliver your Email..." UserError.
- In `_add_members` the joined-message post runs before the per-member Store
  build (Python builds the Store first) so that the joined-notification code
  stays visible next to its Store seam; the panic point of the Store todo is the
  same for every created member.
- `_notify_thread` calls `_bus_send_attachment_ownership` before the Store todo
  (Python runs it after the store adds) for the same reason.
- `Grouping` / `_read_group` results are read positionally
  (`[groupby_value, aggregate...]` rows) from the dynamic `_read_group` calls.
- `_compute_display_name` calls `odoo_tools::i18n::format_list`, which now runs
  Babel's list patterns over the CLDR data of `i18n::cldr` (the port of
  `odoo.tools.format_list`); the caller passes the environment as `Value::Null`
  because the ported helper takes the language from the `lang_code` argument
  (the Python one reads it from `env`).
- The env `_()` calls become plain English strings (the port's translations are
  data); `Markup(...)` strings are carried as plain HTML text.
- `email_normalize` maps to `odoo_tools::mail::email_normalize(text, false)`
  (the non-strict Python default).

## Dependencies added
- `rand` and `sha2` (both `{ workspace = true }`, added to the crate on
  2026-12-23): `_generate_random_token` draws its token with `secrets.choice`
  semantics (discuss_channel.py:100) and the avatar cache key / avatar colour
  seed take the `hashlib.sha512` hexdigests (discuss_channel.py:324, 354);
  the rest compiles with the crate's existing dependencies (odoo, odoo-tools,
  odoo-orm, odoo-http, serde_json, chrono, regex, log, mail-parser, base64).

## For the integrator
- ~~**Missing crate dependencies**: `rand` and `sha2` … replace the three
  `todo!()` bodies~~ — done (2026-12-23): the three bodies of `computes.rs`
  are ported on the crate's `rand` / `sha2`.
- **Sentinel contract with the discuss.channel.member unit**: `post_leave_message`
  must be checked against the marker string `__post_leave_message__`
  (`POST_LEAVE_MESSAGE`, shared.rs) in the member `unlink`, and
  `mail_create_bypass_create_check` against `__bypass_create_check__`
  (`BYPASS_CREATE_CHECK`) in the member `create` (discuss_channel_member.py:19
  and :293 compare Python objects by identity).
- `recs.call` seams that need other units/models at runtime:
  `_member_based_naming_channel_types`, `_types_allowing_unfollow`,
  `_allow_invite_by_email`, `_get_last_messages` (discuss_channel.py:1887/1882/
  1872/2010 — unit mail-mdl-discuss_discuss_channel_3), `_generate_random_token`
  is registered by this unit itself (but todo), `_bus_send` / `_bus_channels`
  (bus.listener.mixin port), `_trigger` (ir.cron), `ir.cron.trigger.unlink`,
  `discuss.channel.last.interest.update.create` / `search_fetch` /
  `search_count` / `unlink` (unit mail-mdl-discuss_discuss_channel_last_interest_update),
  `discuss.channel.member.*` (`_read_group`, `create`, `search`, `search_fetch`,
  `unlink`, `_rtc_invite_members`, `_get_member_html_link`, `channel_ids`,
  `channel_role`, `rtc_session_ids` — the member units), `res.users._is_admin` /
  `_is_public` / `_is_internal` / `has_group` / `_get_current_persona` /
  `partner_id` (the res.users / res_role units), `res.partner.*` reads and
  `_get_channel_invite_domain` / `_find_or_create_from_emails` /
  `all_group_ids` (base-res-partner units), `mail.guest` reads/creates,
  `res.groups.all_user_ids`, `ir.model.data._xmlid_to_res_id`,
  `ir.config_parameter.get_param` / `get_base_url`, `ir.qweb._render`,
  `mail.mail.create().send(raise_exception=True)`, `mail.message._read_group` /
  `flush_model`, `ir.attachment._set_voice_metadata`,
  `res.users.settings.channel_notifications`, `mail.push.device` reads,
  `_web_push_get_partners_parameters` / `_web_push_send_notification`
  (the mail_thread web_push port), `message_post` / `_set_last_seen_message` /
  `_set_new_message_separator` / `_set_voice_metadata` /
  `_get_channel_invite_domain` seams. All already go through
  `recs.model(..).call(..)` — nothing to rewrite, they only need the target
  units to exist.
- Same-file override seams are invoked through `recs.call(...)` so concrete-model
  overrides dispatch (`_subscribe_users_automatically`,
  `_subscribe_users_automatically_get_members` is a data seam called dynamically,
  `_get_member_join_notification`, `_get_invite_urls_by_emails`,
  `_update_last_interest_dt`, `_sync_last_interest_dt`,
  `_types_allowing_unfollow`, `_get_last_messages`, `_add_members`); the private
  helpers (`member_indices_impl`, `member_domain_condition_leaves`,
  `database_secret`, the `shared.rs` plumbing) are called directly.
- `shared.rs` helpers, `computes::database_secret`, `computes::member_indices_impl`
  and the `POST_LEAVE_MESSAGE` / `BYPASS_CREATE_CHECK` constants are
  `pub(super)`/`pub(crate)`-shaped for reuse by mail-mdl-discuss_discuss_channel_3
  once the units merge into one crate (`discuss_channel_3` will need the same
  sentinel constants and the `_get_invite_urls_by_emails` helper).
- The store seams keep a single `todo!` string per call site naming
  `mail.tools.discuss::Store`; when `mail/tools/discuss.py` is ported, replace
  them with the Store calls listed in the code comments above each seam.
