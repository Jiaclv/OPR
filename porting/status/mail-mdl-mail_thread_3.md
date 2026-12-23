# mail-mdl-mail_thread_3
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/mail_thread_3.rs` + `mail_thread_3/` submodule directory)
- Source: addons/mail/models/mail_thread.py L1578-3041, methods part — the 28
  methods of `mail.thread` whose `def` lies between L1578 (`message_new`) and
  L3041 (the end of `_message_log`); the class head is unit mail-mdl-mail_thread,
  L76-1576 is unit mail-mdl-mail_thread_2, the rest of the file goes to
  mail_thread_4 / mail_thread_5
- Status: partial — every one of the 28 methods is registered with a ported
  body; the single `todo!()` seam is the `res.partner._find_or_create_from_emails`
  call of `_partner_find_from_emails` (Python passes it callables)

## Ported
- mail_thread_3.rs: the pure-extension `ModelDef` (`ModelMeta::extending(&["mail.thread"])`)
  registering the 28 methods in Python file order with their decorators
  (`@api.model` on `message_new`, `message_parse`, `_mail_find_partner_from_emails`).
- mail_thread_3/shared.rs: the `Value`-boundary plumbing (db ids of a value,
  rec-ids value, `ret_value`, falsy-id key, `has_method`,
  `extends_mail_thread`), the raw-email helpers (`message_bytes_of` with the
  Python "Message should be a valid EmailMessage instance" error, `parse_message`
  through `mail_parser::MessageParser`, `part_content_type` / `part_filename` /
  `part_charset` / `has_content_type_header`, `walk_parts` = `message.walk()`),
  the local `BAD_CONTENT_TYPES` copy and the insertion-order recipient-set
  computation of message_parse (`recipient_sets`).
- mail_thread_3/parse.rs (:1578-2079): `message_new` (fields_get + rec_name +
  primary email + create), `message_update`, `_message_receive_bounce` /
  `_message_reset_bounce` (the documented no-op overrides),
  `_message_parse_extract_payload_postprocess` (the odoo_tools Dom walk:
  `o_mail_notification` node removal, `cid:` → `data-filename`, `etree.tostring`
  XML serialization), `_message_parse_extract_payload` (the full MIME walk:
  save_original attachment, text/* root shortcut, the alternative/mixed/html
  state machine, content-type fixes as `application/octet-stream` /
  `application/pdf` warnings, inline-cid / explicit / fallback attachment
  classification), `_message_parse_extract_bounce` (`_detect_is_bounce` guard,
  the message/rfc822 / text/rfc822-headers / multipart/report payload bytes,
  the message/delivery-status block parsing with `Final-Recipient` and the
  partner search, the notification-based partner fallback),
  `message_parse` (message-id synthesis, Subject/From, the five recipient
  headers through `recipient_sets`, alias filtering through
  `mail.alias.domain._find_aliases`, References/In-Reply-To, the Date header
  with the now() fallback, the three `update` steps through the registered
  seams), `_message_parse_extract_from_parent`, `_message_parse_post_process`
  (author + recipients/cc finding through
  `_partner_find_from_emails_single` on the route/thread/alias link document),
  `_get_bounced_message_data` (Message-Id +
  X-Microsoft-Original-Message-ID references, the ordered search, the
  in_reply_to/references extension and the parent_id browse) and
  `_get_parent_message` (In-Reply-To then the last 32 references).
- mail_thread_3/partners.rs (:2081-2278): `_partner_find_from_emails_single`
  (the `{self: emails}` dict with the `"False"` key for the empty-recordset
  tool usage), `_partner_find_from_emails` (the full classification:
  res_ids keys, `_mail_get_companies`, `_get_customer_information`,
  additional_values merge, per-email company mapping, followers, ban list
  merged with `_find_aliases`, per-email additional values — up to the
  `_find_or_create_from_emails` seam — and the result merging
  `found_results[res_id] |= partner`), `_mail_find_user_for_gateway`
  (alias parent document, the `filter_found="user_ids"` field-path convention,
  `main_user_id`), `_mail_find_partner_from_emails` (records/void branches,
  the per-email match on email_normalized / email) and
  `_get_customer_information` (empty dict).
- mail_thread_3/post.rs (:2280-2655): `message_post` (the full validation
  chain, `_raise_for_invalid_parameters`, the mail.message/notif kwargs split,
  `_fallback_lang`, the guest author branch, `_message_compute_author`,
  subtype resolution, autofollow subscription, the msg_values build with
  `escape(body)`, record_alias_domain_id / record_company_id / reply_to
  defaults, `_process_attachments_for_post` merge,
  `_message_compute_body_with_trackings`, `_message_create`, the
  author-subscribe block with `_message_compute_real_author` and
  `_message_subscribe`, `_message_post_after_hook` and `_notify_thread`),
  `_message_post_after_hook` (the mail.poll creation / end_message_id
  branches), `_message_mail_after_hook` (no-op), `_process_attachments_for_post`
  (composer attachment transfer with the res_model/create_uid filtered write,
  the public/portal restriction, the body cid/filename scan through the
  odoo_tools Dom, the attachment values with `_generate_access_token` tokens,
  `_create_attachments_for_post`, the cid/name mappings and the body
  `/web/image/` rewriting with the html serialization), `_create_attachments_for_post`
  and `_process_attachments_for_template_post` (empty dict).
- mail_thread_3/wrappers.rs (:2657-3041): `message_mail_with_source` and
  `message_post_with_source` (the `_get_source_from_ref` /
  `_get_message_parameters_updated_for_rendering` pairs with the **kwargs
  propagation through the dynamic call kwargs, the forbidden-names checks, the
  `_render_template_qweb_view` bodies, the mass_mail / comment composer loops
  with `_action_send_mail`, the per-record message_post fallback),
  `message_notify` (the empty-recipient warning short circuit, the
  attachments/ids validations, the notify_author_mention default, the
  author computation, model/res_id fallback, the msg_values with
  `generate_tracking_message_id('message-notify')`, the record_alias_domain_id /
  record_company_id / reply_to defaults with the `"False"` key for the
  empty-self case, `_message_create`, `_fallback_lang()._notify_thread`),
  `_message_log_with_view` (bodies through the view rendering and the
  `_message_log_batch` dynamic call with the propagated kwargs) and
  `_message_log` (the per-record dicts keyed by id and the
  `_message_log_batch` call).
- Tests (13, all passing): the extension meta/registration and the 28 method
  names with their decorators in Python order; the recipient-set formulas; the
  raw-message bytes/parsing/walk helpers; the payload postprocessing
  (notification removal, cid resolution, untouched bodies) and the MIME walk
  (mixed, alternative-prefers-html, text-only, inline cid attachment,
  bounce-first-body stop).

## Not ported (todo!() in code)
- `_partner_find_from_emails` → `res.partner._find_or_create_from_emails`
  (mail_thread.py:2183-2196) — the Python passes the `sort_key` closure
  (always) and the `filter_found` callable (when given) to the res.partner
  method; callables cannot cross a dynamic `recs.call`, so the port needs a
  `Value`-representable sort/filter convention in the res.partner port before
  the seam (`find_or_create_from_emails_seam` in partners.rs) can be filled.
  Everything around it (classification, company/customer values, ban list,
  the `zip` merge of the results) is ported and waiting on the returned
  per-email partner id lists.

## Dropped (no Rust equivalent needed)
- `if typing.TYPE_CHECKING` imports and annotations, the `_Attachment` import
  (the namedtuple crosses the `Value` boundary as a `[fname, content, info]`
  array) and the `Markup` type (a pre-rendered body crosses as a non-string
  value or through `body_is_html`).
- `isinstance(message, EmailMessage)` guards — messages cross the `Value`
  boundary as raw RFC 2822 bytes (the mail_thread_2 / ir.mail_server
  convention); `message_from_string(..., policy=email.policy.SMTP)` and
  `content.as_bytes()` disappear because the payload already travels as bytes.
- The `part.set_charset('utf-8')` / `part.replace_header(...)` mutations of the
  MIME walk — mail-parser parts are immutable; the mutations only drove the
  classification (kept as the `mimetype` local) and the text decoding (owned
  by mail-parser, see Deviations).
- The `lxml.html.fromstring(body.encode('utf-8'))` retry of the payload
  postprocessing — the ValueError only exists for unicode input carrying an
  encoding declaration; html5ever handles both shapes.

## Deviations from the Python behaviour
- `body` values: the Python `str | Markup` becomes "a `Value::Str` is plain
  text and gets `html_escape`d; any other value (or `body_is_html=true`) is
  pre-rendered HTML kept as-is". Server-side callers that pass a `Markup` in
  Python must pass `body_is_html=True` (or a non-string) in the port. In
  `_process_attachments_for_post` the incoming `message_values['body']` is
  treated as already rendered (the Python `escape(...)` there is a no-op on
  the `Markup` message_post produced; re-escaping a plain string would
  double-escape).
- MIME decoding: the `email` package decodes text parts lazily through
  `get_content()` with the charset header (the Python `set_charset('utf-8')`
  fixes the ASCII default for charset-less text parts); mail-parser decodes at
  parse time with its own charset handling, so a charset-less text part may
  decode as UTF-8 instead of ASCII. A `message/rfc822` part without a filename
  attachment carries the nested message as its raw bytes instead of an
  `EmailMessage` object (only ever serialized downstream).
- Date header parsing: `dateutil.parser.parse(fuzzy=True)` becomes
  RFC 2822 via chrono, falling back on the mail-parser structured `Date`
  header, falling back on the current date (the Python `except` branch);
  exotic non-RFC2822 shapes dateutil accepted now land on the fallback.
- Recipient sets: Python `set` iteration order is arbitrary; the port keeps
  insertion order (`recipient_sets`), so the joined `recipients` / `to` /
  `cc` strings are deterministic.
- `filter_found` of `_partner_find_from_emails[_single]` crosses the dynamic
  call as a *field path* string (`"user_ids"`, the only in-tree use — found
  partners kept when that field is truthy) instead of a callable.
- `self._mail_thread_customer` of `message_post` reads the mail.thread class
  attribute default (`False`); the port has no per-class override slot for
  class attributes yet, so the customer-subscription branch is unreachable
  for concrete models that set `_mail_thread_customer = True` (the Python body
  is kept as a comment at the branch).
- `isinstance(poll_values, PollValues)` of `_message_post_after_hook` becomes
  an `Object` check on the `mail_create_poll_values` context value.
- `_mail_find_partner_from_emails` returns a list of id lists (one entry per
  email, the matched partner ids or `False`) instead of a list of recordsets.
- `attachment_ids` validation of `message_post` / `message_notify` accepts any
  int-list shape through `Value::as_slice` + `as_i64` (Python `is_list_of`);
  the error messages keep the Python text, quoting the whole argument.
- `bounced_message` / `bounced_partner` inside `message_dict` travel as ids,
  like every recordset inside a dict (contract §14); the per-recipient
  delivery-status block is located by splitting the raw payload on blank
  lines (`dsn_part.get_payload()[1]`).

## Dependencies added
- none (the unit compiles with the crate's existing dependencies; it uses
  `mail-parser` (already in the unit crate's Cargo.toml), `log`, `chrono` and
  `odoo-tools`).

## For the integrator
- Fill `find_or_create_from_emails_seam` in partners.rs once the res.partner
  port defines how a sort/filter specification crosses a dynamic call: the
  Python closure at mail_thread.py:2170-2181 ranks partners by (env user
  partner, follower of the record, internal user, has users, company matching
  `emails_key_company_id[p.email_normalized]`, `email_formatted` in the input
  emails, company-agnostic) and `_find_or_create_from_emails` sorts with it
  (reverse=True) before matching emails to partners; the port needs the
  returned per-email partner id lists in that order. The inputs are already
  computed in `_partner_find_from_emails` (`_followers`, the additional
  values, the ban list).
- Dynamic-call targets this unit relies on at runtime (all already through
  `recs.call(...)`, nothing to rewrite): `_detect_is_bounce` (unit
  mail-mdl-mail_thread_2), `_mail_get_primary_email_field`,
  `_mail_get_companies`, `_mail_get_alias_domains`, `_notify_get_reply_to`,
  `_mail_get_customer` (unit mail-mdl-models — their `{record.id: recordset}`
  results must cross as objects keyed by the decimal id string with recordsets
  as ids), `_message_compute_author` / `_message_compute_parent_id` /
  `_message_compute_body_with_trackings` / `_message_compute_real_author` /
  `_message_create` / `_notify_thread` / `_fallback_lang` /
  `_raise_for_invalid_parameters` / `message_subscribe` / `_message_subscribe` /
  `_message_log_batch` (units mail-mdl-mail_thread_4 / _5),
  `_get_source_from_ref` / `_get_message_parameters_updated_for_rendering`
  (returning `(template, view)` and `(render_values, kwargs)` arrays — the
  render-mixin unit), `mail.render.mixin._render_template_qweb_view`
  (`{record_id: body}` object), `mail.compose.message._action_send_mail`
  (`[mails, messages]` array of ids), `mail.alias.domain._find_aliases` (list
  of strings), `mail.guest._get_guest_from_context`, `res.users._is_public` /
  `_is_internal`, `ir.attachment._generate_access_token`, `mail.poll`
  (discuss unit) and `mail.message`-side methods. Recordsets returned by these
  cross as ids (`Ret::Records` also accepted where the code browses ids).
- `shared::BAD_CONTENT_TYPES` is a local copy of the `mail_thread.rs` unit
  constant — point it at `mail_thread::BAD_CONTENT_TYPES` after the merge.
- The generated `deps/odoo-http` snapshot of this unit crate was one commit
  behind HEAD when first checked (E0004 on `OdooError::UnlinkBlockedError` in
  `exception_module_name`); the committed odoo-http already had the match arm,
  so the stale scratch copy was refreshed from the committed file before the
  b424f09b regeneration landed. Regenerated unit crates are unaffected; no
  committed file was touched.
