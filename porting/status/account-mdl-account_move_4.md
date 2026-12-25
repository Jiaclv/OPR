# account-mdl-account_move_4
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: `addons/account/models/account_move.py` lines 3082-4572
- Status: partial (all 56 symbols of the range are registered with their decorator metadata;
  every method whose body does not enter a context manager is fully ported; the bodies that
  must enter a `@contextmanager` carry `todo!()` at that entry point — see below — and the
  ported logic behind them runs as closure-taking `*_impl` functions)

## Ported
- `account_move_4.rs` (entry): the pure `_inherit = 'account.move'` extension
  (`ModelMeta::extending`), the registration of all 56 methods of the range in Python file
  order with their decorators (`@api.model` on `_get_default_read_fields` / `search_read` /
  `_set_links_to_new_tab`, `@api.model_create_multi` on `create`,
  `@api.ondelete(at_uninstall=False)` on the two unlink guards,
  `@api.depends('partner_id', 'date', 'state', 'move_type')` +
  `@api.depends_context('input_full_display_name')` on `_compute_display_name`), `defs()`.
  Shared helpers: `SyncContainer` (`Arc<Mutex<Records>>` — the mutable `container['records']`
  dicts of the Python sync methods), `SyncContainers` (`tax`/`invoice`/`misc`), `ret_value` /
  `ret_records`, `rec_ids_value_of` / `ids_of_value` / `m2o_id_of` / `origin_id_of`,
  `field_description_string` (`field._description_string(env)` without the translation layer).
- `account_move_4/catalog.rs` (L3082-3135): `_get_action_add_from_catalog_extra_context`
  (super call + `is_purchase_document` + `price_unit.get_digits(env)` through
  `fields_numeric::float_get_digits`), `_get_catalog_currency`, `_get_product_catalog_domain`
  (`Domain::condition`/`and_`, the legacy domain value round trip), `_is_readonly`,
  `_get_product_price_type`, `_has_sections`, `_is_eligible_for_early_payment_discount`
  (payment-term lines, the walrus `payment_terms[0].discount_date` comparison, the
  matched-debit/credit emptiness), `_early_payment_discount_move_types`.
- `account_move_4/sync_rounding.rs` (L3141-3303): `_synchronize_business_models`,
  `_recompute_cash_rounding_lines` (the two inner helpers `_compute_cash_rounding` /
  `_apply_cash_rounding` as async fns: the strategy switch, the biggest-tax-line pick, the
  loss/profit account search through `_check_company_domain`, the write-or-create),
  `_get_automatic_balancing_account`.
- `account_move_4/sync_stack.rs` (L3306-3386, L3825-3887): `update_containers` (the three
  filtered recordsets), `get_sync_stack_impl` (the eight `(seq, SyncStep)` entries with the
  fixed `_sync_dynamic_line` keys), `unbalanced_lines_impl` (`move_had_tax` map, the tax
  clearing, the "Automatic Balancing Line" zeroing and the `_get_unbalanced_moves`
  write-or-create), `rounding_lines_impl`, `sync_dynamic_line_needed_values_impl`
  (the frozendict merge of the monetary fields, the drop-when-zero rule, the
  `convert_to_cache` pass), `sync_dynamic_lines_impl` (the eight-level `ExitStack` nesting in
  the Python enter order 10..80, with the line-container block and the mid-stack
  `update_containers()`).
- `account_move_4/sync_tax.rs` (L3389-3691): `tax_lines_impl` (the three values-before maps
  keyed by record ids, the `round_from_tax_lines` decision tree including the
  changed-lines/manual-computation and `is_protected` checks, the
  `_get_rounded_base_and_tax_lines` / `_add_accounting_data_in_base_lines_tax_details` /
  `_prepare_tax_lines` dynamic calls, the non-deductible tax-line bookkeeping,
  `grouped_update` keyed by `(currency_id, frozendict)`), `non_deductible_base_lines_impl`
  (the `Counter` over the product-line 5-tuples and its subtraction, the
  `float_compare(..., precision_digits=4)` guard, the per-line and total non-deductible
  lines), the `get_base_lines` / `get_tax_lines` / tracked-fields helpers and
  `is_write_needed` (`convert_to_write` comparisons).
- `account_move_4/sync_dynamic_line.rs` (L3694-3823): `dynamic_line_impl` (`existing()` with
  the keyless-EPD retention rule, `needed()` through the registered
  `_sync_dynamic_line_needed_values`, `dirty()` (`*path, dirty_fname` split, the cogs filter,
  the truthy `filtered(dirty_fname)` and the `dirty_recs[dirty_fname] = False` assignment),
  the deleted-lines filtering, `before2after`, `filter_trivial`, the to_delete/to_create/
  to_write computation and the popitem pairing loop, the `clean_context` create),
  `invoice_sync_impl` (the commercial-partner propagation).
- `account_move_4/crud.rs` (L3889-4276 minus create/write): `_get_default_read_fields`
  (`fields_get(attributes=())` minus the weirdos), `read`, `search_read` (the default fields,
  the super calls with rebuilt arguments), `copy_data` (the cogs line filter, the
  `move_reverse_cancel` partner reset, the fiscal lock date +1 day, the inactive-journal
  removal), `copy` (+`_get_copy_message_content`: the chatter log through
  `_message_log_batch` with stringified ids), `check_move_sequence_chain`,
  `_get_unlink_logger_message` (the per-account balance breakdown), `_unlink_forbid_parts_of_chain`,
  `_unlink_account_audit_trail_except_once_post`, `unlink` (sequence gap bookkeeping, the
  `skip_invoice_sync`/`dynamic_unlink` context, `_logger.info` through the transcribed
  `LOGGER_NAME`), `_flush` (`env.field_dirty()` + `_recompute_model(['document_tax_mode'])`),
  `_compute_display_name`, `onchange` (the `invoice_line_ids`/`line_ids` snapshot filter).
- `account_move_4/write.rs` (L3950-4166): `_get_review_state_access_groups`,
  `_check_review_state_access` (the su/company fallbacks and the three AccessError cases),
  `_check_user_access`, `_sanitize_vals` (the `invoice_line_ids`→`line_ids` command merge, in
  place through the local impl; the registered form returns the dict), `_stolen_move`,
  `_get_protected_vals` (`registry.field_computed`), `create` (the posted-state guard, the
  stolen moves, the super create, the `env.protecting` of the computed fields, the
  `tax_totals` writes, `is_manually_modified = False`), `write` (the whole pre-validation
  loop: `_field_will_change_list`, the review-state bookkeeping, the integrity-hash guard,
  the two journal-change guards, the lock-date checks, the posted-readonly guard, the
  `sequence_override_regex` re.match; then `write_sync_body` / `write_protected_body`).
- `account_move_4/reconcile.rs` (L4282-4349): `_collect_tax_cash_basis_values` (the
  payment-term/tax/base triage, the single-currency guard, `is_fully_paid`).
- `account_move_4/sequence.rs` (L4355-4498): `_must_check_constrains_date_sequence`,
  `_get_last_sequence_domain` (the impl returning `SQL`: the candidate domain, the reference
  move search, `_deduce_sequence_number_reset` / `_make_regex_non_capturing` dynamic calls,
  the anti-regex construction from the transcribed `sequence.mixin` regexes, the
  refund/payment/self-billing conditions), `_get_sequence_date_info`,
  `_get_starting_sequence` (the sale/bank/cash/credit vs self-billing shapes, the R/P
  prefixes with the Python `and`/`or` precedence), `_get_sequence_date_range` (the
  fiscal-year ranges and the month truncation).
- Tests (15, all passing): the 56-name registration order and decorator flags, the pure
  extension meta, `_sync_dynamic_line_needed_values`' monetary merge and drop-when-zero
  (with a minimal `account.move`/`account.move.line` registry and `Environment::detached`),
  the Counter helpers, the frozendict equality helpers, `month_days`
  (`calendar.monthrange`), `zfill`/`tail` (`str.zfill` / `s[-21:]`), the ids round trips,
  `field_description_string`, the server-date parsing, the logger name.

## Not ported (todo!() in code)
- Seven `@contextmanager` methods are registered with `todo!()` bodies — the enter/yield/exit
  protocol has no representation in the `method!` calling convention (a `yield` cannot cross
  a dynamic `call`); the ported logic runs as the closure-taking impl functions, used by the
  in-unit callers:
  - `_sync_unbalanced_lines` (account_move.py:3306 → `sync_stack::unbalanced_lines_impl`),
  - `_sync_rounding_lines` (account_move.py:3349 → `sync_stack::rounding_lines_impl`),
  - `_sync_tax_lines` (account_move.py:3389 → `sync_tax::tax_lines_impl`),
  - `_sync_non_deductible_base_lines` (account_move.py:3600 →
    `sync_tax::non_deductible_base_lines_impl`),
  - `_sync_dynamic_line` (account_move.py:3694 → `sync_dynamic_line::dynamic_line_impl`),
  - `_sync_invoice` (account_move.py:3801 → `sync_dynamic_line::invoice_sync_impl`),
  - `_sync_dynamic_lines` (account_move.py:3870 → `sync_stack::sync_dynamic_lines_impl`).
- `_get_sync_stack` (account_move.py:3825) — returns `(stack of context managers,
  update_containers closure)`, neither travels through a `Ret`; the logic is
  `get_sync_stack_impl` (+ the `update_containers` fn), used by `sync_dynamic_lines_impl`.
- `create` (account_move.py:4024) and `write` (account_move.py:4126) — the with-blocks open
  on `_check_balanced` (account_move.py:2969, a `@contextmanager` of unit
  account-mdl-account_move_3): `todo!` at those two entry points, inside the
  `env.protecting` scope the port can enter; the rest of the bodies is
  unreachable-but-compiled behind the todo and reassembled by the integrator.
- `_sync_dynamic_lines`' impl (account_move.py:3871) — enters `_disable_recursion`
  (account_move.py:8007, `@contextmanager` of unit account-mdl-account_move_7): `todo!`;
  the `if disabled: yield; return` early exit depends on it.
- `_sync_dynamic_lines`' impl (account_move.py:3884) — enters
  `account.move.line._sync_invoice` (account_move_line.py:2137, `@contextmanager` of unit
  account-mdl-account_move_line/…_2): `todo!`; the
  `line_container['records'] = self.line_ids` reassignment and the mid-stack
  `update_containers()` follow it.
- `_get_sequence_date_range` impl (account_move.py:4473) — the resets the account module
  does not override call `super()._get_sequence_date_range(reset)` (sequence.mixin, unit
  account-mdl-res_currency): `todo!` on that branch; the `year_range`/`year_range_month`
  branches are fully ported.
- `_get_invoice_reference_euro_invoice` (account_move.py:4513) and
  `_get_invoice_reference_euro_partner` (account_move.py:4531) — the final
  `format_structured_reference_iso(...)` call: the helper lives in
  `account/tools/structured_reference.py`, which has no porting unit, and depends on the
  third-party `python-stdnum` (ISO 11649 mod-97-10 check digits). The number to format is
  computed and carried in the todo text.
- `_set_links_to_new_tab` (account_move.py:4180) — `lxml.html` (`html.fromstring`/`xpath`/
  `tostring`): no HTML-parser dependency in the workspace; the non-(str/bytes) passthrough
  is ported before the todo.
- (done 2026-12-22, the lead) `_recompute_cash_rounding_lines` (account_move.py:3234) — the
  `RedirectWarning` raise uses `OdooError::RedirectWarning { message, action, button_text, additional_context }`.

## Dropped (no Rust equivalent needed)
- The module-level `import` block of the Python file.
- The dead `if not self.env.context.get('force_delete'): pass` of
  `_get_unlink_logger_message` (account_move.py:4190-4191) — a no-op statement.

## Deviations from the Python behaviour
- `container = {'records': ...}` dicts are shared mutable recordsets
  (`SyncContainer = Arc<Mutex<Records>>`); the context managers clone the records out under
  the lock and never hold the guard across an `await`, so a body that reassigns
  `container['records']` (account_move.py:4031) is seen by the post-yield parts.
- Recordsets travel through dynamic calls as ids (contract §13): the `currency` argument of
  `_is_eligible_for_early_payment_discount` and the `'record'` entries of the tax results
  are browsed back on their model; `_collect_tax_cash_basis_values` returns its dict with
  ids (`move`, the `to_process_lines` line ids, `currency`) instead of recordsets;
  `_message_log_batch`'s `bodies` dict is keyed by the stringified record ids.
- `_sync_dynamic_line_needed_values` returns the needed-values map as a list of
  `[frozendict, values]` pairs (Python keys a dict by frozendicts, which cannot be `Value`
  map keys) — the shape unit account-mdl-account_move_3 already expects.
- `_get_sequence_date_range` always returns the 4-tuple `(date_start, date_end,
  forced_year_start, forced_year_end)` (Python returns 2-tuple/4-tuple mixed; the mixin's
  callers unpack with `*_`), with the forced years as year integers and `None` for the
  `year_range` reset, like the Python returns.
- `write` calls the local `sanitize_vals_impl` for the in-place dict mutation (a dynamic
  call cannot mutate the caller's dict back); the registered `_sanitize_vals` still exists
  and returns the dict, so dynamic callers keep the Python contract.
- `getattr(self, '_get_invoice_reference_<model>_<type>', None)` is resolved through
  `class().method_chain(name)` (None → the Python UserError).
- (corrected 2026-12-22) `RedirectWarning` is `OdooError::RedirectWarning`; unit
  account-mdl-account_move_3's `_onchange_partner_id` can use it too.
- `_()` / `self.env._(...)` keep the English source text (translations are data in the
  port); float interpolations (`amount_total`, balances) use `py_float_repr` for the Python
  `str(float)` shape.
- `re.match` is the regex crate with an explicit `start() == 0` anchor; an invalid journal
  regex raises the internal `re.error` like Python.
- `move.id` / `partner.id` of not-yet-saved records travel as the `__new_id__` object
  (`Id::to_value`) and `self.id or self._origin.id` falls back to `NewId.origin`.
- `filtered('tax_repartition_line_id')` / `filtered(dirty_fname)` map to
  `filtered_field` (the truthy field filter), like Python's string-form `filtered`.
- Missing keys of the Python dict reads (`vals['line_ids']`, `values[fname]`,
  `max()` of an empty sequence) raise internal errors carrying the Python
  `KeyError`/`ValueError` messages; the date comparisons against a falsy operand raise the
  internal `TypeError` message.
- `env.company()` / `compute_fiscalyear_dates` are awaited (async field access of the port);
  `fields.Date.context_today` maps to `fields_temporal::date_context_today`.

## Dependencies added
- None (`regex`, `chrono`, `serde_json` were already in the crate's dependency table;
  `odoo_tools::float_utils::float_compare`, `odoo_tools::date_utils::get_month`,
  `odoo_tools::misc::clean_context`, `odoo_tools::sql::SQL` are used from odoo-tools).

## For the integrator
- Point the local transcriptions back to their owners once the units are merged:
  - `crud::LOGGER_NAME` → `account_move::LOGGER_NAME` (unit account-mdl-account_move);
  - `sequence.rs`'s `SEQUENCE_MIXIN_MONTHLY_REGEX` / `SEQUENCE_MIXIN_YEARLY_REGEX` and the
    journal-override helpers (`sequence_monthly_regex` / `sequence_yearly_regex`) → the
    `sequence.mixin` definitions (unit account-mdl-res_currency) and the
    `_sequence_*_regex` properties (account_move.py:93-111, unit
    account-mdl-account_move_2).
- The registered `_get_last_sequence_domain` is a `todo!` (a `SQL` cannot travel in a
  `Ret`); its callers (`sequence.mixin._get_last_sequence`, unit account-mdl-res_currency)
  need the same closure-taking/impl treatment — the logic is
  `sequence::get_last_sequence_domain_impl`.
- The `todo!()` wiring list, once the context managers are representable across the dynamic
  call boundary: `_check_balanced` (unit account-mdl-account_move_3) for `create`/`write`;
  `_disable_recursion` (unit account-mdl-account_move_7) and
  `account.move.line._sync_invoice` (unit account-mdl-account_move_line*) for
  `sync_dynamic_lines_impl`; `sequence.mixin._get_sequence_date_range` (unit
  account-mdl-res_currency) for `_get_sequence_date_range`; the seven registered
  contextmanager methods above stay as `todo!` stubs for the other-unit callers
  (account_move.py:2725 and 5133/6752, account_move_line.py:2191/2315/2420/3200 — the
  sibling units already left matching todos).
- The seven `*_impl` functions and `get_sync_stack_impl` / `update_containers` are the
  reassembly points: a `with mgr(ctx): body` becomes `mgr_impl(recs, …, ctx, body-future)`,
  and `sync_dynamic_lines_impl` already nests the whole stack in the Python enter order.
- Cross-unit contracts this unit relies on (already honoured by the siblings):
  - `_get_unbalanced_moves` (unit account-mdl-account_move_3) reads
    `container['records']` as ids;
  - `_get_rounded_base_and_tax_lines` (unit account-mdl-account_move_5),
    `_add_accounting_data_in_base_lines_tax_details` and `_prepare_tax_lines` (tax units)
    exchange the base-line dicts through `Value`s — the in-place mutation of
    `_add_accounting_data_in_base_lines_tax_details` does not travel through the copy, the
    two calls have to be reconciled (flagged in the code);
  - `_get_move_display_name`, `_hash_moves`, `_get_integrity_hash_fields` (unit _5),
    `_field_will_change_list`, `_update_sequence_made_gap` (units _6/_7),
    `_compute_name` (unit _2), `_check_fiscal_lock_dates`/`_get_unbalanced_moves`
    (unit _3), `remove_move_reconcile`/`_check_tax_lock_date`/`_check_constrains_account_id_journal_id`
    (account.move.line units) are called dynamically and need their registrations.
- `AccountMove4` (`models/account_move_4.rs` + `account_move_4/` submodules) is already
  wired into `models.rs` (`pub mod account_move_4;` + `defs()`).
## Integration pass (account-integration, 2026-12-23)
- `create`/`write` now wrap their sync bodies in
  `account_move_3::checks::check_balanced_impl` around
  `sync_stack::sync_dynamic_lines_impl`, in the Python `with` nesting.
- `sync_dynamic_lines_impl` is implemented: the `_disable_recursion('skip_invoice_sync')`
  guard (account_move_7 tooling) wraps the eight-step stack, and the innermost
  `account.move.line._sync_invoice` runs through
  `account_move_line_2::crud_write::sync_invoice_impl` (closure form), with the
  `line_container['records']` reassignment of the Python body.
- The five `@property _sequence_*_regex` overrides and `_sequence_index` are
  registered on `account.move` (account_move.py:89-111); the regexes fall back
  on `super()` (the sequence.mixin port) after the journal override check.
- `_get_last_sequence_domain` returns the `[sql, params]` wire form
  (`SQL::sql_tuple()`), the convention the mixin's `_get_last_sequence` reader
  parses; `_get_sequence_date_range` falls back on
  `res_currency::sequence_methods::sequence_date_range_mixin_impl`.
- `crud.rs::LOGGER_NAME` re-exported from `account_move.rs`.
- Still `todo!`: `_set_links_to_new_tab` (lxml.html), the registered
  contextmanager bodies (contract Â§13), `_get_edi_creation` callers in this
  unit are none.
