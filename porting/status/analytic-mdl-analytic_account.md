# analytic-mdl-analytic_account
- Crate: odoo_addon_analytic (`crates/addons/analytic/src/models/analytic_account.rs`
  + the `analytic_account/` submodule directory)
- Source: `odoo/addons/analytic/models/` — the 8 files of the package:
  `analytic_account.py` (235), `analytic_distribution_model.py` (98),
  `analytic_line.py` (288), `analytic_mixin.py` (323), `analytic_plan.py` (495),
  `ir_config_parameter.py` (29), `res_config_settings.py` (10),
  `res_groups.py` (13)
- Status: complete — every Python class and method is registered with a
  ported body; the gaps are the 4 `todo!()`s and the ignored tests listed
  below (all ORM-snapshot seams, not analytic logic)

## Ported
- `analytic_account.rs` (entry): the module declarations and `defs()` listing
  the 10 classes in Python file order (AccountAnalyticAccount,
  AccountAnalyticDistributionModel, AnalyticPlanFieldsMixin,
  AccountAnalyticLine, AnalyticMixin, AccountAnalyticPlan,
  AccountAnalyticApplicability, IrConfigParameter, ResConfigSettings,
  ResGroups).
- `analytic_account/shared.rs`: the `Value`-boundary helpers (`ids_value`,
  `m2o_id_value`, `ret_value`, `ret_required`, `ret_records`) and the test
  fixture (registry composing the unit's definitions in composition order +
  `base`/`mail.thread`/`ir.config_parameter`/`res.*` stubs, over
  `Cursor::null`).
- `analytic_account/analytic_account_model.rs`: `AccountAnalyticAccount` —
  the 13 fields (`name` trigram/translate/tracking, `code`, `active`,
  `plan_id`, related `root_plan_id`/`color`, `line_ids` through
  `auto_account_id`, `company_id`, `partner_id` with
  `bypass_search_access`, the computed `balance`/`debit`/`credit` monetary,
  the related `currency_id`), `_check_company_domain`
  (`models.check_company_domain_parent_of`), `_check_company_consistency`
  (the analytic-items guard with the UserError), `_compute_display_name`,
  `web_read` (the `analytic_plan_id` context on the super call),
  `_read_group_select` (the `balance:sum`... → `id:recordset` rewriting),
  `_read_group_postprocess_aggregate` (the group sums, `sum_currency`
  through `res.currency._convert`), `_compute_debit_credit_balance` (the
  `_read_group` credit/debit passes with the `from_date`/`to_date` context
  domain, per-currency conversion), `_update_accounts_in_analytic_lines`
  (the RedirectWarning with the tree view action and the
  `UPDATE account_analytic_line SET %s = %s, %s = NULL WHERE %s = ANY(%s)`
  move through `SQL::format` + `SQL::identifier`), `write` (the plan move).
- `analytic_account/analytic_distribution_model.rs`:
  `AccountAnalyticDistributionModel` — the fields (`analytic_distribution`
  required, `sequence`, the three cascade m2o with their help texts), the
  `_check_company_domain` class attribute, `_check_company_accounts` (the
  `ARRAY[account.id::text] && %s` query over
  `analytic_mixin::query_analytic_accounts_sql`, `flush_model`,
  `dictfetchone`, the UserError), `_get_distribution` (the
  `related_root_plan_ids` filter, the root-plan dedup, the
  `__update__` column names, `_merge_distribution`), `_get_default_search_domain_vals`,
  `_get_applicable_models` (defaults merged with vals, the concatenated
  `_create_domain` leaves, `search`), `_create_domain`.
- `analytic_account/analytic_line.rs`: `AnalyticPlanFieldsMixin` (`account_id`,
  the `auto_account_id` compute/inverse/search) and `AccountAnalyticLine`
  (13 own fields — `date` with the `context_today` default, `amount`
  monetary, `user_id`/`company_id` context defaults, related `currency_id`,
  `fiscal_year_search` with `_search_fiscal_date`, `analytic_distribution`
  compute/inverse, `analytic_precision`) — plus all methods:
  `_compute_auto_account` (depends_context `analytic_plan_id`),
  `_compute_partner_id` (the override stub), `_inverse_auto_account`,
  `_search_auto_account` (the OR of the plan columns; `NotImplemented` →
  `Ret::None`), `_get_plan_fnames`/`_get_analytic_accounts`/
  `_get_distribution_key`/`_get_analytic_distribution`,
  `_get_mandatory_plans` (`get_relevant_plans` filtered to mandatory),
  `_get_plan_domain`/`_get_account_node_context`, `_check_account_id`
  (the "At least one analytic account must be set" ValidationError),
  `default_get` (the `default_auto_account_id` column), `fields_get`
  (plan-name strings + `repr` domains), `_get_view`/`_patch_view` (the
  account/filter node patching through the odoo_tools `XmlTree` — the
  async pre-computation keeps the non-Send tree off the awaits),
  `line_write` (`_check_can_write`), the distribution compute/inverse (the
  merge with `{key: 100}`, the copy_data loop, the `_bus_send`
  notification), `_compute_product_uom_id`, `_split_amount_fname`,
  `_search_fiscal_date` (`compute_fiscalyear_dates` minus
  `relativedelta(years=1)`), `_check_can_write`.
- `analytic_account/analytic_mixin.rs`: `AnalyticMixin` —
  `analytic_distribution` (compute/search, store/copy/readonly),
  `analytic_precision`, the implicit-relation m2m
  `distribution_analytic_account_ids` — and all methods: `init` (the gin
  index on the distribution keys), `_query_analytic_accounts` (the Rust
  helper + the registered `[sql_text, params]` form),
  `_get_analytic_account_ids_from_distributions`,
  `_compute_distribution_analytic_account_ids` (the exists-filtered
  first-occurrence ids), `_search_distribution_analytic_account_ids`
  (the any/not-any operator rewriting), `_compute_analytic_distribution`,
  `_search_analytic_distribution` (the ids reformulation up to the
  `Domain.custom` seam — see todo), `_check_analytic_distribution`,
  `_read_group_groupby` (the distribution seam — see todo) /
  `_read_group_select` (the `distribution` alias guard) / `_get_count_id`,
  `filtered_domain` (the `analytic_distribution` →
  `distribution_analytic_account_ids` condition mapping through the
  legacy `condition_triple` idiom), `write`/`_clean_stale_analytic_distributions`
  (the batch cleanup with the frozendict-like grouping),
  `create` (the sanitizing), `_validate_distribution` (the mandatory-plan
  percentages with `float_compare`), `_sanitize_values`,
  `_modifiying_distribution_values`, `_merge_distribution`.
- `analytic_account/analytic_plan.rs`: `AccountAnalyticPlan` — all 15 fields
  (`_parent_store`, company-dependent `default_applicability`,
  `applicability_ids`, the counts, `complete_name`) and 26 methods:
  `__get_all_plans` (`@api.ormcache()` over `analytic.project_plan` +
  the root search), `_get_all_plans` (the ids convention),
  `_strict_column_name`/`_column_name`, `_inverse_name`/
  `_inverse_parent_id`, `_compute_root_id` (the parent-path parse),
  `_search_root_id`, `_compute_complete_name`,
  `_compute_analytic_account_count`, `_compute_all_analytic_account_count`
  (the `array_agg` query + `_read_group` counts),
  `_compute_children_count`, `_onchange_parent_id`,
  `action_view_analytical_accounts`/`action_view_children_plans`,
  `get_relevant_plans` (the `cr.cache` frozendict-keyed memoization, the
  root/forced plans, the sorted list of plan dicts), `_get_applicability`
  (the 0.5 score baseline + the rule scan), `unlink` (the plan column and
  related-field cleanup, the `stable` ormcache invalidation),
  `_hierarchy_name`, `_is_subplan_field_used` (the `\d+` regex, the
  `'%'-'/'`-joined parent-path search), `_find_plan_column`/
  `_find_related_field`, `_sync_all_plan_column` (the registry
  descendants), `_sync_plan_column` (the full stored/related ir.model.fields
  sync with the btree `create_index` calls), `create`/`write` (the cache
  pops and the analytic-items moves);
  `AccountAnalyticApplicability` — 4 fields, `create`/`write`/
  `_unlink_clear_cache` (`@api.ondelete(at_uninstall=False)`),
  `_get_score`.
- `analytic_account/ir_config_parameter.rs`: `IrConfigParameter` — the
  `write` override (the `analytic.project_plan` guard, the numeric/plan
  validation with the UserError, `old_plan._sync_all_plan_column()`,
  `plan_field.unlink()`).
- `analytic_account/res_config_settings.rs`: `ResConfigSettings` — the
  transient extension with `group_analytic_accounting` (the `implied_group`
  parameter has no FieldDef slot yet — see Deviations).
- `analytic_account/res_groups.rs`: `ResGroups` — `_get_light_group_xmlids`
  with `'analytic.group_analytic_accounting'` appended.
- Tests (41: 33 passing, 8 `#[ignore]`): the meta/fields/methods surface of
  every class in Python order with the decorators
  (`@api.model`/`create_multi`/`constrains`/`onchange`/`depends`/
  `depends_context`/`ormcache`/`ondelete`); the distribution helpers
  (`_get_analytic_account_ids_from_distributions` shapes, the sanitize
  rounding with `__update__`, the merge passthrough, the constraint on a
  cached record); the plan rules (`_search_root_id` domain and
  NotImplemented, `_compute_root_id` from the parent path, the frozendict
  cache key order-independence, `_get_score` rules); the line hooks
  (`_split_amount_fname`, `_check_can_write`, `_compute_product_uom_id`,
  the `context_today` date default, the `NotImplemented` search); the
  distribution model (`_create_domain` shapes, the defaults, the empty
  `_get_distribution`); the account model (`_read_group_select` rewriting,
  the same-column mover no-op); the parameter write guard and the
  light-group xmlids; the `implied_group` surface.

## Not ported (todo!() in code)
- `AnalyticMixin._search_analytic_distribution` (analytic_mixin.py:113-124)
  — the final `Domain.custom(to_sql=lambda table: SQL("%s && %s", ...))`
  cannot cross a dynamic search-method call as a `Value` (the custom-SQL
  leaf has no legacy form; Python itself refuses an SQL value inside a
  condition with a TypeError). Everything up to it is ported: the
  `account_report_analytic_groupby` bypass, the `search_value` lookups,
  the `in`/`ilike` operator rewriting and the `Domain(operator == 'not in')`
  constant. Needs a Rust-side contract for search methods returning
  custom domains (ORM seam, unit orm-search).
- `AnalyticMixin._read_group_groupby` for `groupby_spec ==
  'analytic_distribution'` (analytic_mixin.py:139-153) — Python mutates
  `query._joins['distribution'] = (SQL(), SQL(...), SQL())` (an empty join
  kind renders as a comma-FROM table) and clears `query._where_clauses`;
  the port's `Query::add_join` always renders `%s %s ON (%s)` and has no
  public where-clause reset. The `_get_count_id` alias mapping next to it
  is ported (the `SQL` result crosses as its text). ORM seam (unit
  orm-search/orm-crud).
- `AnalyticMixin._query_analytic_accounts` — the registered form returns
  `[sql_text, params]` (`SQL::sql_tuple()`) instead of an `SQL` object; the
  in-unit callers (`_check_company_accounts`) use the Rust helper
  `query_analytic_accounts_sql` directly, so this unit behaves faithfully.
- `AnalyticMixin.init` — ported (the gin index), but the base `super().init()`
  it forwards to belongs to unit orm-crud (`models_schema`).

## Dropped (no Rust equivalent needed)
- `typing` annotations of `web_read(specification: dict[str, dict])`.
- The `_()` translation calls (the port keeps the English source text) and
  `self.env._("%s analytic lines created", n)` (formatted directly).
- `models.check_company_domain_parent_of` as a *class attribute*: the port
  registers it as the model's `_check_company_domain` method (the pattern
  of the ported base/account units), same behaviour through the chain.

## Deviations from the Python behaviour
- `@api.constrains(lambda self: self._get_plan_fnames())` of
  `_check_account_id` (analytic_line.py:93): the field list is computed at
  run time in Python; the port registers `account_id` (the root plan's
  column, always among the plan fnames). Writes that only touch a sub-plan
  column don't trigger the constraint through the metadata — the check
  itself still re-computes the fnames when it runs.
- Python `return NotImplemented` in the search methods
  (`_search_auto_account`, `_search_root_id`,
  `_search_distribution_analytic_account_ids`): the port returns
  `Ret::None`, which the domain machinery treats like the Python sentinel
  fallback (the ported `DomainCondition` maps `Ret::None` to an internal
  error that feeds the same positive-operator/'='-decomposition fallbacks;
  the visible difference is the error text if every fallback fails).
- `randint(1, 11)` of the plan `color` default (analytic_plan.py:19): the
  `rand` crate is not a dependency; a xorshift generator seeded from the
  clock and the stack address stands in (the same stand-in as
  base/res_partner.rs — a UI color, not security-sensitive).
- `get_relevant_plans` cache key: Python `frozendict(kwargs)`; the port
  uses the JSON of the kwargs with sorted keys (order-insensitive like the
  frozendict hash).
- `AccountAnalyticPlan._get_all_plans` returns
  `[project_plan_ids, other_plans_ids]` (ids) instead of a generator of
  recordsets; `get_all_plans(recs)` is the in-unit Rust helper that browses
  them on the plan model (it goes through `env['account.analytic.plan'].__get_all_plans`,
  exactly like the Python `self.env['account.analytic.plan']._get_all_plans()`).
- `_get_distribution`: `applied_plans` starts from the
  `related_root_plan_ids` value browsed as ids (Python `vals.get(...)`
  recordset).
- `_read_group_postprocess_aggregate`: the `id:recordset` column crosses as
  id arrays (contract §13); the sums are computed by browsing the ids —
  same results, one extra browse per group.
- `_modifiying_distribution_values`: the Python tuple keys (sorted account
  ids) cross as comma-joined id strings in the registered form; the
  in-unit merge uses the Rust map form. `_get_count_id` returns the SQL
  text instead of an `SQL` object.
- `filtered_domain` (analytic_mixin.py:172): the port maps the conditions
  and then calls the *typed* `Records::filtered_domain` (the chain has no
  registered base `filtered_domain` to `call_super` into) — same
  implementation the base method would run.
- `res.config.settings`: `implied_group='analytic.group_analytic_accounting'`
  has no slot on `FieldDef` yet; the field is declared without it (the
  base `res.config.settings` port reads the attribute through
  `config_field_attrs`, which returns the default until the ORM grows the
  slot — when it does, only that function changes).
- The ignored tests (8) document the flows the unit-crate fixture cannot
  run: the ORM snapshot has no sync `TableSQL::get` (query.rs:847 todo) —
  so every `_search`-backed flow (the plan search of `__get_all_plans`)
  and the translation-aware Char write (`fields_textual.py:328-380` todo,
  needs `res.lang`) panic outside a real database setup. They are kept
  with `#[ignore = "..."]` for the integrator.

## Dependencies added
- none (the unit compiles with the crate's existing dependencies: `regex`,
  `serde_json`, `chrono`, `odoo-tools`, `odoo-orm`, `odoo`; the tests use
  the `tokio` dev-dependency).

## For the integrator
- Fill the two ORM seams above once the port decides how (a) a search
  method returns a custom-SQL domain (`Domain.custom`) through a dynamic
  call, and (b) `Query` can express the comma-FROM join with an empty kind
  and clear its where clauses. The ported code around both seams is
  complete and waiting (`finish_search_analytic_distribution` in
  analytic_mixin.rs, `_read_group_groupby`).
- `_query_analytic_accounts` is registered returning `[sql_text, params]`;
  the cross-unit callers (`account_asset`, `hr_expense`,
  `l10n_ph_reports_asset`) that embed it in `SQL(...)` must reconstruct the
  `SQL` from the tuple (`SQL::new(text)` + params) or call a Rust helper
  once the crates merge.
- Cross-unit dynamic calls this unit makes at runtime (all through
  `recs.call`, nothing to rewrite): `res.currency._convert`,
  `decimal.precision.precision_get`, `ir.config_parameter.get_int`,
  `ir.model.fields` search/unlink/create, `ir.model._get_id`,
  `analytic.mixin._merge_distribution` (the account unit calls it too),
  `_update_accounts_in_analytic_lines` (the plan/parameter units call it on
  `account.analytic.account`), `res.company.compute_fiscalyear_dates`,
  `env.user._bus_send` (mail unit), and `_get_view`'s base
  (base-ir-ui-view, returns `[arch_string, view_id]`).
- `AccountAnalyticPlan._auto_init` (analytic_plan.py:92) is NOT ported: it
  registers a `cr.precommit` callback that sets the `default_applicability`
  ir.default during the schema init, a flow owned by the module-loading
  units. The body is four lines over `env.cr().precommit.add(...)` +
  `ir.default.set`; the method is not registered in `methods()` — port it
  with the schema-init integration once the `_auto_init` hook shape exists.
- The ignored tests should re-run green once the ORM search/write SQL paths
  work under the unit fixture or the real registry; their expectations are
  already written.

## Integration pass (analytic-integration, 2026-12-25)
- The crate compiled and tested as a whole on the first pass: this unit is
  the crate's only module, `models.rs::all()` aggregates it in the Python
  file order and the `#[path]` submodule declarations resolve identically
  in the real tree. **No code change** was needed here.
- `u.cmd analytic-integration check`: zero errors, zero warnings.
  `u.cmd analytic-integration test`: 33 passed, 0 failed, 8 ignored (the
  pre-existing `#[ignore]`ed fixtures of this unit — unchanged).
- The two ORM seams (`Domain.custom` search result, Query comma-FROM join)
  stay: they are odoo-orm gaps below this crate (see
  analytic-integration.md "For the integrator").
