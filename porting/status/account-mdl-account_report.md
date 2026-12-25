# account-mdl-account_report
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/account_report.py, addons/account/models/account_root.py
- Status: complete (four `todo!()`: the string-id recordset parts of `AccountRoot`)

## Ported
- account_report.rs: entry module — the module constants (account_report.py:12-43:
  `FIGURE_TYPE_SELECTION_VALUES`, `DOMAIN_REGEX`, `CROSS_REPORT_REGEX`, the
  aggregation-formula regex built from `number_regex`/`report_line_code_regex`/`operator_regex`,
  `ENGINE_SELECTION`), the hand-rolled helpers for the regex features the `regex`
  crate lacks (zero-width sign split, the account-codes term matcher, the
  `(?<=\W)code(?=\W)` replacement, the `ref('xml_id')` substitution, `\s+`
  normalization, the aggregation term split), the dynamic-call plumbing and
  `defs()` (the six classes in Python file order) + tests.
- account_report/report.rs: `AccountReport` (`account.report`) — meta, all 43
  fields (core + filters, `active` with `compute_sql='_compute_sql_active'`,
  company-dependent `active_selection`, the two explicit `account_report_section_rel`
  m2m), all 19 methods registered with their decorators plus the 21 per-field
  `_compute_<field>` wrappers standing for the
  `compute=lambda x: x._compute_report_option_filter(...)` fields and
  `_select_chart_template` standing for the `selection=lambda` of
  `chart_template`.
- account_report/report_methods.rs: the `AccountReport` bodies —
  `_compute_report_option_filter` (sorted by `not section_report_ids`,
  `ir.actions.client` search_count, root/section default propagation), the four
  computes, the four validators, the onchange, `create`/`_check_no_active_use_in_data_files`
  (install_filename guard), `write` (tax-tag country sync), `copy` (recursive
  line copy + code rewrite in aggregation formulas + column copy),
  `_compute_active`/`_compute_sql_active` (TableSQL token API,
  `COALESCE(%s = 'True', %s)`)/`_inverse_active`, `_unlink_if_no_variant`,
  `_compute_display_name`, `_select_chart_template`.
- account_report/line.rs: `AccountReportLine` (`account.report.line`) — meta
  (`_code_uniq` constraint), all 20 fields (formula shortcuts with their five
  inverses, `store=False`), all 18 methods: the four computes
  (hierarchy_level/report_id/horizontal_split_side/foldability),
  `_compute_user_groupby` (with the UserError-catch reset), the onchange, the
  three constraints, `_copy_hierarchy` (Rust helper `copy_hierarchy` shared
  with the report `copy`, mutable code mapping), `_get_copied_code`,
  `_create_report_expression` (the engine shortcut → expression creation,
  including the `ref()` resolution and the xml-id bookkeeping) and
  `_unlink_child_expressions` + tests.
- account_report/expression.rs: `AccountReportExpression`
  (`account.report.expression`) — meta (`_rec_name='report_line_name'`, the two
  SQL constraints), all 13 fields, all 17 methods registered.
- account_report/expression_methods.rs: the `AccountReportExpression` bodies —
  `_check_carryover_target`, `_check_formula` (domain via `const_eval` +
  `account.move.line._search` under a bare except; account_codes via the
  hand-rolled term matcher; aggregation via the full-match regex),
  `_compute_auditable`/`_get_auditable_engines`, `_compute_model_id`/
  `_inverse_model_id`, `_set_figure_type_for_reference_engine`,
  `_validate_engine` (with the `_description_selection` label), `_create_tax_tags`,
  `create` (tag generation for tax_tags), `write` (tag renaming/creation per
  country, `_update_field_translations` rename path), `_unlink_archive_used_tags`
  (archive-vs-unlink decision, `Command.unlink` on repartition lines),
  `_compute_display_name`, `_expand_aggregations` (sum_children / cross_report
  parsing and the two UserErrors / OR-domain search / fixpoint),
  `_get_aggregation_terms_details` (the docstring example),
  `_get_matching_tags`, `_get_tags_create_vals`, `_get_carryover_target_expression` + tests.
- account_report/column.rs: `AccountReportColumn` (`account.report.column`) and
  `AccountReportExternalValue` (`account.report.external.value`, `_inherit`
  kept with `_name`, `_check_company_auto`) — definition-only, plus the
  `_default_company_id` method standing for the `default=lambda self:
  self.env.company` + tests.
- account_report/root.rs: `AccountRoot` (`account.root`, `_auto=False`) — meta,
  the two fields, `browse`/`_search`/`_from_account_code`/`_compute_root`
  registrations (bodies below) and the pure code logic as tested helpers:
  `accumulate_prefixes` (Python `accumulate` of the id characters),
  `parent_of_codes` (the sorted prefix set), `sorted_codes`, `root_code`
  (`code and code[:2]`), `parent_code` (`id[:-1] if len>1 else False`) + tests.
- account_report/test_fixture.rs: the shared per-thread null-cursor fixture
  (the five `account.report.*` models + `account.root` with this unit's methods
  over the base chains, stub `res.country`/`res.users`/`ir.actions.client`/`ir.model.data`).

## Not ported (todo!() in code)
- `AccountRoot.browse` — the ids of `account.root` are the *code strings*
  (`'57'`, …); the port's `Id` enum (`Db(i64)`/`New(NewId)`) cannot hold them
  (account_root.py:20).
- `AccountRoot._search` — the two id arms end in
  `browse(sorted(ids))._as_query()` / the accumulated prefixes browsed, which
  need string-id recordsets; the pure id logic is ported and tested
  (`sorted_codes`, `parent_of_codes`); other domains raise the UserError
  (ported) (account_root.py:28-30).
- `AccountRoot._from_account_code` — `self.browse(code and code[:2])`; the pure
  slicing is ported and tested (`root_code`) (account_root.py:35).
- `AccountRoot._compute_root` — `root.name = root.id` and the parent browse
  need string ids; the slicing is ported and tested (`parent_code`)
  (account_root.py:37).

## Dropped (no Rust equivalent needed)
- (reconnected 2026-12-22 by the lead) `_table_sql = SQL('(0)')` (account_root.py:14) is carried by `ModelMeta::table_sql("(0)")`; the ORM builds the model's queries on it.
- tests/test_account_report.py `test_copy_report` — needs PostgreSQL
  (create/copy through the ORM); not ported.

## Deviations from the Python behaviour
- The `compute=lambda x: x._compute_report_option_filter(...)` fields become one
  `_compute_<field>` method per field (contract §13), registered with the same
  `depends`; `selection=lambda self: ...` of `chart_template` becomes the
  `_select_chart_template` model method delegating to
  `account.chart.template`.
- Regex features the `regex` crate does not support are hand-rolled with the
  same semantics (documented and unit-tested): the `(?=[+-])` zero-width split
  (keeps the sign with the following token, leading empty piece), the
  `ACCOUNT_CODES_ENGINE_TERM_REGEX` match (same backtracking order: plain
  prefix longest-first, then `tag(...)`; empty prefix ⇒ invalid formula; `\d`
  read as an ASCII digit, `\w` as Unicode alphanumeric + underscore), the
  `(?<=\W)code(?=\W)` replacement of `copy` and the `ref(...)` substitution
  with the quote backreference (non-greedy = first same-quote occurrence).
- A `DOMAIN_REGEX` non-match in `_create_report_expression` raises an internal
  error ("'NoneType' object has no attribute 'groups'") where Python would
  crash with AttributeError; `term.split('.')` unpacking failures raise
  internal errors where Python raises ValueError.
- `AccountReport.copy` passes the code mapping as a `Vec<(String, String)>`
  (insertion-ordered, Python dict semantics) through the Rust helper directly;
  the registered `_copy_hierarchy` method cannot mutate a mapping that travels
  through the dynamic call, so its `code_mapping` argument is read-only there.
- `write`'s `former_formulas_by_country` is keyed by the country id `Value`
  (Python keys by the country recordset; the port's `Value` needs string keys —
  same grouping, as in account-mdl-account_payment_term).
- `company_id`'s default returns the company *id* `Value` (the port's default
  methods return a `Value`, contract §13); Python returns a recordset.
- `_unlink_archive_used_tags` builds `('id', 'not in', self.ids)` with a plain
  list (empty stays empty), where `rec_ids_value` would give a falsy `False`.
- The fixture models are stubs: `env.ref` resolves nothing (the base addon is
  not ported), so `subst_ref_calls` raises the internal "No matching record
  found" error, mirroring Python's ValueError for an unknown xml_id.

## Dependencies added
- none (uses `regex`, `chrono`, `odoo-tools` (`safe_eval::const_eval`,
  `sql::SQL`), `odoo-orm` already in the crate manifest).

## For the integrator
- Replace the four `todo!()` in `account_report/root.rs` once the port can
  hold string record ids (`account.root` ids are code strings): `browse`
  (super().browse of a possibly-single-string), `_search` (browse the sorted
  ids / the accumulated prefixes then `_as_query`), `_from_account_code`
  (browse `root_code(code)`), `_compute_root` (name = id string, parent =
  `parent_code`). The pure logic helpers are already ported and tested.
- `_compute_sql_active` is wired through `FieldDef::compute_sql("_compute_sql_active")`
  and uses the TableSQL token API (`from_token` + `get_field_sql`), returning
  the SQL text — no gap left here.
- Everything cross-model goes through dynamic `recs.model(..).call(..)`
  (`account.chart.template`, `account.account.tag`, `account.move.line`,
  `ir.model`, `ir.actions.client`, `account.tax.repartition.line`,
  `ir.model.data` through `env.ref_`); no static dependency on another unit's
  module. `copy`/`_copy_hierarchy`/`_create_report_expression`/
  `_validate_engine`/`_get_copied_code` are dispatched dynamically as well;
  the report `copy` calls this unit's `copy_hierarchy` helper directly to keep
  the mutable code mapping.
- The `_select_chart_template` method of `account.report` (port-only, standing
  for the field's selection lambda) expects `account.chart.template` to
  provide `_select_chart_template` (its own unit).
## Integration pass (account-integration, 2026-12-23)
- The defining `ModelMeta::new("account.tax")` (account_tax.py:54-62) is now
  registered in `account_tax.rs` (the plan range of unit account-mdl-account_tax
  stopped at line 51), with `_check_company_domain`
  (`check_company_domain_parent_of`) â€” `account.tax` is a defined model of the
  composed registry.
- The four string-id `todo!()`s of `account_report/root.rs` stay (they need a
  string-id `Id` variant in the ORM).
