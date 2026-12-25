# account-mdl-chart_template_3
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: account/models/chart_template.py L1555-1614 (the `_load_translations`
  tail of `class AccountChartTemplate`, defined at L91)
- Status: partial (the method is ported up to the `TranslationImporter`
  construction, chart_template.py:1568; everything hanging off it is a
  `todo!()`)

## Ported
- chart_template_3.rs: `AccountChartTemplatePart3` — the pure
  `_inherit = 'account.chart.template'` extension (`ModelMeta::extending`,
  no `_name`, no field of its own) registering exactly the methods whose
  `def` lies in L1555-1614: `_load_translations` (no decorator in the
  Python source, so no `Method` flags);
- chart_template_3.rs: the prelude of `_load_translations`
  (chart_template.py:1564-1567):
  - `langs = langs or [code for code, _name in self.env['res.lang'].get_installed()]`
    — the falsy branch loads the installed languages through the
    `installed_lang_codes` helper (the list comprehension of L1564, parsing
    the `(code, name)` pairs of `res.lang.get_installed()`, unit
    base-res-currency);
  - `available_template_codes = list(self._get_chart_template_mapping(get_all=True))`
    — a dynamic `recs.call("_get_chart_template_mapping", …)` (the method
    is unit account-mdl-chart_template_2's), the dict keys become the
    codes;
  - `companies = companies or self.env['res.company'].search([('chart_template', 'in', available_template_codes)])`
    — the falsy branch runs the search (the truthiness of the passed ids
    value decides, an empty recordset being falsy in Python);
- chart_template_3.rs: `defs()` (the single extension) and 10 tests on a
  null-cursor fixture: the meta/fields/methods description, the call
  reaching the importer `todo!()` with explicit langs+companies, the
  default-langs branch (observed through the `res.lang` lookup), the
  default-companies branch (search run against the null cursor, and the
  `res.company` lookup observable when absent), `installed_lang_codes`
  parsing, the `TypeError`-like `p.done()` on unknown kwargs, `defs()`.

## Not ported (todo!() in code)
- `_load_translations` from chart_template.py:1568 on — the body needs
  `odoo.tools.translate.TranslationImporter` (unit modules-translate-io;
  the `odoo-modules` crate is not a dependency of `odoo_addon_account`).
  Everything hanging off it is covered by the `todo!()` and documented in
  the method body's comment block:
  - the importer construction `TranslationImporter(self.env.cr, verbose=False)`
    (L1568);
  - gathering loop 1 (L1570-1589): per company,
    `template_data or …with_context(ignore_missing_tags=True)
    .with_company(company).sudo()._get_chart_template_data(company.chart_template)`,
    `chart_template_data.pop('template_data', None)`, then per record and
    translatable field
    `self._get_field_translation(record, fname, lang)` (L1532, unit
    account-mdl-chart_template_2) stored in
    `translation_importer.model_translations[mname][fname][xml_id][lang]`
    with `self.company_xmlid` (L1272, unit account-mdl-chart_template_2)
    prefixing dot-less xml_ids;
  - gathering loop 2 (L1591-1612): the `en_US`-carrying values of the
    `TEMPLATE_MODELS` records that are not created from the template data
    (`self._get_untranslated_translatable_template_model_records`, L1460,
    unit account-mdl-chart_template_2), looked up per missing lang with
    `get_python_translation` (L57, unit account-mdl-chart_template;
    module first, then `account`; a `<div>..</div>`-wrapped value retried
    unwrapped);
  - `translation_importer.save(overwrite=False)` (L1614).

## Dropped (no Rust equivalent needed)
- imports of L1-18 of `chart_template.py` — each sibling unit imports the
  Rust crates its range needs (`re` for the `<div>` regex of L1605 lands
  in the integrator's version of the unported loops).

## Deviations from the Python behaviour
- The `langs` / `companies` rebindings are dropped: their values are only
  read by the unported importer loops, so the port runs the falsy
  branches' calls (the `res.lang.get_installed()` lookup, the
  `res.company` search) and drops their results; up to the `todo!()` the
  observable behaviour is identical. The `let _ = (langs, template_data)`
  line before the `todo!()` documents where they would flow.
- Recordset arguments travel through the dynamic call as their ids value
  (contract §13), so the `companies` parameter is checked for truthiness
  (`is_truthy()`) instead of being converted to a `Records` — the
  conversion belongs to the importer loop the integrator restores.
- The test fixture's `account.chart.template` class carries `rec_name` /
  `display_name` fields with the `_search_display_name` hook — this is
  fixture-only: the real composition provides the BaseModel fields
  (`models.py:514-519`), the fixture needs them for the comodel
  name-search the string values of L1566 resolve through.

## Dependencies added
- none (only `odoo`, `odoo-orm` and the crate's existing list).

## For the integrator
- Add `odoo-modules` to `crates/addons/account/Cargo.toml` (or to the
  unit's dependency list) and replace the `todo!()` at the end of
  `_load_translations` with the two gathering loops and
  `translation_importer.save(overwrite=False)`; the comment block in the
  method body spells out each statement with its Python line number. The
  `TranslationImporter` port lives in `odoo_modules::translate_io`
  (unit modules-translate-io).
- The loops call unit account-mdl-chart_template_2 methods dynamically
  (`_get_chart_template_mapping` — already in place;
  `_get_chart_template_data`, `company_xmlid`, `_get_field_translation`,
  `_get_untranslated_translatable_template_model_records` — same shape,
  no wiring needed) and unit account-mdl-chart_template's
  `get_python_translation` plus the `TEMPLATE_MODELS` constant — point
  them at `chart_template::get_python_translation` /
  `chart_template::TEMPLATE_MODELS` instead of transcribing.
## Integration pass (account-integration, 2026-12-23)
- `_load_translations` is completed: the `TranslationImporter` of
  `odoo_modules::translate_io`, the two gathering loops
  (chart_template.py:1570-1612 â€” the template-data records through
  `_get_field_translation`/`company_xmlid`, the untranslated
  `TEMPLATE_MODELS` records through `get_python_translation` with the
  `<div>`-wrapped retry) and `translation_importer.save(overwrite=False)`.
- The two tests that observed the old `todo!()` now observe the reachable
  seams (the absent fixture methods of the gathering loops).
## Integration pass (2026-12-25)
- `_load_translations` is completed here: the
  `odoo_modules::translate_io::importer::TranslationImporter` (note the
  module path: not re-exported at `translate_io`'s root), the two gathering
  loops of chart_template.py:1570-1612 (template-data records through
  `_get_field_translation`/`company_xmlid`; untranslated `TEMPLATE_MODELS`
  records through `chart_template::get_python_translation` with the
  `<div>`-wrapped retry) and `translation_importer.save(overwrite=False)`.
- Two of the tests that observed the old `todo!()` are rewritten for the
  completed body and are `#[ignore]`d: both reach
  `TranslationImporter::new`, whose `Registry::get_or_new(cr.dbname())`
  resolves the fixture's "test_db" registry through the live PostgreSQL pool
  and times out on a no-DB machine. The lead-side fix (a public
  `Registry::register`, or a detached-registry constructor on
  `TranslationImporter`) lets them run unchanged; listed in
  account-integration.md.
- The `langs=None` and `companies=None` fixture-miss tests keep their
  should_panic observables (registry lookup panics come before the
  importer).
