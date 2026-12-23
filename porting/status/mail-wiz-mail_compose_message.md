# mail-wiz-mail_compose_message
- Crate: odoo_addon_mail (`crates/addons/mail/src/wizard/mail_compose_message.rs` + `mail_compose_message/` submodule directory)
- Source: addons/mail/wizard/mail_compose_message.py L1-1477 — the module-level `_reopen` helper, the class head of `MailComposeMessage`
  (`mail.compose.message`: meta, `_batch_size`, all 45 fields) and the 58 methods whose `def` lies between L50 (`default_get`) and
  L1477 (`_prepare_mail_values_rendered`). The methods of L1479-1756 are unit mail-wiz-mail_compose_message_2.
- Status: complete — every symbol of the line range registered, no `todo!()` left in this unit
  (verified with `u.cmd mail-wiz-mail_compose_message check` / `test`: zero errors, zero warnings, 11 tests green)

## Ported
- mail_compose_message.rs: the `ModelDef` (`ModelMeta::new("mail.compose.message")` kept with
  `_inherit = ['mail.composer.mixin']`, `.transient()`, `.log_access(true)`, `BATCH_SIZE = 50` as an associated
  constant for `_batch_size`), the 45 fields in Python order (redefinitions of the `mail.composer.mixin` fields
  `subject`/`body` included) and the 58 methods registered with their decorators (`@api.model` on `default_get`,
  `@api.constrains('res_ids')` / `('res_domain')`, the full `@api.depends` lists, `@api.autovacuum` on
  `_gc_lost_attachments`, `.private()` kept on the `_compute_field_value` override, `inverse='_inverse_reply_to_mode'`
  on the `reply_to_mode` field).
- mail_compose_message/shared.rs: `_reopen` (the reopen action dict), the `Value`-boundary plumbing (ids of a
  value, rec-ids value, `id_or_false`, `ret_value`/`ret_object`/`ret_records`/`into_value`, `res_id_key`,
  `has_method`, `domain_value`, the `mail.thread.subject.suggested` / `mail.thread` ancestry probes), and the
  local ports of the two `mail.tools` helpers the wizard uses (`parse_res_ids`, `extract_attachment_ids_from_html`,
  see Deviations).
- mail_compose_message/computes.rs (mail_compose_message.py:50-759): `default_get` (subtype-xmlid context,
  the deprecated `default_res_id` ValueError, the signature-only body reset through the mixin super call, the
  `create_uid` fallback, the ask-filter), `_check_res_ids` / `_check_res_domain`, the content computes
  (`_compute_subject` with the suggested-subject / `_message_compute_subject` / display_name branches,
  `_compute_subject_placeholder`, `_compute_body`, `_compute_attachment_ids` with the on-the-fly attachment
  creation, `_compute_attachment_links` with the size estimation through
  `mail.mail._estimate_email_size` / `ir.mail_server._get_max_email_size` / the qweb links template and
  `human_size`), `_compute_email_add_signature`, `_compute_email_layout_xmlid`, `_compute_authorship` (the
  template/current-user fallbacks and `mail.thread._message_compute_author`), `_compute_composition_batch`,
  `_compute_model`, `_compute_model_is_thread` (`ir.model._get.is_mail_thread`), `_compute_res_ids` (the parent
  res_id repr, the `active_ids` ≤ 500 rule, the `[active_id]` fallback — the Python list-repr strings),
  `_compute_record_environment` (`_mail_get_companies` / `_mail_get_alias_domains`), `_compute_subtype_id`,
  `_compute_subtype_is_log`, the reply-to computes + inverse, `_compute_partner_cc_allowed`,
  `_compute_recipient_partners`, `_compute_partner_ids_all_have_email`, `_compute_notified_bcc_contains_share`
  (`mail.followers._get_recipient_data`), `_compute_auto_delete`, `_compute_auto_delete_keep_log`,
  `_compute_force_send` (`mail.mail.force.send.limit`), `_compute_mail_server_id`, `_compute_notify_author`,
  `_compute_notify_author_mention`, `_compute_notify_skip_followers`, `_compute_scheduled_date`, and the mixin
  overrides `_compute_lang`, `_compute_render_model`, `_compute_can_edit_body` (super call on the mass-mail
  complement), `_compute_field_value` (the `compute_sudo` branch with `prefetch_fields=False`).
- mail_compose_message/actions.rs (:765-1043): `_gc_lost_attachments` (`fields.Datetime.subtract(now, days=1)`
  through `fields_temporal`), `action_schedule_message`, `_prepare_schedule_message_post_values` (the pop
  sequence and the `json.dumps` of the remaining values), `_action_schedule_message` (monocomment guard, the
  scheduled-date UserError, the `mail.scheduled.message` create), `action_update_message`
  (`_message_update_content` with the full-composer marker body), `action_send_mail`, `_action_send_mail` (the
  `(mails_su, messages)` pair returned as the pair of id lists), `_get_body_with_full_composer_marker`,
  `_action_send_mail_comment` (message_notify vs message_post, the batch author-skip context, the
  no-recipient UserError), `_action_send_mail_mass_mail` (`mail.batch_size`, `split_every`, the
  `mail.notification` create through `_generate_mail_notification_values`, `_message_mail_after_hook`, the
  force-send filter on `mail.mail.scheduled_date <= utcnow`, `ir.cron._commit_progress`, `env.invalidate_all`),
  `_generate_mail_notification_values`, `open_template_creation_wizard` (`env.ref` of the template-save view),
  `create_mail_template` (the `html_remove_xpath` cleaning, the attachment ownership fix) and
  `cancel_save_template`.
- mail_compose_message/values.rs (:1049-1477): `_invalid_email_state`, `_prepare_mail_values` (the static +
  additional merge and the `mail.message._get_message_id` / references pass), `_manage_mail_values`
  (override point), `_prepare_mail_values_static` (the mail vs message field split),
  `_prepare_mail_values_dynamic` (`_mail_get_companies`/`_mail_get_alias_domains`, the `_render_lang` /
  `_render_field` renders, the template generation merge, the default recipients, the reply-to batch vs
  rendered, the per-record attachment copy / `_process_attachments_for_post` / headers repr /
  recipient link commands / layout rendering through `_notify_get_classified_recipients_iterator` +
  `_notify_by_email_render_layout`) and `_prepare_mail_values_rendered` (the template-attachment duplication
  with the `Command.set` write).
- Tests (11, all passing): meta/fields/methods structural checks (names, decorators, types, domains, the
  selection lists, the m2m relation, `sanitize_style`, the inverse), the local `parse_res_ids` /
  `extract_attachment_ids_from_html` ports, `default_get` filtering + `create_uid` (over a null-cursor fixture
  with the base method chains installed), `_compute_composition_batch` (res_domain / res_ids branches),
  the `reply_to_mode` compute + inverse round trip, `_get_body_with_full_composer_marker` (the three
  branches), `_invalid_email_state`, `_manage_mail_values` passthrough.

## Not ported (todo!() in code)
- none.

## Dropped (no Rust equivalent needed)
- `if typing.TYPE_CHECKING` imports and annotations — type-hint plumbing.
- The module imports of L1-16 (`ast`, `json`, `markupsafe.Markup`, `odoo.tools.*`,
  `odoo.addons.mail.tools.*`) — owned by the units of the tools they name; the port calls the
  `odoo_tools::…` / local equivalents.
- `fields.Html(render_engine='qweb')` on `body` — the parameter has no `FieldDef` counterpart (the same skip
  as the ported `mail.composer.mixin` unit); `render_options={'post_process': True}` and `sanitize_style=True`
  are kept through `.html_option(..)`.

## Deviations from the Python behaviour
- **Local ports of `mail.tools.parser.parse_res_ids` and
  `mail.tools.attachment.extract_attachment_ids_from_html`** (shared.rs): the `mail/tools/*.py` files have no
  unit yet (not in `porting/plans/mail-models.json`), and `_evaluate_res_ids` / `_compute_res_ids` /
  `_compute_attachment_links` block on them. Both are faithful, clearly headed ports (`ast.literal_eval` →
  `odoo_tools::safe_eval::const_eval`, the `is_list_of(int)` ValidationError, the attachment regex); the
  `mail_mail` unit left its call site of the attachment helper as a `todo!()`, this unit ports the helpers
  instead — the integrator should move them to a shared mail-tools module and repoint both units.
- `mail_values_all` (`{res_id: values}`) and the `_generate_template_for_composer` results travel as `Object`s
  keyed by the decimal string of the res_ids (a JSON object cannot carry int keys) — the mail_template unit
  convention; the templates the mass-mail loop creates consume `prepared_mail_values_filtered.values()`.
- Recordsets Python assigns to x2many fields (`composer.attachment_ids = template.attachment_ids`,
  the parent `partner_ids`) cross the `Value` boundary as id lists; `record._mail_get_companies(...)`
  / `_mail_get_alias_domains(...)` / `mail.followers._get_recipient_data(...)` return
  `{res_id: record_id}` dicts over the boundary (the id of the company / alias domain / recipient data keyed
  by the res_id string).
- `_action_send_mail` returns `(result_mails_su, result_messages)` as `[mail_ids, message_ids]`
  (a tuple of recordsets cannot cross the `Value` boundary); `action_send_mail` and the RPC layer ignore it.
- `self.attachment_ids.copy({...})` in `_prepare_mail_values_dynamic` copies the whole recordset in one call
  (the ported `Records::copy` iterates internally), same as Python.
- The Python list-repr strings of `_compute_res_ids` (`f"{[parent.res_id]}"`,
  `f"{context['active_ids']}"`) are rebuilt with the `Value::to_string` of the items — `False` renders as
  `[False]`, ints as `[1, 2]`, like Python.
- `emails` set of `_generate_mail_notification_values` keeps insertion order instead of the arbitrary Python
  set order; the `sent_emails_mapping` of `_process_mail_values_state` (unit 2) likewise. Not observable in
  the created records (the loops only append).
- `_invalid_email_state` / `_get_*_emails` / `_get_blacklist_record_ids` / `_get_recipients_data` /
  `_evaluate_res_ids` / `_evaluate_res_domain` / `_set_value_from_template` /
  `_generate_template_for_composer` / `_process_mail_values_state` / `_prepare_mail_values` /
  `_manage_mail_values` / `_action_send_mail_*` / `_prepare_schedule_message_post_values` are override seams:
  they are invoked through `recs.call(...)`, so the concrete-model overrides (mass_mailing, ...) dispatch;
  private helpers (`reopen`, the shared conversions) are called directly.
- `isinstance(record, self.env.registry['mail.thread.subject.suggested'])` (:256) probes the membership of
  `_message_get_suggested_subject` in the record's method chain;
  `isinstance(record, self.pool['mail.thread'])` (:1398) probes `_message_auto_subscribe` (the
  mail_thread_2 convention — the registry has no ancestry test yet).
- `_compute_attachment_links` reads `human_size(max_email_size_bytes)` as `Option<String>` and renders the
  empty string for the `None` case (the tool returns `None` for size 0).
- `attachment_links_info` / `attachment_links` on the multi-recordset branch set `False` on all records in one
  `set` call (Python assigns on the multi recordset the same way).

## Dependencies added
- none (the unit compiles with the crate's existing dependencies: `regex` for the attachment-link helper,
  `odoo-tools` for the rest).

## For the integrator
- **Move the two local mail-tools ports** (`shared::parse_res_ids`,
  `shared::extract_attachment_ids_from_html`) into the shared mail tools module once a unit owns
  `mail/tools/parser.py` / `mail/tools/attachment.py`, and repoint `mail_mail/outgoing.rs:428`'s
  `todo!("... extract_attachment_ids_from_html ...")` at it. Both files carry the INTEGRATION note in place.
- `recs.call` seams that need the other units/models at runtime: `_evaluate_res_ids`, `_evaluate_res_domain`,
  `_set_value_from_template`, `_generate_template_for_composer`, `_process_mail_values_state`
  (unit mail-wiz-mail_compose_message_2), `default_get` of the mixins (mail.composer.mixin port,
  unit mail-mdl-mail_alias_domain), `_render_lang` / `_render_field` / `_compute_render_model` super calls
  (mail.render.mixin, unit mail-mdl-mail_render_mixin), `_message_compute_author` /
  `_message_compute_subject` / `_message_get_suggested_subject` / `_message_update_content` /
  `_process_attachments_for_post` / `_notify_get_classified_recipients_iterator` /
  `_notify_by_email_render_layout` / `_message_mail_after_hook` (mail.thread units), `_mail_get_companies` /
  `_mail_get_alias_domains` / `_notify_get_reply_to_batch` / `_message_get_default_recipients` /
  `_get_recipient_data` (models/mail_followers units), `_estimate_email_size` / `send` /
  `_get_notification_values` (mail.mail), `_get_message_id` (mail.message), `_generate_template` (mail.template),
  `_get_max_email_size` (ir.mail_server), `_get` / `_get_id` (ir.model), `_xmlid_to_res_id` (ir.model.data),
  `get_int` (ir.config_parameter), `_commit_progress` (ir.cron), `_render` (ir.qweb), `create`/`write`/`search`
  on ir.attachment / mail.mail / mail.notification / mail.scheduled.message / mail.template / mail.message /
  res.partner. All already go through `recs.model(..).call(..)` — nothing to rewrite, they only need the
  target units to exist.
- `reopen` and the shared conversions are `pub(super)`-shaped for reuse by mail_compose_message_2 once the
  units merge into one crate (unit 2 carries its own copy today — deduplicate at integration).
