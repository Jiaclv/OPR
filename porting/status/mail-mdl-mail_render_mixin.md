# mail-mdl-mail_render_mixin
- Crate: odoo_addon_mail (`crates/addons/mail`)
- Source: `addons/mail/models/mail_render_mixin.py` (884), `addons/mail/models/mail_scheduled_message.py` (291)
- Status: complete (2 `todo!()`s: `_find_allowed_doc_ids`, discuss `Store`; see below)

## Ported
- `models/mail_render_mixin.rs`: the unit entry — one submodule per Python
  section, the shared dynamic-call helpers (`db_id`, `ret_value`, `ret_records`,
  `ids_of_value`, `rec_ids_value`, `ids_value_list`, `domain_value`,
  `result_key`), `unrestricted_rendering` (the `_unrestricted_rendering` class
  attribute), the `MailRenderMixin` `ModelDef` (meta, the 2 fields, the 26
  registered methods), `defs()` in Python file order, tests.
- `models/mail_render_mixin/tools.rs`: the module-level helpers —
  `BYPASS_RESTRICTED_RENDERING` (the marker string, same as the composer-mixin
  unit transcribed) + `bypasses_restricted_rendering` (the `is not` check),
  `format_date` / `format_datetime` / `format_time` (over
  `odoo_orm::lang`), `render_res_ids` (the falsy-id partition; the port
  returns the records instead of yielding them). Tests.
- `models/mail_render_mixin/mixin.rs`: the ORM / TOOLS / SECURITY sections —
  `_compute_render_model`, `_build_expression`, `create` / `write` /
  `_update_field_translations` (the `_unrestricted_rendering` gate + the
  translated-dict langs + `_check_access_right_dynamic_template`),
  `_replace_local_links` (the four regex substitutions; the Python lookaheads
  are folded into the patterns, see Deviations), `_render_encapsulate` (the
  whole layout-context build), `_prepend_preview`, `_is_restricted`,
  `_has_unsafe_expression` (+ `field_render_engine`),
  `_has_unsafe_expression_template_qweb`, `_has_unsafe_expression_template_inline_template`,
  `_check_access_right_dynamic_template`. Tests (placeholder expressions,
  compute, the local-link rewrites).
- `models/mail_render_mixin/render.rs`: the RENDERING section —
  `_render_eval_context`, `_render_template_qweb` (+ the error/label/truncation
  handling), `_render_template_qweb_regex` (+ the hand-rolled t-out matcher,
  see Deviations), `_render_template_qweb_view`, `_render_template_inline_template`
  (the `object` variable as a `record_snapshot`), `_render_template_inline_template_regex`,
  `_render_template_postprocess`, `_process_scheduled_date`,
  `_render_template_get_valid_options`, `_render_template` (validation +
  dispatch + post-process), `_render_lang`, `_classify_per_lang`,
  `_render_field`. Tests (the t-out matcher: self-closing, content default,
  quote/tag backreferences, pipes).
- `models/mail_render_mixin/mail_scheduled_message.rs`: `MailScheduledMessage`
  — meta, the 14 fields, the 16 methods: `_check_model` (the
  `mail.thread`-descendants check), `_check_scheduled_date`, `create`
  (clean-context super, composer-attachment transfer, `_trigger_list`),
  `_compute_res_access`, `_search_res_access` (`search_fetch` + `_filtered_access`
  + `Domain('id', 'any!', _as_query)`), `_make_access_error_message`, `write`
  (the model/res_id guard + `_trigger`), `open_edit_form`, `post_message`,
  `_message_created_hook`, `_post_message` (the auto-commit/rollback +
  `message_notify` failure path), `_post_message_send` (the whitelisted
  notification parameters), `_check`, `_notification_parameters_whitelist`,
  `_post_messages_cron`, `_store_scheduled_message_fields` (`todo!`).
  Tests (meta/fields/methods registration, the whitelist, `_check_model`).

## Not ported (todo!() in code)
- `MailScheduledMessage._compute_res_access` — needs
  `mail_message._find_allowed_doc_ids`, a module-level function of
  mail_message.py ported by unit mail-mdl-mail_message; a unit crate cannot
  see another unit's file. Everything before and after the call is ported: the
  call goes through the local helper `find_allowed_doc_ids(recs,
  model_docid_actids, "write")` of mail_scheduled_message.rs, whose body is
  the `todo!` (mail_scheduled_message.py:118).
- `MailScheduledMessage._store_scheduled_message_fields` — needs
  `mail.tools.discuss.Store.FieldList`, the discuss tools are a unit that has
  not landed (mail_scheduled_message.py:288).

## Dropped (no Rust equivalent needed)
- `_valid_field_parameter` override (mail_render_mixin.py:105, allowing
  `render_engine` / `render_options` on the fields) — the ORM port folds
  field-parameter validation into `FieldDef::valid_field_parameter`, which
  does not consult model methods; the same folding the mail_message unit
  documented.
- `from markupsafe import Markup` markers — `_replace_local_links` returns a
  plain `String` instead of re-wrapping (`Wrapper = html.__class__`); the
  "markup-safe" contract is between the engine and the renderer, not a
  runtime type.
- `_prepend_preview`'s `Markup(...).format(...)` — the skeleton is built with
  `format!`.
- `@deprecated("Since 20.0, use check_access() directly")` on `_check` — a
  Python decorator; the method itself is ported and registered.
- `error_traceback = traceback.format_exc()` in `_render_template_qweb` — the
  port's errors carry no traceback; the debug log logs the error itself.
- `_logger.exception(...)` in `_post_message` — logged with `log::error!` and
  the error text.
- `modules.module.current_test` (mail_scheduled_message.py:191) — the
  test-harness global has no port yet (unit modules-loading): `auto_commit` is
  always true (the `current_test()` helper of mail_scheduled_message.rs).

## Deviations from the Python behaviour
- `_unrestricted_rendering` is a per-class attribute in Python (`False` on the
  mixin, `True` on `mail.template`); `ModelMeta` has no slot for it, so the
  port encodes the overrides in `unrestricted_rendering(model_name)` — `true`
  only for `mail.template` today. Move it into a meta slot when one exists.
- `_replace_local_links`' patterns use lookahead assertions (`(?=\s)`) and the
  t-out pattern uses backreferences (`\2`, `\1`) — the `regex` crate supports
  neither. The three lookahead patterns are folded (`(?=\s)` + `[^>]*\s` →
  `\s(?:[^>]*\s)?`, provably equivalent — the whitespace the lookahead asserts
  may serve as the `\s` of `\ssrc=`); the style-url pattern's
  `/(?:[^'")]|(?!&\#34;)|(?!&\#39;))+` reduces to `/[^'")]*)` (the zero-width
  branches only ever end the run at a quote/paren); the t-out pattern is
  matched by a hand-rolled scanner (`find_tout_matches`) with the same
  semantics, covered by tests.
- `_render_template_qweb` strips `render_result[5:-6]` unconditionally; the
  port only strips an actual `<div>`/`</div>` wrapper (byte indices must stay
  on char boundaries).
- The `options.keys() - valid` join in `_render_template` sorts the invalid
  names (Python joins a set, whose order is arbitrary).
- `render_res_ids`: Python's `results[res_id] = results[False]` collides the
  falsy id `0` with `False` (same dict slot); the port keys results by the
  Python literal (`"False"`, `"None"`, `"0"`), so `0` and `False` are distinct
  keys. The falsy ids all receive the value seeded at `"False"`.
- Recordset-valued rendering-context entries travel as their ids (contract
  §13): `context_record` as a `(model_name, [ids])` pair (the shape the
  mail_thread / mail.call.artifact / res.users units already build),
  `record`/`subtype`/`company`/`author_user` as ids, `template_ctx['message']`
  as the field values of the unsaved `mail.message` (`new()`), and
  `_classify_per_lang` returns `{lang: [template_ids, res_ids]}`. The QWeb
  record protocol of `ir.qweb._render` is explicitly open (see
  base-ir-qweb-render); these entries will follow whatever that unit settles.
- `_render_eval_context`: the Python context is a dict of callables
  (`format_addr`, `format_date`, `format_datetime`, `format_time`,
  `format_amount`, `format_duration`, `is_html_empty`, `slug`) and recordsets
  (`user`, `env`) — none can travel through a `Value` (contract §13). The
  port keeps `ctx` and the `template_env_globals` entries safe_eval's builtin
  registry covers (`str`, `datetime`, `len`, `abs`, `min`, `max`, `sum`,
  `filter`, `reduce`, `map`, `round`, `relativedelta`); `quote`, `urlencode`,
  `hasattr` and every callable/recordset entry are dropped. The regex modes do
  not need them; an inline_template expression calling them fails the eval
  (and raises the Python `UserError` wrapper) until a callable-in-`Value`
  mechanism exists.
- `_render_template_inline_template` passes `object` as the snapshot of the
  attribute paths the template's expressions read (`record_snapshot`); the
  same empty-recordset gap as `record_snapshot` applies (every attribute of an
  empty record reads as missing instead of falsy).
- `_has_unsafe_expression_template_qweb` passes the source wrapped in
  `<div>...</div>` (the `html.fragment_fromstring(..., create_parent='div')`
  equivalent) and detects the `PermissionError` in the error text — the
  ir.qweb unit raises it across the dynamic-call boundary (a contract to
  confirm at integration).
- `_render_template_qweb`'s QWebError discrimination (`isinstance(e, QWebError)`)
  cannot cross the dynamic-call boundary; every error message is trimmed at
  the `\nTemplate:` marker like the QWebError branch.
- `format_date` / `format_datetime` / `format_time` (mail_render_mixin.py:26-43):
  Python catches `babel.UnknownLocaleError` and returns the value unchanged;
  the port's formatter has no unknown-locale error (it falls back on the en_US
  patterns internally), so other errors propagate.
- `_prepend_preview` prepends onto `""` when `html` is falsy (Python would
  crash in `prepend_html_content(False, ...)`).
- `_search_res_access` returns an internal error for `operator != 'in'`
  (Python returns `NotImplemented`, which crashes the caller anyway).
- `_check_scheduled_date` compares only real datetimes (a falsy
  `scheduled_date` would be a `TypeError` in Python; the field is required).
- `_post_message`: `auto_commit = not current_test` is always true (see
  Dropped); the `record` argument of `_post_message_send` travels as ids and
  is re-browsed with `with_user(create_uid)` on the receiving side (the
  caller's `with_user` cannot cross the call boundary).
- `_notification_parameters_whitelist` / `_render_template_get_valid_options`
  return their Python sets as arrays of names.

## Dependencies added
- none (`log`, `regex`, `serde_json`, `chrono`, `odoo-tools`, `odoo-orm` were
  already in the crate's dependency table).

## For the integrator
- `_compute_res_access`: replace the body of the local `find_allowed_doc_ids`
  helper (mail_scheduled_message.rs) with
  `crate::models::mail_message::find_allowed_doc_ids(&recs.env().derived(None, None, Some(false))?, model_docid_actids, operation)`
  and delete the helper (the exact shape is in the code comment).
- `_store_scheduled_message_fields`: replace the `todo!` once the discuss
  `Store` (`odoo/addons/mail/tools/discuss`) is ported; the `res` parameter
  will then carry the `Store.FieldList` instead of a plain value.
- `BYPASS_RESTRICTED_RENDERING`: the marker string
  `__opr_bypass_restricted_rendering__` is also transcribed in
  `composer_mixin.rs` (unit mail-mdl-mail_alias_domain) — keep one definition
  and the same marker on both sides.
- `_unrestricted_rendering`: when a model-class attribute mechanism exists,
  move `unrestricted_rendering(model_name)` (entry file) into it; `mail.template`
  is the only `True` today.
- `_valid_field_parameter`: if the ORM ever consults a model's override for
  field-parameter validation, register `render_engine` / `render_options` for
  the models extending `mail.render.mixin` and carry the values on `FieldDef`
  (`_has_unsafe_expression` and `_render_field` then read them through
  `field_render_engine` instead of the constant).
- The `ir.qweb` contracts to confirm once that unit's engine defines them:
  `_render` receiving a raw QWeb source string wrapped in `<div>` (raw
  template + the strip of the wrapper), `_generate_code` raising a
  PermissionError-carrying error for forbidden code, `_is_expression_allowed`
  taking `(expression, model)` — all dynamic calls, nothing to link, but the
  argument shapes must match.
- The record protocol of the rendering values (`object`, `record`, `message`,
  `subtype`, `company`) is ids today; align with whatever base-ir-qweb settles
  for its converters (see the Deviations).
