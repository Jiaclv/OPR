# mail-wiz-mail_followers_edit
- Crate: odoo_addon_mail (crates/addons/mail)
- Source: mail/wizard/mail_followers_edit.py (80), mail/wizard/mail_template_preview.py (205), mail/wizard/mail_template_reset.py (29); plus mail/tools/parser.py (`parse_res_ids`, imported by mail_followers_edit.py)
- Status: partial (complete except the layout-rendering branch of the template preview, see "Not ported")

## Ported
- mail_followers_edit.rs: the unit entry — the three model structs in Python file order (`defs()`), the dynamic-call plumbing helpers (`db_id`, `ids_of_value`, `rec_ids_value`, `ret_value`, `ret_object`, `ret_records`, `model_of`) and a defs test.
- mail_followers_edit/followers_edit.rs: `MailFollowersEdit` (`mail.followers.edit`, TransientModel) with its six fields (res_model, res_ids, operation, partner_ids, message, notify), `edit_followers` (unsubscribe/subscribe/notify + the display_notification action) and `_prepare_message_values` (the `message_notify` values, incl. the multi-document body prefix and the two subject templates); the `parse_res_ids` helper of mail/tools/parser.py with its `ast.literal_eval` subset (`literal_eval`: numbers, strings, True/False/None, lists, tuples, dicts, sets).
- mail_followers_edit/template_preview.rs: `MailTemplatePreview` (`mail.template.preview`, TransientModel) with its twenty fields (`_MAIL_TEMPLATE_FIELDS` as `MAIL_TEMPLATE_FIELDS`, the Reference field with `selection='_selection_target_model'`, the `lang` Selection with the `default=lambda self: self.env.user.lang` closure as a `MethodSpec::Default`), `_selection_target_model`, `_selection_languages`, `_compute_no_record`, `_compute_mail_template_fields` (template generation, attachment linking, `except (ValueError, UserError)` → `error_msg`), `_compute_has_attachments`, `_compute_has_several_languages_installed` (reads the field's selection), `_gc_preview_attachments` (`@api.autovacuum`), `_compute_resource_ref` and `_set_mail_attributes`.
- mail_followers_edit/template_reset.rs: `MailTemplateReset` (`mail.template.reset`, TransientModel) with `template_ids` and `reset_template` (delegates to `mail.template.reset_template`, returns the display_notification action with the list-view reload).

## Not ported (todo!() in code)
- `MailTemplatePreview._compute_mail_template_fields`, the layout branch (`if mail_template.email_layout_xmlid:`) — mail_template_preview.py:90-139: the Python builds a preview-only `mail.message` with `new(msg_vals)` and walks `_notify_get_recipients` / `_notify_get_classified_recipients_iterator` / `_notify_by_email_render_layout` (unit mail-mdl-mail_thread_4). Those methods decode their `message` argument with `db_ids_of_value` (database ids only), so the unsaved record cannot travel through the dynamic-call boundary — the call would silently run on an empty message. The body is `todo!("TODO(port): mail_template_preview.py:90-139 ...")` in `generate_mail_values` (template_preview.rs). Everything else of the compute (generation, attachments, attribute push, error_msg) is ported.

## Dropped (no Rust equivalent needed)
- `from odoo import _` / `self.env._(...)` — the port keeps the English source text (translations are data).
- The `zip(self, self.sudo())` idiom of `_compute_no_record` is ported with `Iterator::zip` (no dropping, listed for clarity).

## Deviations from the Python behaviour
- `edit_followers` reads the loop variable `wizard` after the `for` loop (mail_followers_edit.py:55-56), so the notification message uses the *last* wizard record (`len(wizard)` of a singleton never triggers "Followers updated"). The port keeps that exact behaviour; an empty recordset (`wizard` unbound in Python: UnboundLocalError) raises the equivalent internal error.
- `parse_res_ids` is ported locally (the unit was started before `mail-tls-parser` was planned on 2026-12-23). Its `ast.literal_eval` is a subset: literals only (numbers, short strings, `True`/`False`/`None`, lists, tuples, dicts, sets); operators/calls/names are refused exactly like `literal_eval`. A set literal reads back as its elements (the port has no set shape).
- `except (ValueError, UserError)` of `_compute_mail_template_fields` maps to `is_user_error() || OdooError::Internal(_)` — the port cannot distinguish a Python `ValueError` from other internal errors, so internal errors also end in `error_msg` instead of propagating.
- `reset_template`: `self.env.context.get('params', {}).get('view_type')` — a non-dict `params` gives Python an AttributeError; the port treats it as absent (no `view_type` → act_window_close).
- `_prepare_message_values` travels `documents` through the dynamic call as its ids and rebuilds them on the wizard's `res_model` (the serialization contract §13); same shape as the caller built.

## Dependencies added
- none (everything comes from the crate's existing dependencies: `odoo`, `odoo-tools` for `RelativeDelta`, `odoo-orm`).

## For the integrator
- Replace the `todo!` in `generate_mail_values` (crates/addons/mail/src/wizard/mail_followers_edit/template_preview.rs) with the layout rendering once the mail_thread_4 unit's notify chain accepts an unsaved `mail.message` across the dynamic-call boundary (e.g. `message_of_value` also decoding `__new_id__` objects — the port's `NewId::to_value`/`Id::from_value` round-trip already supports it). The Python body to port is mail_template_preview.py:90-139 (msg_vals dict, the dummy recipient, `next(...)` of the iterator — the ported `_notify_get_classified_recipients_iterator` returns the `(lang, render_values, recipients_group)` triples as an array — and `_notify_by_email_render_layout`).
- `mail/tools/parser.py` (`parse_res_ids`) lives in `mail_followers_edit/followers_edit.rs` as `pub(crate) parse_res_ids` + `literal_eval`: the unit `mail-tls-parser` (`crates/addons/mail/src/tools/parser.rs`) is planned for it — move it there when it is ported and have the callers (this wizard, and mail.compose.message's composer units if they import it) use the shared copy.
- The wizard's own methods (`edit_followers` → `_prepare_message_values`) go through `recs.call(...)`, so overrides from other addons keep working; recordset arguments travel as ids.
