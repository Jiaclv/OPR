# account-mdl-account_journal_dashboard
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/account_journal_dashboard.py
- Status: complete

## Ported
- `models/account_journal_dashboard.rs`: the pure `_inherit = "account.journal"` extension
  `AccountJournalDashboard` (Python `class AccountJournal(models.Model)` of that file): the 14 new
  fields (`kanban_dashboard`, `kanban_dashboard_graph`, `json_activity_data`, `show_on_dashboard`,
  `disable_dashboard_graph`, `color`, `current_statement_balance`, `has_statement_lines`,
  `entries_count`, `has_posted_entries`, `has_entries`, `has_sequence_holes`,
  `has_unhashed_entries`, `last_statement_id`) and the registration of all 53 methods, in file
  order, with their decorators (`@api.depends_context('allowed_company_ids')`,
  `@api.depends('current_statement_balance', 'disable_dashboard_graph')`, `@api.model`).
- `models/account_journal_dashboard/helpers.rs`: the module-level `group_by_journal` +
  the shared utilities (ids as SQL/dynamic-call values, `tools.misc.get_lang`,
  `tools.misc.formatLang`, `babel.dates.format_date` stand-in, `json.dumps`, `random.randint`).
- `models/account_journal_dashboard/computes.rs`: `_compute_current_statement_balance`,
  `_compute_last_bank_statement`, `_kanban_dashboard`, `_kanban_dashboard_graph` (L41-87).
- `models/account_journal_dashboard/kpis.rs`: `_get_profitability_kpi_amounts`,
  `_get_sale_purchase_kpi_amounts`, `_get_cashflow_kpi_amount`, `get_account_dashboard_kpis`
  (L89-269).
- `models/account_journal_dashboard/activity.rs`: `_transform_activity_dict`,
  `_get_json_activity_data` (L271-335).
- `models/account_journal_dashboard/sequence.rs`: `_query_has_sequence_holes`,
  `_get_moves_to_hash`, `_compute_has_sequence_holes`, `_compute_has_unhashed_entries`,
  `_compute_has_entries`, `_compute_entries_count` (L337-443) and `_show_sequence_holes`,
  `show_sequence_holes`, `show_unhashed_entries` (L1355-1398).
- `models/account_journal_dashboard/graphs.rs`: `_graph_title_and_key`,
  `_get_bank_cash_graph_data`, `_get_sale_purchase_graph_data` (L445-595).
- `models/account_journal_dashboard/dashboard.rs`: `_get_journal_dashboard_data_batched`,
  `_fill_dashboard_data_count`, `_fill_bank_cash_dashboard_data`,
  `_fill_sale_purchase_dashboard_data`, `_fill_general_dashboard_data`, `_fill_onboarding_data`
  (L597-914).
- `models/account_journal_dashboard/queries.rs`: `_get_bills_field_list`,
  `_get_draft_sales_purchases_query`, `_get_to_pay_select`, `_get_open_sale_purchase_query`,
  `_get_to_check_payment_query`, `_count_results_and_sum_amounts`, `_get_onboarding_action_data`,
  `_get_journal_dashboard_bank_running_balance`, `_get_direct_bank_payments`,
  `_get_journal_dashboard_outstanding_payments` (L916-1113).
- `models/account_journal_dashboard/actions.rs`: `_get_move_action_context`, `action_create_new`,
  `_build_no_journal_error_msg`, `action_create_vendor_bill`, `to_check_ids`,
  `_select_action_to_open`, `open_action`, `open_payments_action`, `action_post_all_entries`,
  `open_action_with_context`, `open_bank_difference_action`, `open_invalid_statements_action`,
  `create_bank_statement`, `create_customer_payment`, `create_supplier_payment` (L1115-1415).
- Tests: `group_by_journal`, `babel_format_date` patterns, `randint` bounds, `json_dumps`,
  `date_of_value`, the field/method registration, `_graph_title_and_key`, `_build_no_journal_error_msg`,
  `_select_action_to_open`, `_get_move_action_context` and the id helpers (13 `#[test]`/`#[tokio::test]`,
  all with `Registry::init` + `Environment::detached` fixtures, no PostgreSQL).

## Not ported (todo!() in code)
- none — every Python symbol of the file is ported.

## Dropped (no Rust equivalent needed)
- nothing (the file has no doctests; the imports `ast`/`json`/`random`/`babel.dates` are covered by
  `odoo_tools::safe_eval::const_eval`, `Value::to_json`, the local `randint`, and the local
  `babel_format_date`).

## Deviations from the Python behaviour
- `random.randint(-5, 15)` (L496, the sample-data jitter of the bank/cash graphs): the `rand` crate
  is not in the crate's dependency list and `Cargo.toml` may not be edited by a unit, so a small
  local splitmix64 generator seeded from the clock provides the uniform [-5, 15] integer
  (`helpers::randint`). If `rand` is added later, the call site is a one-line swap.
- `babel.dates.format_date(date, pattern, locale)` (L459, 467, 567): no embedded CLDR database, so
  the port maps the stand-alone month tokens `L…` onto `M…` and the calendar-year `Y` onto `y` and
  formats with `odoo_tools::misc::format_ldml_datetime` — the month/day names are English for every
  locale, the same restriction every other `format_ldml_datetime` caller has.
- `_get_lang`: the Python fallback chain (lang_code, context, user, company partner, then english /
  first installed) is reduced to context lang → `en_US` record → built-in `en_US` data, matching the
  base `res.lang` port's `get_lang` reduction.
- `_get_journal_dashboard_bank_running_balance`, `_get_direct_bank_payments` and
  `_get_journal_dashboard_outstanding_payments` return dicts keyed by *int* journal ids in Python;
  their registered (dynamic-call) form returns `{str(journal_id): [cells]}` (what `json.dumps`
  would produce). The internal callers use the typed functions, which keep `i64` keys.
- The `_fill_*(dashboard_data)` methods mutate the dict in place in Python; the registered forms
  here take the mapping and return the updated one (a dynamic call cannot share a mutable mapping).
  The internal caller (`_get_journal_dashboard_data_batched`) uses the typed `&mut Object`
  functions, so the data flow is identical.
- The query builders `_get_draft_sales_purchases_query` / `_get_open_sale_purchase_query` /
  `_get_to_check_payment_query` / `_get_to_pay_select` / `_get_bills_field_list` return `Query` /
  `SQL` objects that cannot travel through a `Ret`; their registered forms return the SQL *code*
  (the pattern of the ORM's own `_search` in `models_search.rs`). The internal callers use the
  typed functions and get real `Query`/`SQL` values.
- `group_by_journal` keeps `HashMap<i64, Vec<Object>>` (Python: a `defaultdict(list)` keyed by the
  int ids); the read helper `grouped_rows` reproduces the defaultdict semantics (missing journal ⇒
  no rows) without requiring `Hash`/`Eq` on `Value`.
- `_graph_title_and_key` returns `None` in Python for journal types other than
  sale/purchase/cash/bank/credit (the callers then fail to unpack it); the registered form returns
  `Ret::None` and the internal unpack raises the equivalent internal error.
- `assert not self.filtered(lambda j: j.type not in ('sale', 'purchase'))`
  (`_get_open_sale_purchase_query`, L942) becomes an `OdooError::internal` (Python raises
  `AssertionError`).

## Dependencies added
- none (the unit uses only `odoo`, `odoo-orm`, `odoo-tools`, `serde_json`, `chrono`, already listed
  by the crate and the unit scratch crate). Note for the integrator: if you want the stdlib-faithful
  `random.randint`, add `rand` to `crates/addons/account/Cargo.toml` and replace
  `helpers::randint` (see Deviations).

## For the integrator
- Nothing to change outside this unit's files. The cross-model calls all go through
  `recs.call(..)` / typed `Records` methods, so they resolve once the sibling units are registered:
  `res.company` (`compute_fiscalyear_dates`, `_get_user_fiscal_lock_date`, `_accessible_branches`,
  `fiscalyear_lock_date`, `expense_account_id`), `res.currency` (`round`, `_convert`, `format`),
  `res.users` (`has_groups`, `has_group`), `ir.config_parameter` (`get_bool`),
  `ir.actions.act_window` / `ir.actions.actions` (`_for_xml_id`), `ir.actions.report`
  (`_prepare_html`, `_get_pdf_engine`, `_run_pdf_engine_without_processing`),
  `ir.attachment` (create), `ir.qweb` (`_render`), `account.move` (`_search`, `_read_group`,
  `_check_company_domain`, `flush_model`, `get_invoice_types`, `_get_chains_to_hash`,
  `action_validate_moves_with_confirmation`, create), `account.move.line` (`_read_group`,
  `_check_company_domain`, `flush_model`), `account.move.send` (`_get_default_pdf_report_id`),
  `account.bank.statement(.line)` (search/read), `mail.activity.type` (`_field_to_sql` — through the
  ORM's typed `Records::_field_to_sql`, no mail-unit code needed), `onboarding.progress` (search)
  and `onboarding.onboarding` (`_prepare_rendering_values`, `route_name`,
  `current_onboarding_state`, `panel_step_open_action_name`).
- `res.lang._get_data` (unit base-res-currency) is called dynamically by `helpers::get_lang`.
## Integration pass (account-integration, 2026-12-23)
- Nothing to rewire: every cross-model call is dynamic and resolves in the
  composed registry (the onboarding/digest calls hit the scaffold crates at
  runtime, as designed).
