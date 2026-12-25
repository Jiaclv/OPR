# analytic-integration
- Crate: odoo_addon_analytic (the whole `crates/addons/analytic/**`)
- Source: `odoo/addons/analytic/models/` — the 8 files of the package
  (analytic_account.py 235, analytic_distribution_model.py 98,
  analytic_line.py 288, analytic_mixin.py 323, analytic_plan.py 495,
  ir_config_parameter.py 29, res_config_settings.py 10, res_groups.py 13) —
  the single porting unit analytic-mdl-analytic_account
- Status: complete — the crate compiled and tested as one unit on the first
  pass; the remaining `todo!()`s are documented ORM seams owned by lower
  crates.

## Integration pass (what was connected)
- Nothing to rewrite: the crate is one unit. `models.rs::all()` aggregates
  `analytic_account::defs()` and the aggregator lists the 10 classes in the
  Python file order (the `#[path]` submodule declarations resolve the same
  in the real tree — they were written for it). The helpers
  (`shared::ids_value` / `ret_value` / …) have a single owner
  (`models/analytic_account/shared.rs`); no unit copies. No in-crate
  cross-unit `todo!("(unit …)")` seams: the two analytic_mixin seams are
  ORM-level, not cross-unit.
- Note on the scratch crate deps: the integration unit's Cargo.toml carries
  only `odoo_addon_base` as an addon dependency (the real crate also lists
  `odoo_addon_mail` / `odoo_addon_uom` from the scaffold) — the sources
  import neither, so the check is faithful; the scaffold lines stay in the
  real Cargo.toml for the Python dependency declaration.
- Verification: `u.cmd analytic-integration check` — zero errors, zero
  warnings; `u.cmd analytic-integration test` — 33 passed, 0 failed,
  8 ignored (the unit's pre-existing `#[ignore]`ed fixtures, documented in
  the unit status file: the ORM search/translation paths they need are
  snapshot todos).

## Not ported (todo!() still in code — by owner)
- `AnalyticMixin._search_analytic_distribution` tail
  (analytic_mixin.py:113-124, `finish_search_analytic_distribution`) — a
  `Domain.custom(to_sql=…)` result cannot cross a dynamic search-method
  call as a `Value` (odoo-orm, needs a Domain-Custom token; the same gap
  the account-integration report lists for `account.tax.name_search`).
- `AnalyticMixin._read_group_groupby` for `analytic_distribution`
  (analytic_mixin.py:139-153) — the port's `Query` cannot render the
  comma-FROM join (empty join kind) nor clear its where clauses
  (odoo-orm `Query` API gap).
- Everything else in the crate is ported (the unit's "Not ported" note about
  `_query_analytic_accounts` / `init` describes wire-shape conventions, not
  missing code).

## Dropped (no Rust equivalent needed)
- (unchanged from the unit status file)

## Deviations from the Python behaviour
- (unchanged from the unit status file; including the `randint(1, 11)`
  xorshift stand-in of the plan `color` default — `rand` is not a
  dependency of this crate; with the lead's approval for a
  `rand = { workspace = true }` line the stand-in can become
  `rand::rng().random_range(1..=11)` like utm's `_default_color` now is)

## Dependencies added
- none (the crate's Cargo.toml is untouched this pass).

## For the integrator / the lead
- The two ORM seams above (Domain-Custom search results; Query comma-FROM
  join + where-clause reset) — analytic_mixin.rs holds the completed code
  around both (`finish_search_analytic_distribution`,
  `_read_group_groupby`), waiting only for the lower-crate contract.
- `_auto_init` of `account.analytic.plan` (analytic_plan.py:92) is not
  ported: it needs the `_auto_init` / `cr.precommit` hook shape of the
  module-loading units (the unit status file documents the four-line body).
- Cross-unit dynamic calls at runtime (all through `recs.call(...)`,
  nothing to rewrite): `res.currency._convert`,
  `decimal.precision.precision_get`, `ir.config_parameter.*`,
  `ir.model.fields` CRUD, `res.company.compute_fiscalyear_dates`,
  `env.user._bus_send` (mail), `_get_view` base (web/base).
- Account-side extension models
  (`account_analytic_account.py` etc. in the account addon) extend these
  models through the dynamic registry; nothing to wire here.
