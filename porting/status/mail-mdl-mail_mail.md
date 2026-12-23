# mail-mdl-mail_mail
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/mail_mail.rs` + `mail_mail/`)
- Source: addons/mail/models/mail_mail.py (all, 1093 lines)
- Status: complete

## Ported
- `mail_mail.rs`: `_UNFOLLOW_REGEX` (`UNFOLLOW_REGEX`, `LazyLock<Regex>`, `(?s)` for
  `re.DOTALL`), `_logger` (`LOGGER_NAME`), the `MailMail` (`mail.mail`) `ModelDef`
  (`ModelMeta::new("mail.mail").description("Outgoing Mail")
  .inherits(&[("mail.message", "mail_message_id")]).order("id desc").rec_name("subject")`)
  with the 20 fields of mail_mail.py:53-109 in file order (including
  `mail_message_id` bypass_search_access, `message_type` related+default with the
  transcribed `message_type` selection of mail_message.py, `recipient_cc_ids`
  relation `mail_mail_res_partner_cc_rel`, `state`/`failure_type` selections,
  `fetchmail_server_id` `index='btree_not_null'`), the 34 methods in file order,
  the dynamic-call helpers (ids/recordset over the `Value` boundary), the local
  transcription of the `ir.mail_server` assertion constants
  (`ir_mail_server_constants`) and `mail_delivery_exception`. Tests: 11
  (meta/inherits/order/rec_name, field order + parameters + selection tables,
  method order + decorator flags, defs(), the unfollow regex, the
  scheduled-date parsing shapes, the email-size formula, the mention-link
  transform, `_search_body_content`, the notification-status mapping table).
- `mail_mail/computes.rs`: `_access_domain` (mail.message gate +
  `cx.call_super`), `default_get` (the `default_type`/`default_state` context
  guards against the field selections), `_post_model_setup__` (todo!, see
  below), `_check_mail_server_id` (constrains), `_compute_body_content`,
  `_compute_mail_message_id_int`, `_compute_restricted_attachments`,
  `_inverse_unrestricted_attachment_ids` (`filtered_access('read')`,
  difference/union, `(6, 0, ids)` write), `_search_body_content`,
  `create` (is_notification default, scheduled-date parsing, attachment
  read-access check), `write`, `unlink` (cascade of non-notification parent
  messages in sudo), `_gc_canceled_mail_mail` (@api.autovacuum, ICP months
  limit, relativedelta deadline, `order="id asc", limit=10000`).
- `mail_mail/queue.rs`: `action_retry`, `action_open_document`, `mark_outgoing`,
  `cancel`, `process_email_queue` (@api.model: the prefix-form domain with the
  context `filters` extension, the `mail.mail.queue.batch.size` ICP, the
  `ids_done`/cron `_commit_progress` post-send callback carried by the internal
  `send_impl`), `_postprocess_sent_message` (notification
  sent/exception split, `filtered_access`-shaped pid/email matching,
  `_notify_message_notification_update`, the auto_delete sweep),
  `_parse_scheduled_datetime` (+ the parse body), `send_after_commit` (the
  `cr.postcommit` hook rebuilding a superuser environment on a fresh
  `Registry` cursor), `action_send_and_close`, `_get_notification_values`,
  `_get_notification_status` (+ the `notification_status_of` table).
- `mail_mail/outgoing.rs`: `_estimate_email_size` (@api.model),
  `_filter_mail_mail_servers` (creators / ICP / owner filters; ids in, ids out),
  `_prepare_outgoing_body` (`is_html_empty`, mention transform,
  `mail.render.mixin._replace_local_links`), `_transform_mention_links_for_email`
  (the lxml xpath `//a[hasclass(...)]` as the `odoo_tools::mail::Dom`
  class walk + attribute rewrite + `dom_serialize`), `_personalize_outgoing_body`
  (the unfollow-link rewrite or the regex strip; `doc_to_followers` keyed by
  `"{model},{res_id}"` per the mail_followers unit's convention),
  `_prepare_outgoing_list` (headers literal_eval + Return-Path default, the
  email_to/email_cc/partner email_list construction with `formataddr`, the
  URL-only and oversized-attachment link conversion through
  `ir.qweb._render('mail.mail_attachment_links')`, the sorted
  `(name, raw, mimetype)` attachments, the per-recipient personalization).
- `mail_mail/send.rs`: `_split_by_mail_configuration` (the generator as
  `Vec<SendingBatch>`; per-mail `_filter_mail_mail_servers`, alias-domain
  context keys, `_find_mail_server` ids/`smtp_from` pair convention,
  `split_every` by the `mail.session.batch.size` ICP),
  `_split_by_delayed_batch` (personal-server throttle: owner_limit_time/count
  bookkeeping, per-mail copy with `(4, rid)`/`(6, 0, ids)` recipient split,
  scheduled-date bumping, the `mail.ir_cron_mail_scheduler_action._trigger`),
  `send` + `send_impl` (batch loop, `_connect__` call, the
  MailDeliveryException wrap, the per-batch `_send` dispatch),
  `_send` + `send_one_mail` + `handle_send_error` (the full per-mail loop:
  no_recipients probe, the exception-state pre-write, the notification flush,
  `_prepare_outgoing_list`, the per-recipient `_build_email__` (raw RFC 2822
  bytes over the `Value` boundary) + `send_email`, the NO_VALID_RECIPIENT
  assertion path, the sent write + message-id sync, the anonymized logging,
  the generic failure mapping and the optional re-raise).

## Not ported (todo!() in code)
- `_post_model_setup__` — mutates the composed class fields
  (`field.compute_sudo = True` for every inherited field); the registry hook
  and mutable `ModelClass` fields do not exist yet (mail_mail.py:111, unit
  orm-registry).
- the `extract_attachment_ids_from_html` call of `_prepare_outgoing_list` —
  the `mail/tools/attachment.py` helper belongs to a mail tools unit
  (mail_mail.py:534).

## Dropped (no Rust equivalent needed)
- `import ast/json/psycopg2/re/smttplib` and the `MailDeliveryException`
  import — stdlib/exception plumbing; the port maps `MailDeliveryException`
  onto `OdooError::internal` through `mail_delivery_exception` (as the base
  unit does).
- `modules.module.current_test` reads — the test-harness global has no port
  (unit modules-loading); the port reads `false` (the production shape) in
  `send`/`_send`/`send_after_commit` and `process_email_queue` treats
  `auto_commit` as allowed. See Deviations.

## Deviations from the Python behaviour
- The SMTP session of `send`/`_send` cannot cross the `Value` boundary: the
  port calls `_connect__` (which the base unit makes return `None`) and lets
  `send_email` open its own session when none is given; the `finally`
  `smtp_session.quit()` has nothing to close. A pre-established session
  argument is rejected by the registered `send`/`_send` methods; the internal
  `send_impl` carries the callback instead.
- `post_send_callback` travels only through the internal `send_impl`
  (a `Value` cannot carry a callable); the registered `send`/`_send` raise a
  `TypeError`-like internal error when it is passed over the wire.
- `modules.module.current_test` reads as `false` (no port yet, unit
  modules-loading): `send_after_commit` always defers to the post-commit hook
  and `process_email_queue` always allows the auto-commit. The integrator
  replaces the `current_test()` helper of `send.rs` with
  `odoo_modules::module::current_test()`.
- `_filter_mail_mail_servers` exchanges the mail servers as ids over the
  dynamic-call boundary and returns ids (a recordset cannot travel in a
  `Value`); mass_mailing's override must follow the same convention.
- `_split_by_mail_configuration` returns a `Vec<SendingBatch>` instead of a
  generator (batches are bounded by the ICP batch size; the registered method
  serializes each batch as `[mail_server_id, alias_domain_id, smtp_from,
  batch_ids]`).
- `handle_send_error`/the NO_VALID_RECIPIENT branch match the
  `ir.mail_server` assertion codes inside the error text (Python inspects
  `e.args`); a `smtplib.SMTPServerDisconnected` cannot be distinguished from a
  generic internal error (only `OdooError::Sql` is re-raised as the Python
  psycopg2 path does).
- `_personalize_outgoing_body` keeps the `getattr(..., '_partner_unfollow_enabled',
  False)` default `False` (class attributes have no dynamic slot in the port;
  only website_slides sets the flag — integrator hook).
- `doc_to_followers` is keyed by `"{model},{res_id}"` (the
  `_get_mail_doc_to_followers` convention of the mail_followers unit; Python
  keys by `(model, res_id)` tuples).
- `headers` literal_eval returning a non-dict logs the evaluation warning and
  keeps `{}` instead of assigning the non-dict (Python would later crash in
  `setdefault`; the malformed case never happens in practice).
- `_estimate_email_size` serializes the headers with `serde_json`
  (`{"a":1}`, no `", "` separator): the size estimate differs from CPython's
  `json.dumps` by the separators (documented by a test).
- `_parse_scheduled_datetime` accepts the server formats, the ISO 8601 shapes
  and RFC 3339 offsets (the lenient dateutil grammar is not ported); other
  strings parse as `False`, like the Python `except` branch.
- `message_type` transcribes the selection of `mail.message.message_type`
  (mail_message.py:228-238) because the registry does not copy the target
  field's selection yet (same convention as account's `outstanding_account_type`);
  `inherited=True` is left to the registry's `_add_inherited_fields`.
- `_check_inherits_access = False` is kept as the associated constant
  `MailMail::CHECK_INHERITS_ACCESS` (no `ModelMeta` slot yet).
- logging through the `log` crate with the Python logger name as target.

## Dependencies added
- none (`log` and `regex` are already in the crate's dependency table).

## For the integrator
- Replace the two `todo!()`s above: the `_post_model_setup__` registry hook
  (orm-registry) and the `extract_attachment_ids_from_html` helper (a future
  mail tools unit); then wire `_prepare_outgoing_list`'s attachment filtering
  (`attachments_su -= ir.attachment.browse(ids)`).
- Replace the `current_test()` helper in `mail_mail/send.rs` with
  `odoo_modules::module::current_test()` once the test-harness global exists
  (unit modules-loading), and thread it into `process_email_queue`
  (queue.rs) and `send_after_commit` (queue.rs).
- `ir_mail_server_constants` (`mail_mail.rs`) transcribes the base unit's
  assertion constants — switch to
  `odoo_addon_base::models::ir_mail_server::IrMailServer` and reuse its
  `mail_delivery_exception` once the crates merge.
- The send-path conventions the overrides must honor: `_filter_mail_mail_servers`
  (ids in/out), `_find_mail_server` (returns `[ids, smtp_from]`),
  `_get_mail_doc_to_followers` (dict keyed `"{model},{doc_id}"`),
  `_build_email__`/`send_email` (raw RFC 2822 bytes), `post_send_callback`
  (internal only).
- `_check_inherits_access`/`_partner_unfollow_enabled` have no `ModelMeta`
  slot yet (consider adding them to `ModelMeta`/`ModelClass`).
- The committed `mail.tools.discuss.Store` is not ported; nothing in this
  file needs it.
