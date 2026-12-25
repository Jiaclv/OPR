# account-integration
- Crate: odoo_addon_account (the whole `crates/addons/account/**`)
- Source: every porting unit of `odoo/addons/account` (46 model units, the
  download_docs controller unit, the hooks unit and the three tools units;
  see the `account-*.md` status files — each of them carries an
  "Integration pass" note for what this pass did to it)
- Status: complete — verified 2026-12-25 with the lead's integration entry:
  `u.cmd account-integration check` — 0 errors, 0 warnings (account's own
  code); `u.cmd account-integration test` — 884 passed / 0 failed /
  4 ignored (each listed under "Not ported" below). The remaining `todo!()`s
  are documented gaps with their owning crates.

## Verification (2026-12-25)
- `u.cmd account-integration check` → `Finished dev profile`, 0 errors,
  0 warnings.
- `u.cmd account-integration test` → `test result: ok. 884 passed; 0 failed;
  4 ignored; 0 measured` (+ the empty doc-test harness), 0 errors, 0 warnings.
- The ignored tests, each with its reason:
  - `models/chart_template.rs` `needs PostgreSQL` (pre-existing, from the
    unit);
  - `tools/after_commit.rs` `needs PostgreSQL` (pre-existing, from the unit);
  - `models/chart_template_3.rs`
    `test_load_translations_reaches_the_gathering_loop` and
    `..._searches_the_companies_of_the_templates` — ignored at this pass:
    the completed `_load_translations` constructs
    `TranslationImporter::new(cr)`, whose
    `Registry::get_or_new(cr.dbname())` resolves the fixture's "test_db"
    registry through the live PostgreSQL connection pool and times out
    (~30s) when no database server is reachable. A lead-side fix — a public
    `Registry::register` (or a detached-registry constructor on
    `TranslationImporter`) so null-cursor fixtures can inject their registry
    — lets both tests run again unchanged.
- The first check run surfaced 90 errors / 26 warnings (the earlier
  "complete" claim had only ever been unit-compiled); all fixed at this
  pass: duplicate `format_date_with_code`/`format_amount_env` copies in
  account_move_7/helpers.rs; `crate::account_account::…` import paths (→
  `crate::models::…`); `code_translations` / `TranslationImporter` module
  paths (`odoo_modules::translate_io::{code,importer}`); missing
  `MethodCtx` import and the deleted regex helpers in
  account_move_4/sequence.rs (the helpers now dispatch through the
  registered `_sequence_*_regex` methods); the `.await?`/missing-`.await`
  shapes of the nested context-manager blocks (sync_stack.rs,
  account_move_6/actions.rs, account_move_line_2/crud_write.rs,
  account_move_line_3/reconciliation.rs — the todo!() placeholders had
  masked these since the `!` type coerces); `addon.manifest.installable`
  (two-level accessor); `Domain::custom` wrapping for the `_get_raw_rates`
  leaves; `super::` depth of `peppol_list`; `account_move_5::model::defs`
  / `account_tax_3::model::defs` aggregator paths; and the
  `open_reconcile_view` clean_action seam below.

## Integration pass (what was connected)
- Module tree: `lib.rs` declares `mod models;` / `mod controllers;` /
  `pub mod tools;` / `mod hooks;` (hooks + tools by the lead and their unit
  workers). `models.rs` aggregates the 46 unit modules plus the wizard /
  report units via `#[path]`; the three tools modules are NOT re-declared
  there (they live under `crate::tools` only — the old `#[path]` copies in
  `models.rs` were removed so the files compile once).
- **`account.tax` had no defining `ModelDef`** (the plan range of unit
  account-mdl-account_tax stopped at account_tax.py:51, the class statement is
  at :54): `account_tax.rs` now registers the defining `AccountTax`
  `ModelDef` — `_name`, `_inherit = ['mail.thread']`, `_description`, `_order`,
  `_check_company_auto`, `_rec_names_search` and the
  `_check_company_domain = models.check_company_domain_parent_of` assignment —
  and `defs()` lists it before `AccountTaxGroup`.
- **The `@contextmanager` seams are closed** through the closure-taking
  `*_impl` functions, at every in-crate caller:
  - `account.move._check_balanced` gained `account_move_3::checks
    ::check_balanced_impl` (the `_disable_recursion('check_move_validity')`
    guard + the `_get_unbalanced_moves` raise, the `if disabled: return`
    early exit included); `_get_unbalanced_moves` shares
    `get_unbalanced_moves_of` with it. The registered body stays `todo!`
    (contract §13).
  - `account.move.create/write` (unit _4) and `account.move.line
    .create/write/unlink` (unit line_2) and `account.move.line._reconcile_plan`
    (unit line_3) wrap their bodies in `check_balanced_impl` around
    `sync_dynamic_lines_impl`, exactly the Python `with` nesting; the line
    create keeps the ExitStack `env.protecting` window around the
    `_sync_invoice` exit.
  - `account.move._sync_dynamic_lines` (unit _4, `sync_stack.rs`) is
    implemented: the `_disable_recursion('skip_invoice_sync')` guard wraps the
    eight-step stack, and the innermost `account.move.line._sync_invoice` runs
    through the new `account_move_line_2::crud_write::sync_invoice_impl`
    (enter phase / body / exit phase reading `container['records']`, the
    body's `container['records'] = self.line_ids` reassignment included).
  - `_inverse_tax_totals` (unit _3) runs `disable_recursion('skip_invoice_sync')`
    (early return when disabled) then `dynamic_line_impl(term_key …)` with the
    tax-group adjustment body written out; the six
    `_conditional_add_to_compute` call sites of `inverses.rs` run
    `account_move_7::tooling::conditional_add_to_compute` with the Python
    predicates as Rust closures.
  - `_get_edi_creation` / `_disable_discount_precision` (unit _5) gained
    `edi_creation_impl` / `disable_discount_precision_impl`;
    `_reset_fields_for_reload` (unit _6) runs through them.
  - `account.move` create/write early-payment/fpos tails (unit _6,
    `action_update_fpos_values`) run inside the two managers.
- **Grouping-function convention for `account.tax
  ._aggregate_base_lines_tax_details`**: unit account-mdl-account_tax_3's
  `Grouping` enum is the convention (`pub(crate)`), extended with
  `TaxDetails` (the `tax_details_grouping_function` of account_move.py:5252
  without a `grouping_key_generator`) and `TaxIdStr` (the
  `grouping_function_tax` of account_tax.py:3624/:4465); `pairs_to_value`
  produces the `[base_line, {grouping_key_json: values}]` wire shape. Wired
  consumers: `account_move_5::taxes` (Global / TaxDetails),
  `account_tax_4::util::aggregate_values_per_grouping_key` (Total / TaxIdStr),
  `account_tax_5::aggregate_base_lines_tax_details` (Global).
- **Constants deduped to their owners** (the local transcriptions became
  re-exports): `PAYMENT_STATE_SELECTION`/`REVIEW_STATE_SELECTION` and
  `type_reverse_map`/`MAX_HASH_VERSION`/`LOGGER_NAME`/`BYPASS_LOCK_CHECK` →
  `account_move.rs` (used by units _2, _3, _4, _5, line_3, partner,
  account-rep); `TYPE_TAX_USE` → `account_tax.rs` (unit tax_2);
  `ACCOUNT_TYPES` → `account_account.rs` (account_payment);
  `MONTH_SELECTION`/`STORNO_*`/`INTEGRITY_HASH_BATCH_SIZE`/
  `SOFT_LOCK_DATE_FIELDS`/`LOCK_DATE_FIELDS` → `company.rs` (company_2,
  account_lock_exception); `ACCOUNT_DOMAIN` → `product.rs` (company_2);
  `PEPPOL_LIST` → `company.rs::peppol_list()` (product);
  `TEMPLATE_MODELS`/`TEMPLATE_DATA_KEYS`/`TAX_TAG_DELIMITER`/
  `CHART_TEMPLATE_COUNTRY_FALLBACK` → `chart_template.rs` (chart_template_2);
  the shared dynamic-call/format helpers of `account_move_7::helpers` →
  `account_move_3::helpers` (the range keeps only its new helpers).
- **The sequence-mixin override family of `account.move` is registered**
  (account_move.py:89-111): `_sequence_index` ("journal_id") and the five
  `@property _sequence_*_regex` overrides (the journal
  `sequence_override_regex`, else `cx.call_super` onto the mixin port), plus
  `_get_last_sequence_domain` returning the `[sql, params]` wire form the
  mixin's `_get_sequence_cache` reader parses, and `_get_sequence_date_range`
  falling back on the extracted
  `res_currency::sequence_methods::sequence_date_range_mixin_impl`.
- **`is_computed_with_mixin`** (unit _6) reads the `sequence.mixin`
  transaction cache with the same cache-key encoding `_locked_increment`
  writes (`format_sequence` + `SEQUENCE_CACHE_KEY`, now `pub(crate)`).
- **ORM slots reconnected** (the ones the units dropped before the slots
  existed): the class-level `models.Index` attributes are registered on the
  metas of `account.move.line` (5), `account.bank.statement.line` (3) and
  `account.lock_exception` (1) via `ModelMeta::index`; `_explanation` and
  `_rec_names_search` on `account.move.line`; `.compute_sql(
  "_compute_sql_sanitized_account_number")` on the bank statement line.
- **`Field.get_company_dependent_fallback` call sites** (the ORM slot landed):
  `_fill_missing_values` of `account.journal` (account_journal.py:1016/1019)
  and the `company_default_for` hook bodies of `company_2`
  (`_compute_from_ir_default`, `_inverse_to_ir_default` via `ir.default.set`).
- **Translations**: the crate depends on `odoo-modules` now;
  `chart_template::get_python_translation` and
  `chart_template_2::_get_field_translation` run through
  `odoo_modules::translate_io::code::code_translations`, and
  `chart_template_3::_load_translations` is complete (the
  `odoo_modules::translate_io::importer::TranslationImporter`,
  the two gathering loops of chart_template.py:1570-1612 and
  `save(overwrite=False)`); `decimal_precision/ir_module.rs::get_module_template`
  is implemented over `chart_template_2::template_register` + the installable
  gate via `odoo_modules::module::manifest_for_addon` (the installable flag
  reads `addon.manifest.installable`).
- **`clean_action`**: the crate carries the `odoo_addon_web` dependency (the
  port of the Python cross-addon import) and
  `account.move.line.open_reconcile_view` keeps the exact call ready —
  `odoo_addon_web::controllers::session::utils::clean_action(&mut action,
  env)` — but the call site is a `todo!()` for now: the
  `u.cmd account-integration` scratch crate builds account on a snapshot of
  odoo-orm while `odoo_addon_web` builds on the real one, so the two
  `Environment` types differ and the call cannot type-check there. Once the
  addon crates share one odoo-orm (the real-crate build) the todo!() is
  replaced by the call verbatim.
- **`_get_raw_rates`** (`res_currency`): the four `Domain.custom(to_sql=…)`
  leaves per tier run through the typed `Records::_search` +
  `Query::subselect(SQL('rate'))` locally (no serialization), and the named
  parameters of the Python SQL are written positionally in order of
  appearance.
- **`_notify_get_recipients_groups`** (unit _6): the recipient group is
  inserted at the front of `groups` with the predicate carried as its Python
  source expression (the mail thread port's convention), the closure free
  variables (`partner_ids`, `self.partner_id.id`) inlined.
- **`_get_invoice_reference_euro_*`** (unit _4): the two
  `python-stdnum` todos are closed against
  `crate::tools::structured_reference::format_structured_reference_iso`.
- Dependencies added to `crates/addons/account/Cargo.toml` below the marker
  (all workspace/path entries): `odoo-modules` (the translations + manifests),
  `odoo_addon_web` (clean_action). `quick-xml` was added by the tools unit
  worker.

## Not ported (todo!() still in code — by owner)
- odoo-orm (lower crate):
  - `account_report/root.rs` — `account.root` ids are code strings ("57"); the
    `Id` enum has no string variant (browse/_search/_from_account_code/
    _compute_root, 5 todos).
  - `account_tax_2::name_search`'s `hide_original_tax_ids` branch — a
    `Domain::Custom` leaf cannot cross the Value-based dynamic-call boundary
    (`iter_legacy` degrades it to a placeholder); needs a Domain-Custom token.
  - `report/account_hash_integrity_templates/invoice_report.rs` — the
    `sql_company_id` context branch (a `Value` cannot carry an SQL object;
    orm-search fields.py:1378) and the dynamic `_table_sql` hook of
    `account.invoice.report` (the ORM only reads the static
    `meta.table_sql`).
  - `res_currency::sequence_methods` — the override `_sequence_*_regex`
    paths need a lookaround-capable regex engine (fancy-regex) — 4 todos.
  - `company_2::hash_integrity` — `records.lock_for_update` on an arbitrary
    model needs a `(model, ids)` recordset encoding.
- odoo / base addon (lower crate):
  - `company_2::computes::compute_sql_ir_default` — needs
    `res.company._cached_data` (absent from the base crate's `res.company`)
    and the `Json(data)` SQL parameter.
  - `account_journal`/`account_move_line` `_get_view`/view-arch work needs the
    web addon's `Base._get_view` contract and lxml.
- odoo-modules (lower crate):
  - `modules.module.current_test` does not exist yet — the `_can_commit` seams
    of `account_move_7/hooks.rs` and `account_document_import_mixin` stay.
  - `chart_template_2::loading` — `ir.module.module.button_immediate_install`
    + the fresh-registry rebind.
  - `decimal_precision/ir_module.rs` — the deferred `_auto_install_template` /
    `_delayed_account_translator` registry attributes (no `Registry` slot).
- odoo_addon_uom / product / analytic / digest / onboarding / base_setup /
  portal (scaffold crates): every model call to them stays a dynamic
  `recs.model(..).call(..)`, per the task; `download_docs`' 9 portal helper
  todos are of this kind.
- mail addon (in flight in another crate): the `_reopen` todos of the send
  wizard, `_message_log`/`_track_*`/`message_new` filter_found callables, the
  `_partner_find_from_emails_single` callable seam of unit _7.
- account_reports: not this crate (the `_read_group`/report calls to it are
  dynamic).
- Contract §13 (callables cannot travel through `call`): the registered
  bodies of the `@contextmanager` methods (units _4/_5/_7, line_2, line_3) —
  every in-crate caller uses the `*_impl` functions; the callable parameters
  of `_prepare_invoice_aggregated_taxes` (l10n lambdas), the
  `_import_retrieve_tax` `search_method` closures beyond
  `SEARCH_FIXED_TAX_FUZZY`, `_prepare_analytic_distribution_line`'s mutable
  plan dict, `_aggregate_*` registered aggregators, the
  `_fetch_duplicate_reference` SQL-argument shape, `_with_locked_records`'
  records encoding, `_dispatch_taxes_into_new_base_lines` caller predicates.

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status files)

## Deviations from the Python behaviour
- The `ExitStack` `protecting(exit_what)` window of `account.move.line.create`
  is kept around the `_sync_invoice` exit (as the unit's INTEGRATOR note
  specified); the Python also holds it through the `_sync_dynamic_lines` exit
  phases — the port's `env.protecting` is closure-scoped, so the sync-stack
  exits run with only the outer `_get_protected_vals({}, moves)` guard
  (documented window narrowing; the protected records are the same).
- `_get_raw_rates` writes the SQL named parameters positionally (the code
  `named_to_positional_printf` produces; same placeholders, same order).
- `_notify_get_recipients_groups` inlines the closure free variables into the
  predicate source string (the mail port's convention).
- The `template()` decorator builder of `chart_template.rs` is kept as the
  decorator-data port, but the authoritative process-wide register is
  `chart_template_2::template_register` (the l10n units register there); the
  chart_template.rs builder has no caller today.
- (see the unit status files for the unit-level deviations)

## Dependencies added
- `crates/addons/account/Cargo.toml` (below the marker): `odoo-modules`
  (path), `odoo_addon_web` (path) — both workspace-internal path
  dependencies; `quick-xml` was added by the tools unit worker before the
  integration. No external crates.

## For the integrator / the lead
- Whole Python files of the addon that no unit ported (the plan assigned them
  to units whose tasks covered one file each): `account_bank_statement.py`
  (488 lines, plan: account-mdl-account_account_tag), `account_cash_rounding.py`
  (129) and `account_code_mapping.py` (90) (plan:
  account-mdl-account_bank_statement_line), and the four analytic extensions
  `account_analytic_account.py` / `account_analytic_distribution_model.py` /
  `account_analytic_line.py` / `account_analytic_plan.py` (plan:
  account-mdl-account_account_tag; they extend the analytic addon's models).
  They need their own units; the crate compiles without them (the models just
  do not register).
- ORM-level gaps (lead): a string-id `Id` variant (`account.root`); a
  Domain-Custom token for the dynamic-call boundary (`account.tax
  .name_search`); an SQL-object-in-context (`sql_company_id`) branch of the
  company-dependent `to_sql`; a dynamic `_table_sql` hook
  (`account.invoice.report`); `Records::recs` dedup for multi many2one reads
  and `Field._update_inverse` of inverse o2m (the wizard unit's notes).
- odoo-modules: `modules.module.current_test` (two `_can_commit` seams);
  the `Registry` slot for the deferred account hooks (`_auto_install_template`,
  `_delayed_account_translator`); the `button_immediate_install` machinery for
  `chart_template_2::_load`; a public `Registry::register` (or a
  detached-registry constructor on `TranslationImporter`) so the two ignored
  `chart_template_3` tests can inject their null-cursor fixture registry
  instead of resolving "test_db" through the live PostgreSQL pool.
- unit-crate build (lead): the `u.cmd account-integration` scratch crate
  builds account against a snapshot of odoo-orm while its `odoo_addon_web`
  dependency builds against the real one — two `Environment` types in one
  graph — which is why `open_reconcile_view`'s clean_action call is a
  `todo!()` (see the Integration pass). Building the scratch's `deps` so
  `odoo_addon_web` (and the other addon deps) sit on the same snapshot lets
  the call compile.
- base addon: `res.company._cached_data` (`compute_sql_ir_default`);
  `_ref_vat` (partner/company_2 keep local tables); `res.partner.bank`'s
  base-field `tracking=True` re-declarations live in the res_currency unit
  already.
- web addon: `Base._get_view` / `_search_panel_domain_image` /
  `Base.formatted_read_group` contracts that `account.move.line._get_view`,
  `_search_panel_domain_image` and the bank statement line's
  `formatted_read_group` override dispatch to.
- portal addon: the 9 helper todos of `download_docs/portal.rs` resolve once
  the portal controllers land (the crate already depends on it).
- mail addon: `_reopen` (send wizard), the `_track_*`/`_message_log` family
  and `message_new`'s `filter_found` callable convention.
- The per-unit formatting-helper copies (`get_lang`/`currency_info`/
  `format_lang_with_currency` in account_move_6/util.rs,
  account_journal_dashboard/helpers.rs, account_payment_term.rs, product.rs,
  company_2/util.rs) are behaviour-identical transcriptions left in place;
  `odoo_orm::lang` is the shared port for new callers.
- The scratch unit crates (`porting/tmp/units/account-*`) other than
  `account-integration` are stale — do not regenerate them; the integrated
  crate is the source of truth. `u.cmd account-integration` is the live
  verification entry for this crate.
