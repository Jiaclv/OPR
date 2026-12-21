# modules-convert
- Crate: crates/core/odoo-modules (unit scratch crate `porting/tmp/units/modules-convert`)
- Source: tools/convert.py
- Status: complete

## Ported
- convert.rs: module entry — `ConvertMode`, `IdRef`, `ParseError` (+`parse_error`,
  `is_parse_error`, `is_validation_error`), `Pytz`, `_get_eval_context`, `_process`
  (an `impl XmlImport` method, as in the Python `_eval_xml` inner function),
  `_fix_multiple_roots`, `str2bool`, `nodeattr2bool`, `_eval_xml`, `XmlFile`,
  `convert_file`, `convert_csv_import` (+ the testable `csv_split_fields_and_datas`
  core), `convert_xml_import`; lxml-builder helpers (`element`, `field_element`,
  `element_with_attrs`, `set_tag`, `children_with_tag`, `has_attr`, `ret_records`,
  `ret_value`, `ids_value`); 13 `#[test]`s (str2bool, nodeattr2bool,
  _fix_multiple_roots, the eval context and eval-context expressions, _eval_xml
  field kinds/errors/xml-type, _process xmlid references, ParseError recognition,
  CSV field/row handling).
- convert/xml_import.rs: the `xml_import` class → `XmlImport` with every method of
  the Python class: `__init__` (`new`), `env` / `noupdate` properties, `next_sequence`,
  `make_xml_id`, `_test_xml_id`, `id_get`, `model_id_get`, `get_env`, `parse`,
  `_tag_root` (the `_tags` dict became a `TagKind` match), `_tag_delete`,
  `_tag_function`, `_tag_menuitem`, `_tag_record`, `_tag_template`, `_tag_asset`,
  `DATA_ROOTS`. Model access goes through the ORM contract (`env.model(...)`,
  `Records::call`, `Records::get`, `env.ref_`, `with_context`, `browse`), as
  ORM_DESIGN.md §6 prescribes.

## Not ported (todo!() in code)
- None. Every Python symbol has a Rust body. The cross-unit gaps below are call
  sites that compile and resolve at run time through the ORM dispatcher (the
  `call`s panic until the ORM units land), plus the safe_eval callable hook
  described under "For the integrator".

## Dropped (no Rust equivalent needed)
- `__all__ = ['convert_file']` — Python import machinery.
- `warnings.warn(...)` (the `kind` deprecation and the `type=base64` deprecation)
  — Python warnings machinery; both sites log instead.
- `import jingtrang` / the `pyjing` subprocess branch of `convert_xml_import` —
  Java-based RelaxNG error reporting, only reached when jingtrang is installed.
- `pprint.pformat(getattr(err, 'context', None))` — the port's `OdooError` carries
  no `.context`; the message always uses `'-no context-'`.
- `report` parameter of `convert_xml_import` — unused in the Python body as well
  (kept in the signature).

## Deviations from the Python behaviour
- **Eval contexts cannot host callables** (`convert.rs:_get_eval_context`,
  `get_env`): Python puts `ref=self.id_get`, `obj=env[model].browse` and the
  `Command` class into the `safe_eval` context. The Rust `safe_eval` (unit
  tools-c) has no hook to inject host callables, so these three are inserted as
  marked `__odoo_builtin__` values (`convert.id_get`, `convert.obj.browse`,
  `odoo.fields.Command.<name>`) that fail with `'<fq>' is not callable` when an
  expression uses them. All other context entries (`time`, `DateTime`,
  `datetime`, `timedelta`, `relativedelta`, `version`, `pytz.timezone`) evaluate
  like in the Python (`pytz.timezone` maps onto the whitelisted
  `dateutil.tz.gettz`; `version` is `release::SERIES` = `"20.0"`).
- **RelaxNG validation skipped** (`convert_xml_import`): the Python validates
  each document against `import_xml.rng` and raises on failure. No Rust
  dependency provides an RNG engine, so the check is skipped with a comment at
  the site; the sxd parser is still strict XML.
- **Parse error messages lose the source line**: lxml tracks `sourceline` and
  `docinfo.URL`; sxd-document tracks neither. Messages keep the
  `"while parsing <file>:-..."` shape with the file name and `-` as the line.
  `is_parse_error` recognises ParseErrors by their `"while parsing "` message
  prefix (both Python constructors build messages that way).
- `_tag_delete` catches `OdooError::Internal` where the Python catches
  `ValueError` (the port maps ValueError to Internal); other error kinds
  propagate, as in the Python.
- `get_env` errors on a `uid` attribute that does not resolve to an integer id
  (the Python would pass `False` into `env(user=...)`); the `context` attribute
  that does not evaluate to a dict errors instead of raising TypeError.
- `tostring(method='html')` has no HTML serialization mode in odoo-tools; the
  XML serializer is used for `type="html"` fields.
- `convert_csv_import` builds the failure message with `format!` instead of
  `env._(...)` (the translation lookup, unit modules-translate); the message
  text is the untranslated source string.
- `_tag_asset` skips the record `id` attribute when the `<asset>` has none (the
  Python would crash inside lxml's Element constructor).
- An empty `use` attribute in `_eval_xml`'s search branch is treated as absent
  (the Python keeps `''` and would fail the lookup); `_tag_record` keeps the
  Python `or 'id'` semantics.

## Dependencies added
- None. `odoo-orm` was already a dependency of the real crate; the unit scratch
  manifest needed the missing shim line (see below).

## For the integrator
- **safe_eval host callables**: `_get_eval_context` and `get_env` insert
  `ref` / `obj` / `Command` as inert marked values (see deviations). Add a
  host-callable registry to `odoo-tools/src/safe_eval` (unit tools-c) and route
  the three entries through it — the marked fqs (`convert.id_get`,
  `convert.obj.browse`, `odoo.fields.Command.*`) name the intended targets.
  File: convert.rs:~150 (`command_value`, `_get_eval_context`), convert.rs
  `_eval_xml` does not need changes once the hook exists; xml_import.rs
  `get_env` (~line 272) rebuilds the `ref` entry.
- **Unit crate manifest**: `make_unit_crates.ps1` writes `Without`-crates out of
  the unit's `[dependencies]` *before* the shim check, so the odoo-orm shim
  (deps/odoo-orm, already a workspace member) is never referenced. I added
  `odoo-orm = { path = "deps/odoo-orm" }` to `porting/tmp/units/modules-convert/Cargo.toml`
  by hand (regenerating the unit crate drops the line again). The real
  crates/core/odoo-modules/Cargo.toml already has odoo-orm — nothing to do
  there. Consider fixing the script (`$skip` check should not cover shimmed
  crates) and the shim path prefix (`'../deps/'` should be `'deps/'`).
- ORM methods called by name through `Records::call` (they resolve once the
  orm-* units land): `search`, `read`, `unlink`, `search_count`, `exists` (via
  `env.ref_`), `_xmlid_to_res_model_res_id`, `_load_xmlid`, `_load_records`,
  `load`. Field reads through `Records::get` (`act.type`, `act.name`, `menu.id`,
  per-record `f_use` in the many2many branch).
- `env.cr().commit()` (`import_partial`) and `env.cr().execute_raw()` (.sql
  files) need the real cursor plumbing of odoo::sql_db (already implemented).
- The `.sql`/`.csv`/`.xml` dispatch of `convert_file` uses
  `odoo_tools::misc::file_open(path, mode, &[], &[])` — the transaction-scoped
  `temporary_paths` of the Python `file_open(env=...)` is not available; wire
  it if the ORM lands per-transaction temp dirs.
