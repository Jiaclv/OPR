# mail-wiz-mail_compose_message_2
- Crate: odoo_addon_mail (`crates/addons/mail/src/wizard/mail_compose_message_2.rs` + `mail_compose_message_2/` submodule directory)
- Source: addons/mail/wizard/mail_compose_message.py L1479-1756 — the pure-extension part of `MailComposeMessage`
  (`mail.compose.message`): the 9 methods whose `def` lies between L1479 (`_process_mail_values_state`) and
  L1756 (the end of `_set_value_from_template`). The class head and the methods of L1-1477 are unit
  mail-wiz-mail_compose_message.
- Status: complete — every symbol of the line range registered with a ported body, no `todo!()` left in this
  unit (verified with `u.cmd mail-wiz-mail_compose_message_2 check` / `test`: zero errors, zero warnings,
  8 tests green)

## Ported
- mail_compose_message_2.rs: the pure-extension `ModelDef` (`ModelMeta::extending(&["mail.compose.message"])`,
  no field) registering the 9 methods in Python file order; none of them carries a decorator.
- mail_compose_message_2/values.rs (mail_compose_message.py:1479-1594): `_process_mail_values_state` (the
  mass-mailing pass: the `_get_recipients_data` / `_get_blacklist_record_ids` / `_get_optout_emails` /
  `_get_done_emails` / `_invalid_email_state` seams, the blacklist cancel + `is_notification=False`, the
  missing/invalid email states from `_invalid_email_state`, the optout and duplicate cancels, the
  sent-emails mapping dedup with the attachment-count guard, the dicts mutated in place) and
  `_generate_template_for_composer` (the composer→template field mapping
  attachments/body/partner_ids/partner_cc_ids → report_template_ids/body_html/partner_to/partner_cc, the
  `mail.template._generate_template` call with `recipients_allow_suggested` / `find_or_create_partners`, the
  `email_cc`/`email_to` exclusion when partners are created, the falsy-value drop and the body_html→body
  mapping back).
- mail_compose_message_2/emails.rs (:1600-1668): `_get_blacklist_record_ids` (the `use_exclusion_list` guard,
  `mail.blacklist.flush_model(['email', 'active'])`, the raw `SELECT email FROM mail_blacklist WHERE
  active=true` over `self.env.cr`, the `mail.thread.blacklist` ancestry probe with `targets.fetch` +
  `email_normalized` membership, the recipients_info fallback branch), `_get_done_emails` / `_get_optout_emails`
  (empty hooks), `_get_recipients_data` (the recipient-command pid extraction, the `res.partner` batch email
  fetch, the `email_split_and_format` split with the raw append on an unparseable email_to, the ordered
  dedup, the `email_normalize(strict=False)` normalized list).
- mail_compose_message_2/utils.rs (:1674-1756): `_evaluate_res_domain` (the falsy str/bool → `Domain.FALSE`,
  `ast.literal_eval` through `odoo_tools::safe_eval::const_eval`, `Domain::new_internal` + `validate` against
  `self.env[self.model]`, the ValidationError with the Python message shape, returned as the legacy list the
  `search` entry point takes), `_evaluate_res_ids` (the `composer_force_res_ids or res_ids or active_ids`
  selection with Python `or` semantics, the `parse_res_ids` validation, the id list), `_set_value_from_template`
  (the composer_fname fallback, the `body_html` emptiness check through `is_html_empty`, the monorecord
  comment render through `mail.template._generate_template` with a single field and
  `recipients_allow_suggested=(message_type == 'comment' and not subtype_is_log)`, the raw copy otherwise,
  returning the composer field value).
- mail_compose_message_2/shared.rs: the `Value`-boundary plumbing (db_id, ret_value, ret_object, res_id_key,
  the `mail.thread.blacklist` probe through `_assert_primary_email`, the legacy-domain value) and the local
  port of `mail.tools.parser.parse_res_ids` (see the sibling unit's status file — the mail tools have no unit
  yet; both units carry the same clearly-headed port until the integrator deduplicates).
- Tests (8, all passing): the extension meta (`name == None`, `inherit == ['mail.compose.message']`, no
  fields), the 9 method names in Python order with no decorators, the `_evaluate_res_ids` operand-selection
  logic, `_evaluate_res_ids` over the fixture (field value, the context-key priority, the `active_ids`
  fallback, the empty result), `_evaluate_res_domain` (the falsy string → the FALSE domain, the string domain
  literal-evaled and validated against `res.partner`, the ValidationError message on garbage),
  `_generate_template_for_composer` (the recorded `mail.template._generate_template` call with the mapped
  render fields and kwargs; the mapped-back, falsy-filtered, `email_to`-excluded result),
  `_process_mail_values_state` (the blacklisted record cancelled with `mail_bl` + `is_notification=False`, the
  void recipient set failing with the `_invalid_email_state` state and `mail_email_missing`; over a null-cursor
  fixture with this unit's methods and stub seams), `_get_recipients_data` (the email_to split, the raw append
  on an unparseable value, the ordered dedup, the normalized list filtering). The fixtures run over
  `Cursor::null` with the base method chains installed (`odoo_orm::models::base_model_methods`) and
  `FieldDef::setup_attrs` applied like the registry composition does.

## Not ported (todo!() in code)
- none.

## Dropped (no Rust equivalent needed)
- `ast` import of L3 — used only for `ast.literal_eval`, ported through
  `odoo_tools::safe_eval::const_eval` (the mail_thread_2 convention).

## Deviations from the Python behaviour
- The Python `Domain` object `_evaluate_res_domain` returns cannot cross the `Value` boundary: the port
  returns its legacy list form (`Domain.iter_legacy()`), which the caller feeds to `search(&Value, …)` —
  the same shape a search method returns; the falsy branch returns the legacy form of `Domain.FALSE`.
- `mail_values_dict` travels as an `Object` keyed by the decimal string of the res_ids (a JSON object cannot
  carry int keys); the dicts are mutated in place through `iter_mut` exactly like the Python loop, and the
  `sent_emails_mapping` entries hold clones (the Python aliases; nothing mutates a mapped dict afterwards, so
  the behaviour is the same).
- `_generate_template_for_composer`: `template_fields` is a Python set — the port keeps the `render_fields`
  order (mapped, deduplicated); `template_values[res_id]` defaults to an empty dict instead of the Python
  `KeyError` (the template generation fills every asked res_id).
- `_get_blacklist_record_ids`: the Python set of blacklisted ids keeps its arbitrary order — the port returns
  an id list in encounter order (`Value`-boundary); the `isinstance(self.env[self.model],
  self.pool['mail.thread.blacklist'])` test (:1610) probes the membership of `_assert_primary_email` in the
  composed method chain (the registry has no ancestry test yet — the mail_thread_2 convention).
- `_get_recipients_data`: `email_split_and_format(mail_values.get('email_to'))` of a falsy value would raise
  in Python (`None` into the regex); the port reads falsy values as an empty string and then appends the raw
  value, matching the intent of the following `if not mail_to and mail_values.get('email_to')` branch.
- `_evaluate_res_domain` maps every `ValueError` of the Python try-block (the literal eval, `Domain(...)`,
  `validate`) to the same `ValidationError` message with the raw domain and its type name; an unknown
  `self.model` is the `KeyError`-like internal error of `env.try_model` (Python would KeyError in
  `self.env[self.model]`).
- The override seams (`_get_recipients_data`, `_get_blacklist_record_ids`, `_get_done_emails`,
  `_get_optout_emails`, and from the defining unit `_invalid_email_state`, `_evaluate_res_ids`,
  `_evaluate_res_domain`, `_set_value_from_template`, `_generate_template_for_composer`,
  `_process_mail_values_state`) are invoked through `recs.call(...)` so concrete-model overrides (mass_mailing,
  ...) dispatch; `mail.template._generate_template` is a cross-model call through `recs.call`.
- `_process_mail_values_state` keeps `done_emails += sent_emails_mapping.keys()` as a comment (the Python
  statement is a dead store on a local; the port notes it instead of extending an unused list).

## Dependencies added
- none.

## For the integrator
- `recs.call` seams that need the other units/models at runtime: `_process_mail_values_state` /
  `_generate_template_for_composer` / `_evaluate_res_domain` / `_evaluate_res_ids` /
  `_set_value_from_template` are called by the defining unit (mail-wiz-mail_compose_message) — they only need
  both units registered; `mail.template._generate_template` (unit mail-mdl-mail_template),
  `_invalid_email_state` (unit mail-wiz-mail_compose_message), `mail.blacklist.flush_model` (base ORM method),
  `res.partner` reads, `mail.thread.blacklist` inheritance probe (unit mail-mdl-mail_thread_blacklist — the
  `_assert_primary_email` chain probe expects it registered), `ir.model.data` (base).
- `shared::parse_res_ids` duplicates the port of the sibling unit (mail_compose_message/shared.rs) until the
  mail tools get a shared module — deduplicate at integration (see that unit's status file).
- `shared` is `pub(super)`-shaped for the merge into one crate.
