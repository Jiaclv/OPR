# upgrade-code
- Crate: none (decision of the lead)
- Source: odoo/upgrade_code/ (23 files, about 11,000 lines)
- Status: scaffolded
## Ported
- The command that drives them: `cli_upgrade_code.rs` (unit cli-dev) lists the
  scripts of the range, resolves `--script`, and walks the addon files of the
  file manager.
## Not ported (todo!() in code)
- `cli_upgrade_code::run_script` stays a `todo!()` (see cli-dev.md): there is
  nothing to run.
## Dropped (no Rust equivalent needed)
- The 21 scripts `17.5-00-example.py` … `20.0-00-search-date-filters.py` and their
  helpers `material_symbols_icons_mapping.py`, `owl3-migration.py`,
  `tools_etree.py`, `tools_js_expressions.py`: `odoo-bin upgrade_code` rewrites
  the **Python, XML and JavaScript source of addons** from an older Odoo
  version to a newer one (ir.model.access → ir.access records, `t-call`
  templates, OWL 2 → OWL 3 JavaScript, material icons, …). The port has no
  Python/JavaScript addon sources to rewrite: an addon of the port is Rust code
  written against the 20.0 API. Porting a source-rewriting script would give a
  tool with no input.
## Deviations from the Python behaviour
- none
## Dependencies added
- none
## For the integrator
- If the port ever gets a migration path for custom addons (Rust code written
  against an older port), these scripts are the Python reference for what
  changed between the versions (`{version}-{name}.py`).
