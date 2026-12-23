# mail-mdl-mail_template
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/mail_template.rs` + `mail_template/`)
- Source: addons/mail/models/mail_template.py (all, 933 lines)
- Status: complete

## Ported
- `mail_template.rs`: `_logger` (`LOGGER_NAME`), `_unrestricted_rendering = True`
  (associated constant `MailTemplate::UNRESTRICTED_RENDERING`), the
  `MailTemplate` (`mail.template`) `ModelDef` (`ModelMeta::new("mail.template")
  .description("Email Template").order("user_id, name, id")` with
  `_inherit = ['mail.render.mixin', 'template.reset.mixin']`), the 29 fields in
  file order (incl. the `template_category` selection, the `model_id`
  `domain=_get_non_abstract_models_domain` as `DomainSpec::Callable`, the
  `model` related/index/stored field, `body_html`
  `sanitize='email_outgoing'`, the explicit `email_template_attachment_rel` /
  `mail_template_ir_actions_report_rel` many2many relations, the
  `mail_server_id` `btree_not_null` index, the layout/option/access/view
  fields), and the 35 methods in file order. Tests: 8 (meta/inherit/order,
  field order + parameters + defaults, method order + decorator flags,
  defs(), the `_parse_partner_list_ids` shapes (literal lists, comma lists,
  single values, the `to_id` filter, floats), the dynamic-field-names set, the
  `NotImplemented` operator rejection, the abstract-models domain shape).
- `mail_template/computes.rs`: `default_get` (the `model` -> `model_id`
  resolution through `ir.model._get`), `_get_non_abstract_models_domain` (the
  registry walk over `meta.abstract_`; also the field's domain closure),
  `_compute_has_dynamic_reports` (the typed `_read_group` with the
  `id:count` aggregate and the `('__count', '>', 0)` having),
  `_compute_has_mail_server`, `_compute_render_model` (the
  mail.render.mixin override), `_compute_can_write` (`filtered_access('write')`),
  `_compute_is_template_editor` (`env.user.has_group`),
  `_compute_template_category` (the archived/base/custom classification with
  the `__export__.` external-id filter), `_search_template_category` (the
  `NotImplemented` operator guard, the `ir.model.data._search(...).subselect(SQL('res_id'))`
  through the typed `_search` + `Query::subselect`, the three domain branches),
  `_onchange_model` (`filtered_field("model")`, the
  `_mail_template_default_values` hook via the class-method probe, `update`).
- `mail_template/crud.rs`: `_fix_attachment_ownership` (returns `self`),
  `_check_abstract_models` (the `ir.model` browse + abstract validation error),
  `_check_can_be_rendered` (the early `return`s, the dynamic-field-name
  intersection, `_render_field` probing with the ValidationError wrap and the
  `log::error!` before it), `_get_dynamic_field_names` (the 10-name
  `DYNAMIC_FIELD_NAMES` table), `create` / `write` (the abstract check, the
  super call, the render check with `fnames=None` when the model fields are
  touched, the ownership fix), `unlink` (`unlink_action` first), `copy` (the
  `attachment_ids=False` default and the per-attachment copy with
  `{'res_id': copy.id, 'res_model': original._name}` + `(4, id)` links),
  `unlink_action`, `create_action` (the ActWindow with the `repr(context)`
  context rendered through `Value::py_repr`), `action_open_mail_preview`
  (`env.ref(...)._get_action_dict()` + the name update).
- `mail_template/generate.rs`: `_generate_template_attachments` (the direct
  attachment ids, the qweb-html/qweb-pdf vs `_render` report generation with
  the `Unsupported report type` UserError, the `safe_eval(print_report_name,
  {'object': ..., 'time': time})` naming through
  `record_snapshot::eval_with_records` + `safe_eval::time_module`, the
  extension handling, and the `_process_attachments_for_template_post` hook),
  `_generate_template_recipients` (the use_default_to branch with
  `_message_get_suggested_recipients_batch` / `_message_get_default_recipients`,
  the dynamic `_render_field` branch, the find-or-create-partners flow with
  `_partner_find_from_emails`, `email_normalized` matching and the
  partner_to/partner_cc rewrite through `_parse_partner_list_ids`),
  `_generate_template_scheduled_date` (`_render_field` + `_process_scheduled_date`),
  `_generate_template_static_values`, `_parse_partner_list_ids` (classmethod +
  the pure `parse_partner_list_ids_impl`), `_generate_template` (the
  `_classify_per_lang` loop, the fields-specific exclusion set, the
  recipients/scheduled/static/attachments sub-generators).
- `mail_template/send.rs`: `_send_check_access`, `send_mail`
  (delegates to the batch, returns the first mail id), `send_mail_batch` (the
  `mail.batch_size` ICP, the chunked `_generate_template`, the
  `recipient_ids`/`recipient_cc_ids`/`attachment_ids` link commands, the
  attachments delegation, the void-email_from protection, the layout
  encapsulation with the lang/company/model_description add_context and the
  context_record, the `(0, 0, {...})` attachment creation on
  `mail.mail_message_id`, the force_send `send` dispatch),
  `_prepare_custom_email_values` (the one2many/model-res_id invalid keys, the
  mail_message_id write-access check, the `_has_post_access` res_id check,
  the many2many command normalization LINK/CLEAR/SET/CREATE with the
  ir.attachment read-access filter), `_has_post_access` (the
  `_mail_get_operation_for_mail_message_operation` pairs convention of the
  mail_message unit), `_has_unsafe_expression_template_qweb` /
  `_has_unsafe_expression_template_inline_template` (the default-expression
  short-circuit + `cx.call_super`), `_expression_is_default`.

## Not ported (todo!() in code)
- none.

## Dropped (no Rust equivalent needed)
- `body_html`'s `render_engine='qweb'` / `render_options={'post_process': True}`
  constructor parameters — no `FieldDef` parameter yet (the Html field of the
  port keeps translate/sanitize/prefetch); the integrator adds a
  render-engine slot to `FieldArgs::Html` when the qweb rendering lands.
- `from ast import literal_eval` and `from odoo.tools import ...` — import
  plumbing (the port uses `odoo_tools::safe_eval::const_eval` for both
  `literal_eval` sites).

## Deviations from the Python behaviour
- The render primitives belong to the mail.render.mixin unit (a stub at
  porting time); the dynamic-call conventions this unit relies on are:
  - `_render_field(field, res_ids, options=None)` returns
    `{str(res_id): value}`;
  - `_render_lang(res_ids)` returns `{str(res_id): lang}`;
  - `_classify_per_lang(res_ids)` returns `{lang: [template_ids, res_ids]}`;
    the port re-browses the template ids on `mail.template` and restores the
    lang context from the classification key;
  - `_process_scheduled_date(value)` returns the processed value;
  - `_render_encapsulate(layout, body, add_context=..., context_record=...)`
    carries `company` as its **id** inside `add_context` and
    `context_record` as the record's ids (recordsets cannot cross the
    `Value` boundary);
  - `ir.actions.report._render_qweb_pdf(report, [res_id])` / `_render(report,
    [res_id])` carry the report as its id and return `[content, format]`.
- `_generate_template_recipients`' cross-unit mail.thread primitives use the
  same int-keys-as-strings convention:
  `_message_get_suggested_recipients_batch` returns
  `{str(res_id): [{partner_id, name, email, recipient_type}]}`,
  `_message_get_default_recipients` returns `{str(res_id): recipients}`,
  `_partner_find_from_emails` takes/returns `{str(res_id): ...}` (Python keys
  the emails dict by recordset and the result by recordset).
- `_mail_get_companies(default=...)` carries the default company as its id
  and returns `{str(res_id): company_id}`.
- The `_generate_template*` sub-generators pass `render_results` as a plain
  `&mut Object` between the internal impls (same unit) and as
  `{str(res_id): values}` over the dynamic-call boundary (a JSON object
  cannot carry int keys — Python keys the dicts by int res_ids).
- `send_mail_batch` reads `res_ids_langs.get(record.id)` — for a falsy
  res_id the port falls back on `env.lang` directly (Python looks up the
  `False` key and misses).
- `_check_can_be_rendered`'s `except Exception` maps to catching the dynamic
  call error and re-raising as ValidationError with the same text (Python
  chains `from e`; errors carry no chain in the port).
- `create_action`'s `'context': repr(context)` is rendered with
  `Value::py_repr()` (the Python dict repr shape, documented by the port's
  literal rendering).
- `_unrestricted_rendering` and `_check_inherits_access`-style class
  attributes have no `ModelMeta` slot; `_unrestricted_rendering` is kept as
  the associated constant `MailTemplate::UNRESTRICTED_RENDERING`.
- logging through the `log` crate with the Python logger name as target.

## Dependencies added
- none (`log`, `odoo-tools`, `chrono` are already in the crate's dependency
  table).

## For the integrator
- Align the mail.render.mixin unit with the dynamic-call conventions above
  (`_render_field`, `_render_lang`, `_classify_per_lang`,
  `_process_scheduled_date`, `_render_encapsulate` with the id-shaped
  `company`/`context_record`) — `send_mail_batch` and `_generate_template`
  are their only consumers in this file.
- Align the mail.thread units with the recipients conventions
  (`_message_get_suggested_recipients_batch`,
  `_message_get_default_recipients`, `_partner_find_from_emails`) and the
  ir.actions.report unit with the `[content, format]` return shape and the
  report-as-ids argument.
- Add a `render_engine`/`render_options` slot to `FieldArgs::Html` (or read
  them from the Python field declaration another way) when the qweb render
  pipeline is ported, and restore them on `body_html`.
- `_get_mail_doc_to_followers` is not touched by this unit; the
  mail_compose_message units are the expected `_generate_template` callers.
