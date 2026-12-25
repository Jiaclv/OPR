# account-wiz-account_move_send_wizard
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: `addons/account/wizard/account_move_send_wizard.py` (whole file, 411 lines)
- Status: complete

## Ported
- `wizard/account_move_send_wizard.rs`: `AccountMoveSendWizard`
  (`account.move.send.wizard`, `models.TransientModel`) — `_name` with
  `_inherit = ['account.move.send', 'mail.composer.mixin']`, `_description`,
  the 20 fields (move_id, company_id, alerts, sending_methods,
  sending_method_checkboxes, display_attachments_widget, extra_edis,
  extra_edi_checkboxes, invoice_edi_format, pdf_report_id,
  available_pdf_report_ids, display_pdf_report_id, template_id, lang,
  mail_partner_ids, mail_attachments_widget, attachments_not_supported, model,
  res_ids, template_name), the registration of every Python method with its
  decorator metadata, `defs()`, and the shared dynamic-call helpers
  (`rec_ids_value`, `ids_of_value`, `m2o_id_value`, `call_value`, `call_recs`,
  `ret_object`, `or_empty_seq/object`, `py_or`, `concat_seq`, `req_key`,
  `move_data_key`, `get_lang`, `one2many_no_inverse`).
- `wizard/account_move_send_wizard/computes.rs`: the DEFAULTS
  (`default_get`), all COMPUTE METHODS (`_compute_alerts`,
  `_compute_sending_methods`, `_inverse_sending_methods`,
  `_compute_sending_method_checkboxes`, `_compute_display_attachments_widget`,
  `_compute_extra_edis`, `_inverse_extra_edis`, `_compute_extra_edi_checkboxes`,
  `_compute_invoice_edi_format`, `_compute_pdf_report_id`,
  `_compute_available_pdf_report_ids`, `_compute_display_pdf_report_id`,
  `_compute_template_id`, `_compute_lang`, `_compute_mail_partners`,
  `_compute_subject`, `_compute_body`, `_compute_mail_attachments_widget`,
  `_compute_res_ids`, `_compute_model`, `_compute_can_edit_body`,
  `_compute_render_model`, `_compute_attachments_not_supported`), the
  CONSTRAINS (`_check_move_id_constraints`), the HELPERS
  (`_get_selected_checkboxes`) and `_selection_invoice_edi_format` (the
  `selection=lambda` of `invoice_edi_format`).
- `wizard/account_move_send_wizard/actions.rs`: BUSINESS METHODS
  (`_get_sending_settings`, `_update_preferred_settings`), BUSINESS ACTIONS
  (`open_template_creation_wizard`, `create_mail_template`,
  `cancel_save_template`, `_action_download`, `action_send_and_print`).
- `wizard/account_move_send_wizard/tests.rs`: 32 tests (all running since
  2026-12-22, see below) on a no-database fixture (`Registry::init` +
  `Environment::new(Cursor::null(..), SUPERUSER_ID, ..)` + cached values),
  with stand-ins of the `account.move.send` helpers the wizard inherits
  (`_get_default_*`, `_is_applicable_*`, `_get_alerts`, `_check_move_constraints`,
  `_display_attachments_widget`, `_generate_and_send_invoices`), of
  `default_get`'s base and of `ir.default` / `ir.model.fields` /
  `res.lang` / `account.move._get_available_action_reports`, following the
  fixture patterns of the odoo-orm and base-partner-merge tests.

## Not ported (todo!() in code)
- `create_mail_template` — the return value `mail_compose_message._reopen(self, self.id, self.model, context=..)` (account_move_send_wizard.py:318): module-level helper of `mail/wizard/mail_compose_message.py:19`, owned by the mail compose wizard unit (not ported yet).
- `cancel_save_template` — same `_reopen` (account_move_send_wizard.py:325).
- `_selection_invoice_edi_format` — `todo!()` only in the branch where
  `res.partner.invoice_edi_format` carries a *method* selection; never the
  case in base account (the field is `selection=[]  # to extend`,
  account/models/partner.py:648).

## Dropped (no Rust equivalent needed)
- `from odoo.addons.mail.tools.parser import parse_res_ids` — unused import in
  the Python file.
- `_("Create a Mail Template")` — the translation call becomes the English
  text (translations are data in the port).

## Deviations from the Python behaviour
- `selection=lambda self: self.env['res.partner']._fields['invoice_edi_format'].selection`
  is ported as a registered `@api.model`-style method
  `_selection_invoice_edi_format` + `SelectionSpec::Method`, because a Python
  lambda cannot be carried in the model description (same pattern as
  `default=` lambdas per ORM_DESIGN §13).
- The `moves_data` / extra-EDI dicts are keyed by the move's record id
  (`move_data_key`, the database id as a string) instead of recordsets, and
  the `is_applicable` callables are carried as the *name of the method to
  call* — `Records` and closures cannot travel inside a `Value`. The
  `account.move.send` unit must resolve records and call methods against the
  same convention.
- Recordset parameters/assignments travel as ids through the dynamic calls
  (`pdf_report`, `mail_template`, `mail_partner_ids`, `attachments` of
  `_action_download`); an empty recordset gives `False` (the RPC shape).
- `wizard.mail_partner_ids = None`, `wizard.subject/body = None` are written
  as the falsy cache shapes (`False`), which is what Python's Char/relational
  cache conversion stores for `None`.
- A falsy Json value (`{}`, `[]`) reads back `False` on the port's Json cache
  (fields_misc.rs converts falsy values to `Null` → `False`), while Python
  keeps `{}`; truthy Json values are preserved as-is.
- The many2many `mail_partner_ids` leaves `relation`/`column1`/`column2` to
  the ORM defaults (`account_move_send_wizard_res_partner_rel`, columns
  `<table>_id`, filled by the registry setup like Python's
  fields_relational.py:1322).

## Dependencies added
- none (odoo, odoo-orm, odoo-tools were already declared; used
  `odoo_tools::mail::html_remove_xpath` and `odoo_tools::misc::LangInfo`).

## For the integrator
- The crate's wizard aggregator already declares `pub mod
  account_move_send_wizard;` and calls `defs()` — nothing to wire.
- Replace the two `_reopen` `todo!()`s with the mail composer helper once the
  mail wizard unit is ported (account_move_send_wizard.py:318 and :325).
- Cross-unit conventions this file relies on (the `account.move.send` unit
  must match them): `_get_alerts(moves_ids, moves_data)` and
  `_generate_and_send_invoices(moves_ids, **settings)` take move ids and
  dict-shaped kwargs whose move entries are keyed by `move_data_key(rec)`
  (the id string); `_get_all_extra_edis` returns `{'is_applicable': <method
  name string>, 'label': .., 'help': ..}` per EDI key.
- ORM gaps hit while testing (not this unit's files):
  - (fixed by the lead 2026-12-22) `fields_relational.rs::one2many_write_batch`
    required the inverse field even for a non-stored one2many, while Python
    branches on `store` (fields_relational.py:1052: the non-stored branch
    writes the cache only): the ORM now reads the inverse field on the stored
    branches only; `test_compute_available_pdf_report_ids` runs (32 passed).
  - `odoo_tools::misc::get_lang` is itself a `todo!()`; like the other
    account units (account_move_3/6/7, account_journal_dashboard) this file
    carries a local `get_lang(recs)` resolving the context lang → `en_US` →
    the built-in `en_US` data via `res.lang._get_data`.
## Integration pass (account-integration, 2026-12-23)
- The two `_reopen` todos stay (the mail composer wizard is another crate, in
  flight); the account.move.send conventions are unchanged.
