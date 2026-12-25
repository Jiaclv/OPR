# account-mdl-account_move_6
- Crate: odoo-addon-account (`crates/addons/account`)
- Source: addons/account/models/account_move.py L6056-7468 — the tail of the
  `AccountMove` class: a pure `_inherit = 'account.move'` extension block
  (no field of its own; every `def` in the range)
- Status: partial (85/85 symbols registered and structured; 4 bodies are
  `todo!()` on dependencies listed below)

## Ported
- `models/account_move_6.rs`: the `AccountMovePart6` `ModelDef`
  (`ModelMeta::extending(&["account.move"])`, empty `fields()`, all 85 methods
  registered in Python order with their `@api.model` flags) + `defs()` + the
  unit tests (15 `#[test]`/`#[tokio::test]`: pure-extension meta, no fields,
  registration order/length/uniqueness, `@api.model` flags, the sale/purchase/
  invoice/inbound/outbound type tables and predicates exercised on a fixture
  `account.move` class (`Registry::init` + `Environment::detached` +
  `new_record`), `_get_sequence_suffix` on `/`-and-empty names, the
  sequence-mixin dynamic-call dependency, `_get_fields_to_detach`).
- `models/account_move_6/util.rs`: the shared helpers — `db_id`/`ids_param`/
  `ids_tuple_param`/`id_value`/`rec_ids_value` (ids as `Value`s), `into_value`/
  `ret_value`/`ret_object`/`recs_of_value`/`into_recs`/`call_value`/
  `call_object`/`call_bool` (dynamic-call shorthands), `get_lang`/
  `currency_info`/`format_lang_with_currency` (`formatLang`) /
  `format_date_value`/`format_date_naive` (`format_date`), `date_of_value`,
  `float_or_zero`.
- `models/account_move_6/cogs.rs` (L6056-6230): `_create_cogs_lines`,
  `_get_cogs_common_vals`, `_get_cogs_lines_vals` (the `cogs_origin_line_id` /
  `cogs_invoice_line_ids` context keys, `decimal.precision.precision_get`,
  `grouped_field` + canonical-JSON lookup standing for the recordset-keyed
  dict, `float_is_zero`), `_get_price_difference_lines_vals`
  (`map_account`, `_get_price_diff_account`, `currency.round` via dynamic
  call), `_update_qty_available`, `_update_standard_price` (the
  `sudo().with_company().qty_available +=` / `_update_standard_price`
  product writes).
- `models/account_move_6/post.rs` (L6232-6617): `_post` in full (access
  check, `skip_is_manually_modified`, the validation-message set → `Vec` +
  dedup, quick-edit total, archived/untrusted partner bank with the
  `RedirectWarning` raise, negative total, missing partner, invoice-date
  default under `env.protecting([_fields['invoice_currency_rate']], invoice)`
  vs the `nullcontext()` branch, per-move checks, archived analytic accounts,
  soft posting of future moves with `message_post`, lock-date
  re-dating, `_create_analytic_lines`, `_copy_recurring_entries`,
  wrong-partner lines, draft reverse moves, `account_ids_to_reconcile`, the
  matched debit/credit partials loop (incl. the stale `move` binding, see
  Deviations), `state='posted'` write, `_update_standard_price` /
  `_update_qty_available`, `_create_cogs_lines`, the
  `group_partial_purchase_deductibility` `Command.link`, the non-deductible
  line names, the reconciliation plan (`grouped` on the
  (account, currency, tax_line) tuple), `_reconcile_plan` /
  `_reconcile_marked`, the customer/supplier rank counts (dict insertion
  order via `Vec`), `_invoice_paid_hook`, returns `to_post`);
  `_set_next_made_sequence_gap` (deprecated note), `_get_sequence_suffix`,
  `_update_sequence_made_gap` (the `suffix_pairs`/`ARRAY(...)` SQL kept
  verbatim, spliced through `SQL::format` with the composed
  `SQL(", ").join(...)`; the `browse()` sudo closure; the p1/p2 · n1/n2
  unpacking of the 2-record recordsets into singletons;
  `journal_id.invalidate_recordset(['has_sequence_holes'])`).
- `models/account_move_6/bills.rs` (L6619-6682): `_find_and_set_purchase_orders`
  (hook, body empty like Python), `_link_bill_origin_to_purchase_orders`
  (`re.findall(r"[^,\s]+")` via `regex`), `_autopost_bill`,
  `_show_autopost_bills_wizard` (the lazy-`or` condition chain, the
  `create_date DESC limit 10` search, the wizard create + action dict).
- `models/account_move_6/actions.rs` (L6684-7001): `open_payments`,
  `open_reconcile_view`, `action_open_exchange_items` (`@api.model`),
  `action_open_business_doc`, `action_update_fpos_values` (body up to the
  `with` block — see Not ported), `open_created_caba_entries`,
  `open_adjusting_entries`, `open_adjusting_entry_origin_moves`,
  `open_journal_items`, `action_open_reversal_moves`,
  `action_open_reversed_entry`, `action_switch_move_type`
  (`split('_')` → `split_once`, `Command.update` of the product lines with
  `_reverse_quantity_base_line_extra_tax_data`), `get_currency_rate`,
  `refresh_invoice_currency_rate`, `action_register_payment`,
  `action_force_register_payment`, `action_duplicate`, `action_send_and_print`,
  `action_invoice_sent`, `action_invoice_download_pdf`,
  `action_move_download_all`, `action_print_pdf`, `preview_invoice`,
  `action_reverse`, `action_post` (the abnormal-warning wizard with
  `Command.set`, `_post(soft=False)`, `_show_autopost_bills_wizard`, the
  opening-move check, returns `False`), `_get_moves_requiring_confirmation`,
  `action_validate_moves_with_confirmation`.
- `models/account_move_6/reconcile.rs` (L7003-7034):
  `js_assign_outstanding_line`, `js_remove_outstanding_partial`,
  `_remove_reconciliation_between_moves`, `set_moves_checked`.
- `models/account_move_6/draft.rs` (L7036-7223): `_is_draft_disabled`,
  `button_draft` (incl. the empty `protecting` of
  `_get_protected_vals({}, self)`, see Deviations),
  `action_reset_selected_to_draft` (the per-move `try`/`except UserError` and
  the `_bus_send('account_notification', ...)`), `_get_fields_to_detach`,
  `_should_detach_attachments`, `_detach_attachments`
  (`os.path.splitext` → `Path::file_stem`/`extension`),
  `_unlink_next_draft_auto_post_moves` (the `JOIN LATERAL` SQL verbatim),
  `_check_draftable` (`IN %s` tuple SQL), `button_hash`,
  `button_request_cancel`, `button_cancel`, `action_toggle_block_payment`
  (`env.add_to_compute(_fields['payment_state'], self)`),
  `action_activate_currency`, `action_delete_duplicates`.
- `models/account_move_6/mail.rs` (L7225-7295): `_reset_fields_for_reload`
  (todo, see below), `action_reload_imported_data` (the
  `_to_files_data`/`_unwrap_attachments`/`_group_files_data_into_groups_of_mixed_types`/
  `_extend_with_attachments` mixin calls, `except Exception` →
  `_logger.warning` via `odoo::logging::Logger` + `UserError`), `_get_mail_template`,
  `_notify_get_recipients_groups` (super call + the `additional_intended_recipient`
  group prep — todo, see below), `_get_report_base_filename`.
- `models/account_move_6/cron.rs` (L7297-7357): `_autopost_draft_entries`
  (batch post, `except UserError` → one-by-one with
  `try_lock_for_update().filtered_domain(domain)`, `ir.cron._commit_progress` /
  `_rollback_progress`), `_cron_account_move_send` (`@api.model`).
- `models/account_move_6/helpers.rs` (L7359-7468): `_get_available_action_reports`
  (`ast.literal_eval` → `safe_eval::const_eval`), `_is_action_report_available`
  (`assert len(action_report) == 1` → internal error, the bool-XOR filter),
  `_get_suitable_journal_ids`, `_get_invoice_filter_type_domain`,
  `get_invoice_types`, `is_invoice`, `is_entry`, `is_receipt`,
  `get_sale_types`, `is_sale_document`, `get_purchase_types`,
  `is_purchase_document`, `get_inbound_types`, `is_inbound`,
  `get_outbound_types`, `is_outbound`, `is_refund`,
  `_get_action_with_base_document_layout_configurator`,
  `_get_installments_data`.

## Not ported (todo!() in code)
- `_update_sequence_made_gap` → local helper `is_computed_with_mixin` —
  needs the `sequence.mixin` cache object (`self._get_sequence_cache()`,
  `sequence_mixin.py` is ported by unit account-mdl-res_currency) and Python's
  `format_string.format(**format_values, seq=0)` (account_move.py:6547).
- `action_update_fpos_values` — the tail runs inside
  `with self._check_balanced(container), self._sync_dynamic_lines(container):`
  (@contextmanager methods of units account-mdl-account_move_3/_5, which the
  dynamic call convention cannot express); the body inside the with-block is
  the three `env.add_to_compute(...)` calls, documented in the todo
  (account_move.py:6752).
- `_reset_fields_for_reload` — the whole body runs inside
  `with self._get_edi_creation() as move_form:` (@contextmanager of unit
  account-mdl-account_move_4); the field writes are listed in the todo
  (account_move.py:7226).
- `_notify_get_recipients_groups` — the `additional_intended_recipient` group
  carries a Python callable predicate
  (`lambda pdata: pdata['id'] in partner_ids ...`), which cannot travel
  through `Ret` (contract §13); needs a predicate convention in the
  mail.thread notify machinery (account_move.py:7282).

## Dropped (no Rust equivalent needed)
- `@deprecated("use _update_sequence_made_gap instead")` on
  `_set_next_made_sequence_gap` — carried as a docstring note; `Method` has no
  deprecation flag.
- `with_prefetch(all_ids)` in `_update_sequence_made_gap` — the port has no
  shared prefetch; `all_ids` is still computed (comment) to keep the shape.
- The `import`s of the Python file (`os.path`, `re`, `ast`, `collections`…)
  — replaced by `std::path`, the `regex` crate, `safe_eval::const_eval`,
  `std::collections`.
- `contextlib.nullcontext()` — becomes the plain `else` branch of the
  `protecting` conditional.

## Deviations from the Python behaviour
- `validation_msgs` is a Python `set()`; the port keeps a `Vec` with
  first-seen dedup — Python's `"\n".join(validation_msgs)` order is
  unspecified, the port's is insertion order.
- In `_post`'s partials loop, `elif move.tax_cash_basis_created_move_ids:`
  reads the `move` name still bound by the last `for move in ...` loop above
  (the last future move when soft-posted, else the last move of `self`) —
  stale-binding semantics of the Python source; the port reproduces it
  explicitly with a `stale_move` variable and a comment.
- `_reconcile_plan(reconciliation_plan)` receives a list of id lists (the RPC
  shape of a list of recordsets) through the dynamic call — the ported
  `_reconcile_plan` must accept that shape (see For the integrator).
- `button_draft`'s `with self.env.protecting(...)` runs with an *empty*
  protection: `_get_protected_vals({}, moves)` statically returns `[]` for the
  empty `vals` dict (account_move.py:4008), and (field objects, records)
  pairs cannot travel through a dynamic call anyway — the body still runs
  inside `Environment::protecting(Vec::new(), ..)` to keep the structure.
- Results of dynamic calls are read back in their RPC shape: recordsets as
  ids (`False` when empty), `_get_records_action`/action dicts as `Value`
  dicts, `Ret::None` as falsy `False` (`util::into_value`).
- `check_around` guards the `previous.state` read on an empty recordset
  (Python reads `False` for a field on an empty recordset; the port's `get`
  would error — the guard reproduces the falsy read).
- `action_invoice_sent` requires the `context` key of
  `action_send_and_print()`'s dict (Python would `KeyError` on a missing key;
  the port raises the equivalent internal error instead of defaulting).
- `_show_autopost_bills_wizard` computes `all(not l.is_imported ...)` before
  the lazy `or` chain (Python short-circuits) — same result, more reads.
- `formatLang`/`format_date`/`get_lang` resolve the lang from the context,
  then `en_US`, then the built-in `en_US` data (no embedded CLDR), like the
  account_journal_dashboard unit's helpers.

## Dependencies added
- (none — the unit uses only the crate's existing deps: odoo, odoo-tools,
  odoo-orm, chrono, regex; `indexmap`/`log` turned out unnecessary)

## For the integrator
- This unit uses **none** of the module-level constants of `account_move.py`
  (`MAX_HASH_VERSION`, `PAYMENT_STATE_SELECTION`, `REVIEW_STATE_SELECTION`,
  `TYPE_REVERSE_MAP`, `EMPTY`, `BYPASS_LOCK_CHECK`) — no transcription to
  undo; it only needs `odoo_orm::utils::SUPERUSER_ID`.
- Replace the four `todo!()`s (see Not ported): wire
  `is_computed_with_mixin` to the sequence.mixin cache (unit
  account-mdl-res_currency), re-run the `action_update_fpos_values` tail
  inside `_check_balanced`/`_sync_dynamic_lines` (units
  account-mdl-account_move_3/_5), the `_reset_fields_for_reload` body inside
  `_get_edi_creation` (unit account-mdl-account_move_4), and the
  `_notify_get_recipients_groups` group insertion (needs a callable-predicate
  convention in the mail thread notify machinery).
- `_reconcile_plan` (unit account-mdl-account_move_line_*) must accept its
  plan argument as a list of id lists (the RPC shape of a list of recordsets),
  and `_get_lines_with_wrong_partner` / `_get_computed_taxes` /
  `flatten_taxes_hierarchy` / `_get_default_pdf_report_id` /
  `_get_moves_requiring_confirmation` return their recordsets as ids through
  the dynamic calls — standard `Ret` shapes, but worth a check when those
  units land.
- `util.rs` duplicates the `get_lang` / `currency_info` /
  `format_lang_with_currency` / `date_of_value` helpers of
  `account_journal_dashboard/helpers.rs` (units cannot see each other);
  merge them into one shared module when the crate is integrated.
- `odoo_tools::i18n::format_list` (the two "from a different company"
  validation messages of `_post`) is itself a `todo!()` in odoo-tools until
  unit tools-a lands — those messages will panic there, not silently differ.
- `util::get_lang` resolves the language through the dynamic call
  `res.lang._get_data` (unit base-res-currency); until that unit is ported the
  call errors and the error propagates to the callers (`formatLang` /
  `format_date` call sites), the same way an unported registry would fail in
  Python. The `en_US` built-in fallback only kicks in when `_get_data` returns
  no usable record.
## Integration pass (account-integration, 2026-12-23)
- `action_update_fpos_values`' tail runs inside `check_balanced_impl` +
  `sync_dynamic_lines_impl` (the Python `with` of account_move.py:6752).
- `_reset_fields_for_reload` runs through
  `account_move_5::edi::edi_creation_impl`.
- `_notify_get_recipients_groups` inserts its recipient group with the port's
  Python-source predicate convention (the closure free variables are inlined
  into the predicate string).
- `is_computed_with_mixin` reads the `sequence.mixin` transaction cache
  (`res_currency::sequence_regex::format_sequence` +
  `res_currency::sequence_methods::SEQUENCE_CACHE_KEY`, the same cache-key
  encoding `_locked_increment` writes).
