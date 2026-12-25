# account-wiz-account_automatic_entry_wizard
- Crate: odoo_addon_account (`crates/addons/account`, wired by the integrator
  through `src/wizard.rs` — `pub mod account_automatic_entry_wizard;` +
  `defs()`)
- Source: `addons/account/wizard/account_automatic_entry_wizard.py` (553),
  `account_autopost_bills_wizard.py` (22), `account_mail_compose_message_wizard.py`
  (16), `account_merge_wizard.py` (367), `account_move_reversal.py` (210),
  `account_move_send_batch_wizard.py` (143)
- Status: complete

## Ported
- `wizard/account_automatic_entry_wizard.rs`: the unit root — the seven
  `ModelDef`s in the order of the Python files (`AccountAutomaticEntryWizard`,
  `AccountAutopostBillsWizard`, `MailComposeMessage`, `AccountMergeWizard`,
  `AccountMergeWizardLine`, `AccountMoveReversal`,
  `AccountMoveSendBatchWizard`) with every field (types, labels, domains,
  `check_company`, `related`, computes/inverses, `currency_field`,
  `_check_company_auto`, the merge line `_order`) and the registration of
  every Python method with its decorator metadata (`@api.model`,
  `@api.depends`, `@api.constrains`), the `date` defaults as
  `_default_date` / `_default_reversal_date` methods, `defs()`, and the
  shared dynamic-call/string-formatting helpers (`ret_value`, `ret_opt_value`,
  `ret_object`, `rec_ids_value_of`, `ids_of_value`, `ids_list_value_of`,
  `m2o_id_value`, `call_recs`, `py_or`, `py_and`, `unique_recs`, `key_string`,
  `json_dumps`/`json_loads`, `format_braces`, `percent_substitute`,
  `percent_substitute_pos`, `html_escape_str`, `currency_round/is_zero/_convert`,
  `move_data_key`, `command_set/link/clear/create`).
- `wizard/account_automatic_entry_wizard/automatic_entry.rs`: part 1 of
  `account_automatic_entry_wizard.py` — the `date` default, the six
  computes/inverses on the company (`expense/revenue_accrual_account`,
  `journal_id`), `_constraint_percentage`, `_compute_total_amount`,
  `_compute_percentage`, `_compute_account_type`, `_compute_lock_date_message`,
  `_compute_display_currency_helper`, `_check_date` and the full `default_get`
  (the active-journal-items guard, the posted/reconciled/root-company checks,
  the `allowed_actions` set built from the field selection with
  `default_action` and the account-type `discard`).
- `wizard/account_automatic_entry_wizard/automatic_entry_actions.rs`: part 2 —
  the transfer utils (`_get_cut_off_label_format`, `_format_move_link`,
  `_format_strings`, `_format_new_transfer_move_log`,
  `_format_transfer_source_log`), the move-dict builders
  (`_get_move_dict_vals_change_account` with the counterpart grouping, the
  analytic-distribution prorata and the lowest-child-company search;
  `_get_move_line_dict_vals_change_period`; `_get_lock_safe_date`;
  `_get_move_dict_vals_change_period` with the `odoo.tools.groupby`
  first-appearance grouping and the `"new_date"` move first),
  `_compute_move_data` / `_compute_preview_move_data` (the JSON of the
  previewer columns) and the `do_action` flow (`_do_action_change_period`:
  create + `_post`, the mirror-line grouping for `_reconcile_plan`, the
  Markup chatter bodies, the Generated Entries action;
  `_do_action_change_account`: create + `_post`, the per-(partner, currency,
  account) reconcile, the per-move transfer logs, the Transfer action).
- `wizard/account_automatic_entry_wizard/merge_wizard.rs`:
  `account_merge_wizard.py` — `default_get` (Command.set of the active ids,
  the ≥2-accounts and model guards), `_get_grouping_key`,
  `_compute_wizard_line_ids` (the section/account lines with the running
  `sequence`), `_compute_disable_merge_button`, `_get_window_action`,
  `action_merge`, `_check_access_rights` and the SQL `_action_merge` (the
  `code_store` dump + flush, `_update_foreign_keys_generic` /
  `_update_reference_fields_generic` through the
  `base.partner.merge.automatic.wizard`, the translated-name JSON merge, the
  DELETE + `invalidate_ormcache`, the `code_store` UPDATE, the `company_ids`
  write and `env.add_to_compute(tag_ids)`), and
  `AccountMergeWizardLine` — `_compute_account_has_hashed_entries` (the
  `_search(..., bypass_access=True)` + `query.select(SQL('DISTINCT ...'))`
  query), `_compute_info`, `_get_group_name`,
  `_apply_different_companies_constraint`, `_apply_hashed_moves_constraint`.
- `wizard/account_automatic_entry_wizard/move_reversal.rs`:
  `account_move_reversal.py` — `_compute_journal_id`,
  `_compute_available_journal_ids` (`_check_company_domain` + the type
  filter), `_check_journal_type`, `default_get`, `_compute_from_moves`,
  `_prepare_default_reversal`, `reverse_moves` (the cancel/auto-post batches,
  `_reverse_moves`, `_compute_partner_bank_id`, `_message_log_batch` bodies,
  the `is_modify` copy_data/create path with the `display_type` filter, the
  `new_move_ids` write and the action dict), `refund_moves`, `modify_moves`,
  `_modify_default_reverse_values` (the vendor-attachment copy + link).
- `wizard/account_automatic_entry_wizard/send_batch.rs`:
  `account_move_send_batch_wizard.py` — `default_get` (Command.set of the
  active ids), `_compute_summary_data` (the per-method/EDI counters, labels
  and per-move infos over the inherited `_get_*` helpers),
  `_compute_alerts` (the `moves_data` dict keyed by move id),
  `_check_move_ids_constraints`, `action_send_and_print` (the danger alerts,
  the synchronous branch, the cron check with the `RedirectWarning` /
  `UserError`, the `sending_data` write, `_trigger` and the notification).
- `wizard/account_automatic_entry_wizard/tests.rs` + `tests_wizards.rs`:
  36 tests (18 + 18) on a no-database fixture (`Registry::init` +
  `Environment::new(Cursor::null(..), SUPERUSER_ID, ..)`): the defs/meta/field
  lists, the `str.format` / `% dict` / `escape` helpers, the JSON round trip
  and the canonical keys, the amount/percentage/account-type computes, the
  company computes and inverses, `_constraint_percentage`, the three
  `default_get` suites, the change-period line/move dicts, the change-account
  move dict with the prorated analytic distribution, the transfer logs, the
  merge grouping/disable/group-name/constraints, the autopost buttons, the
  mail-compose attachment compute (both branches), the reversal
  computes/default_get/reverse_moves/_prepare/_modify, and the batch
  summary/alerts/constraints/synchronous sending.

## Not ported (todo!() in code)
- None. Every Python symbol is expressed; the calls into other units go
  through `recs.call(...)` / `recs.model(..).call(..)` (see "For the
  integrator" for the serialization contracts they rely on).

## Dropped (no Rust equivalent needed)
- `markupsafe.Markup` — the port carries the HTML in plain strings; the
  escaping that `Markup % dict` applies to plain-string values is done at the
  substitution sites by `html_escape_str`, and `Markup(...)` wrappers are
  dropped (the consumers treat the body as HTML text either way).
- `collections.defaultdict` / `odoo.tools.frozendict` — insertion-ordered
  `Vec<(String, T)>` maps (`slot`/`object_slot`) and the canonical JSON of the
  key values (`key_string`); dict keys that were recordsets become id strings.
- `import json` — `serde_json` (`json_dumps`/`json_loads` of the `Value`s).

## Deviations from the Python behaviour
- The Python string-formatting machinery is expressed by three local helpers
  with the exact subset the templates use: `format_braces` (`str.format` with
  named fields; `KeyError` on an unknown placeholder),
  `percent_substitute`/`percent_substitute_pos` (`%(name)s` / `%s` / `%%`).
  The `%%` of the "cancelling/postponing/Adjusting Entry" templates is left
  as-is by `str.format` exactly as in Python — the messages carry a literal
  `%%` (a cosmetic quirk of the source, preserved faithfully).
- Python dicts keyed by recordsets (`counterpart_balances`,
  `grouped_source_lines`, `acc_transfer_per_move`, `moves_data`,
  `account_belonging_to_company`, the `grouped` keys) are keyed by the
  canonical JSON string of the record ids (`key_string`). The `grouping_key`
  Char of the merge lines stores that string where Python stores
  `str(tuple)` — an identity token only (its consumers compare and group).
- Python's `mapped` keeps duplicates (`sum` of recordsets); the port keeps
  the duplicates where the count/iteration matters — the
  `len(source_accounts) == 1` label, the `for move in self.move_line_ids.move_id`
  loop and `adjusting_entry_origin_move_ids` read the per-line id list — and
  uses the ORM's deduplicating `mapped_recs` at the plain union sites.
- `unique_recs` (unit-local): the port's `Records::recs` keeps duplicates on a
  multi many2one read where Python's `convert_to_record_multi` dedups; the
  reads whose Python checks `len(...)` (`move_ids.company_id`,
  `move_ids.currency_id`, `accounts.company_ids`) go through it.
- `allowed_actions.pop()` — Python `set.pop` is hash-arbitrary; the port pops
  the last key of the field's selection order (both actions are allowed only
  when every line shares one account type and no `default_action` is given).
- `_action_merge`'s `SQL(..., to_flush=accounts._fields['code_store'])` is
  expressed as an explicit `flush_model(Some(&["code_store"]))` before
  `env.execute_query` (the port's SQL wrapper carries no `to_flush`
  metadata); the queries keep the Python text and the `%(name)s` parameters.
- `env._(...)` translations → the English source term with `%`-substitution
  (translations are data; `with_context(lang=...)` has no effect on it).
- `json.dumps` → compact JSON (`serde_json::to_string`); the consumers
  (`json.loads` and the previewer) only parse the text back.
- `_format_strings`' `debit_credit` is the empty string when `amount` is None
  (Python binds `None`; no template of this file uses the placeholder without
  an amount).
- Writing an x2many on a NEW record stores the linked ids as new ids wrapping
  the origin id (the ORM's `align_new_id`), where Python's assignment keeps
  the real ids; the tests assert through `origin_ids()`.
- The `date` defaults are registered `_default_*` methods (`default=lambda
  self: fields.Date.context_today(self)` / `default=fields.Date.context_today`),
  like the other account wizard units.

## Dependencies added
- None (odoo, odoo-orm, odoo-tools, serde_json, chrono were already declared;
  `indexmap` is not used directly — the insertion-ordered maps are
  `Vec<(String, T)>`).

## For the integrator
- The crate's wizard aggregator already declares
  `pub mod account_automatic_entry_wizard;` and calls `defs()`; `defs()` now
  returns the seven classes (it returned an empty `Vec` before). Nothing to
  wire beyond that.
- Cross-unit contracts this file relies on (all dynamic, their ports must
  honour the shapes):
  - `account.automatic.entry.wizard`: `account.move._get_lock_date_message(date,
    False)`, `_get_violated_lock_dates(date, False)` (falsy → no message),
    `_get_accounting_date(date, False)` (on a `new()` reference move),
    `_move_dict_to_preview_vals(move_dict, currency_id)`,
    `is_invoice(include_receipts=True)`, `message_post(body=...)`, `_post()`;
    `account.move.line._reconcile_plan(plans)` — the plans travel as a list of
    id lists (a recordset cannot travel in a `Value`); `reconcile()`;
    `mail.thread._get_html_link()` (ensure_one — an empty accrual move errors,
    as in Python); `res.company._format_lock_dates(violated_lock_dates)`;
    `res.currency._convert/round/is_zero`; `odoo_orm::lang::{format_lang,
    format_date}` for the chatter amounts and dates.
  - `account.move.send.batch.wizard` (the `account.move.send` mixin unit must
    match the shapes): `_get_all_extra_edis()` → `{key: {'label': .., ..}}`;
    `_get_default_extra_edis(move_ids)` → list of keys;
    `_get_default_sending_methods(move_ids)` → list;
    `_get_default_invoice_edi_format(move_ids, sending_methods=[...])`;
    `_get_applicable_sending_methods(move_ids, lightweight_settings)` (the
    settings dict carries `sending_methods`, `extra_edis`,
    `invoice_edi_format`, and `mail_partner_ids` as ids when email applies);
    `_get_alerts(moves_ids, moves_data)` — `moves_data` keyed by
    `move_data_key(move)` (the id string, as in the single-send wizard unit);
    `_check_move_constraints(move_ids)`; `_raise_danger_alerts(alerts)`;
    `_generate_and_send_invoices(move_ids, allow_fallback_pdf=...)` on the
    `account.move.send` model; the `sending_data` Json write on the moves;
    `ir.cron._trigger()`; `res.users.has_group('base.group_system')`;
    `env.ref('account.ir_cron_account_move_send')` (the `RedirectWarning`
    carries the cron action dict).
  - `account.merge.wizard`: `base.partner.merge.automatic.wizard.new()` /
    `_update_foreign_keys_generic('account.account', accounts_to_remove,
    account_to_merge_into)` / `_update_reference_fields_generic(...)`
    (unit base-partner-merge) — the account recordsets travel as ids;
    `env.ref('account.account_merge_wizard_form')` and
    `env.ref('account.view_move_tree')` through `env.ref_`;
    `selection_description_selection` resolves the `account.account.account_type`
    labels through `ir.model.fields.get_field_selection`.
  - `account.move.reversal`: `account.move._reverse_moves(default_values_list,
    cancel=...)` (the vals carry the recordset fields as ids/commands);
    `_message_log_batch(bodies=...)` — the bodies dict is keyed by the move id
    as a string (the port's `Value` object keys); `_compute_partner_bank_id()`
    invoked as a method; `_get_html_link(title=...)`; `copy_data(default)`;
    `ir.attachment.copy({...})`; `account.journal._check_company_domain(company)`
    returns the domain value spliced into the search domain.
  - `mail.compose.message` extension: the inherited
    `_compute_attachment_ids` (super) and `_evaluate_res_ids()` of the mail
    unit; the `attachment_ids` m2m assignment writes the concatenated id list.
  - `account.autopost.bills.wizard`: the `res.partner.autopost_bills`
    selection write.
- ORM gaps hit while testing (not this unit's files):
  - `Field._update_inverse` of an inverse o2m (models.py:5573) is a `todo!` in
    fields_relational.rs: creating a new record through `new(vals)` with an
    m2o set whose inverse o2m exists on the comodel panics (hit with a new
    `account.merge.wizard.line` carrying `wizard_id`); the tests cache such
    m2o values through `Cache::set` instead. Any fixture doing the same will
    hit it.
  - `Records::recs` does not deduplicate a multi many2one read (Python's
    `convert_to_record_multi` returns the union without duplicates); the port
    works around it locally with `unique_recs` — consider deduplicating in
    the ORM.
  - The x2many write on a NEW record stores the linked Db ids as
    `NewId(origin=..)` in the cache (fields_relational `align_new_id`),
    unlike Python's real-id assignment; consumers reading the cache of a new
    record must map the origins back.
- Unit-crate scratch note: mid-session the unit's generated `deps/odoo-http`
  snapshot was stale against a parallel change of `crates/core/odoo` (the new
  `OdooError::UnlinkBlockedError` broke the snapshot's dispatcher match,
  E0004) and every `u.cmd` run failed on the dependency. I refreshed the
  stale snapshot files of THIS unit's scratch crate from the committed
  sources (what the regeneration copies) to keep verifying; the lead's
  regeneration at HEAD b424f09b has since superseded it — nothing to do, just
  be aware a regeneration may be needed whenever `crates/core/*` move ahead
  of the snapshots.

## Verification
- `u.cmd account-wiz-account_automatic_entry_wizard check` → Finished, zero
  errors, zero warnings.
- `u.cmd account-wiz-account_automatic_entry_wizard test` → `test result: ok.
  36 passed; 0 failed; 0 ignored` (+ the empty doc-test harness), zero
  errors, zero warnings. No test needs PostgreSQL (the SQL-bearing paths —
  `_action_merge`, `env.ref`, the `_do_action_*` creates — are compile-checked
  and documented above; the Python test suites of these wizards are
  `TransactionCase`s needing a database).
## Integration pass (account-integration, 2026-12-23)
- Nothing to wire beyond the aggregator (already in place); the dynamic
  cross-unit calls keep their documented shapes in the composed registry.
