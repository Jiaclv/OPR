# account-mdl-chart_template
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: account/models/chart_template.py L1-88
- Status: partial (`get_python_translation` is a `todo!()`)

## Ported
- chart_template.rs: the five module-level constants — `TEMPLATE_MODELS`
  (L22-29), `TEMPLATE_DATA_KEYS` (L31, a Python `frozenset` kept as an
  unordered `&[&str]`), `TAX_TAG_DELIMITER` (L33), `SYSCOHADA_LIST`
  (L35-36), `CHART_TEMPLATE_COUNTRY_FALLBACK` (L38-54);
- chart_template.rs: `preserve_existing_tags_on_taxes(env, module)`
  (L64-68) — the `ir.model.data` search and the
  `update ir_model_data set noupdate = TRUE where id in %s` statement,
  fully ported;
- chart_template.rs: the `@template` decorator (L71-88) as the
  `TemplateFunc` struct (the `_module` / `_l10n_template` attributes
  travel next to the wrapper function, which Rust has no equivalents
  for), with `BoxedTemplateFuture` / `UnaryTemplateFn` / `TemplateFn`
  types, the `template()` constructor (the argument-dropping wrapper of
  L73-78 + the Python defaults `model='template_data'`, `demo=False`) and
  `template_generic()` (the `template=None` pass-through form),
  `TemplateFunc::call` (the `wrapper(self, template_code)` shape the
  loaders use at L854/L875);
- chart_template.rs: `defs()` — the range declares no model class, so it
  registers nothing (`class AccountChartTemplate` starts at L91);
- 11 tests (null-cursor fixture): the five constant tables against the
  Python values, the decorator attributes/defaults, the wrapper's
  argument dropping and pass-through, the empty-search path of
  `preserve_existing_tags_on_taxes`, `defs()`.

## Boundary note
- The `def` lines of L1-88 define no model: `class
  AccountChartTemplate(models.AbstractModel)` starts at L91, so the
  defining `ModelDef` of `account.chart.template` belongs to unit
  account-mdl-chart_template_2 (plan range L91-1553) and the
  `_load_translations` tail (L1555-1614) to account-mdl-chart_template_3.

## Not ported (todo!() in code)
- `get_python_translation(module, lang, value)` (L57-61) — the body needs
  `odoo.tools.translate.code_translations.get_python_translations`
  (unit modules-translate-io; the `odoo-modules` crate is not a
  dependency of `odoo_addon_account`). Signature kept:
  `fn(&str, &str, &str) -> OdooResult<Option<String>>` (the generic-locale
  fallback of L59-60 is documented in the doc comment).

## Dropped (no Rust equivalent needed)
- imports of L1-18 (`ast`, `csv`, `defaultdict`, `cache`/`wraps`,
  `getmembers`, `deepcopy`, `logging`, `re`, the `odoo.*` imports) — the
  file-level imports belong to the parts that use them; each sibling unit
  imports the Rust crates its range needs.
- the module logger `_logger` (L20) — no statement of L1-88 logs; the
  logger name `odoo.addons.account.models.chart_template` is used by the
  sibling units' `log::` macros (Python `_logger.warning/exception` at
  L192, L284, L642, all outside this range).

## Deviations from the Python behaviour
- The decorator representation: Python attaches `_module` /
  `_l10n_template` to the wrapper function object; the port has no
  function objects, so a decorated function is a `TemplateFunc` struct and
  the loaders read the attributes from it. Callers of L854/L875
  (`func(self, template_code)`) become `TemplateFunc::call`.
- `template()` in Rust takes the wrapped function explicitly (Python
  decorates by name) and derives `_module` from an explicit `module`
  argument instead of `get_resource_from_path(func.__globals__['__file__'])`
  (no function globals in Rust) — the Python fallback to `'account'`
  corresponds to passing `"account"`.
- `template=None` (pass-through wrapper, L75-78's false branch) is the
  separate `template_generic()`; no module of the tree uses that form
  today (verified: no `@template()` / `@template(None)` anywhere).
- `TEMPLATE_DATA_KEYS` keeps the literal order of the Python set literal;
  Python's `frozenset` has no order and consumers do set membership /
  difference (chart_template.py:565, unit account-mdl-chart_template_2).

## Dependencies added
- none (only `odoo`, `odoo-orm` and the crate's existing list).

## For the integrator
- Fill `get_python_translation` (L57-61) once `code_translations` is
  reachable: either add `odoo-modules` to `crates/addons/account/Cargo.toml`
  and call `odoo_modules::translate_io::code_translations`, or move the
  helper. Users: `_load_translations` L1604/L1607 (unit
  account-mdl-chart_template_3) and l10n template units.
- The sibling units and the future l10n template units should reference
  `chart_template::TEMPLATE_MODELS`, `TEMPLATE_DATA_KEYS`,
  `TAX_TAG_DELIMITER`, `SYSCOHADA_LIST`,
  `CHART_TEMPLATE_COUNTRY_FALLBACK` instead of transcribing them (unit
  crates are invisible to each other, so they may have transcribed local
  copies — unify here).
- `_template_register` (L96-115, unit account-mdl-chart_template_2) should
  group this unit's `TemplateFunc` values by `(demo, template, model)` and
  read `_module` from them (L873/L886 are `func._module` in Python); the
  l10n units declare their functions as `fn(&Records) ->
  BoxedTemplateFuture` and apply `chart_template::template(func, code,
  model, demo, module)`.
## Integration pass (account-integration, 2026-12-23)
- `get_python_translation` is implemented via
  `odoo_modules::translate_io::code_translations()` (the `odoo-modules`
  dependency was added to the crate; the generic-locale fallback included).
- `TEMPLATE_MODELS`/`TEMPLATE_DATA_KEYS`/`TAX_TAG_DELIMITER`/
  `CHART_TEMPLATE_COUNTRY_FALLBACK` are the canonical constants â€”
  `chart_template_2.rs` re-exports them now.
