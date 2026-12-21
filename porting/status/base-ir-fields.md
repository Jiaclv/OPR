# base-ir-fields
- Crate: odoo_addon_base (`crates/addons/base`, file `src/models/ir_fields.rs` + submodules under `src/models/ir_fields/`)
- Source: addons/base/models/ir_fields.py (all, 755 lines)
- Status: complete (one `todo!()` at an unreachable-without-orm-access call site; see below)

## Ported
- ir_fields.rs (entry): `REFERENCING_FIELDS`, `only_ref_fields`, `exclude_ref_fields`, the
  `IrFieldsConverter` abstract model (`ModelDef`, `defs()`), module split.
- ir_fields/errors.rs: `ImportWarning` / `ConversionNotFound` / the `_format_import_error`
  `ValueError`s as the `ImportError` data struct (class name + `exception.args`),
  `ConverterError` (raised exception vs. error-from-below), `format_import_error`, and the
  `error_msg % error_params` formatter (`percent_format`, `%s` / `%r` / `%(key)s` / `%%`,
  with the Python sanitization of the string parameters).
- ir_fields/field_ref.rs: `FakeField` and `FieldRef` (`Def(FieldDef)` / `Fake`), the stand-in
  for the `Field` objects the converters receive (`name`, `type`, `model_name`,
  `comodel_name`, `callable(field.selection)`, `FieldDef` for the ORM conversions).
- ir_fields/converters.rs: all `_str_to_*` converters with the `ConverterFn` signature
  (boolean, integer, float/monetary, json, properties_definition, properties, str_id +
  the char/text/binary/html/reference aliases, date, datetime, selection, many2one,
  many2one_reference, many2many, one2many) and the `to_field` dispatch
  (`getattr(self, '_str_to_<type>')` as a fn-pointer table).
- ir_fields/records.rs: `for_model`'s converter closure (`for_model_convert`, including the
  falsy→False rule, the translated-dict rule, the ValueError field_path enrichment and the
  log callback), `db_id_for`, `_xmlid_to_record_id`, `_referencing_subfield`,
  `_get_import_field_path`, `_get_boolean_translations`, `_get_selection_translations`,
  `_input_tz`.
- ir_fields/methods.rs: the 30 registered methods (Python order, `@api.model` flags kept),
  `methods()`.

## Not ported (todo!() in code)
- `ir_fields.py:552` `flush(xml_id=...)` / `flush(model=...)` — `db_id_for` uses the
  `import_flush` *callable* `load()` smuggles through the context; the port's context cannot
  hold callables. The lookup exists and `todo!()`s when the key is present (until then the
  Python default lambda — a no-op — is the behavior). (unit orm-access)
- `db_id_for` name_create rollback — `savepoint.rollback()` needs the `Savepoint` handle of
  `load()`; the registered methods pass `None` (the calling convention cannot carry a
  `Savepoint`), and a failing `name_create` without a handle raises instead of being converted
  to the friendly message. The free functions accept `Option<&mut Savepoint>`, so the
  in-addon callers (a future base_import port) get the full Python behavior.
- `test_str_to_properties_definition_valid` is `#[ignore]`d: a *valid* properties definition
  reaches `FieldDef::convert_to_cache`, still `todo!()` in the committed ORM
  (fields_properties.rs, unit orm-crud).

## Dropped (no Rust equivalent needed)
- `BOOLEAN_TRANSLATIONS` (lazy `_lt` terms) — exists in Python so the .po extraction finds
  the terms; no runtime use in the file.
- The `except (UnicodeEncodeError, UnicodeDecodeError)` arm of `for_model` — Rust strings are
  always valid UTF-8.
- The str-wrapping of warnings in `for_model` (`if isinstance(w, str): w = ImportWarning(w)`)
  — the port's warnings are `ImportError` instances from the start.
- `_logger` — the Python file has no logger.

## Deviations from the Python behaviour
- Exception instances are data (`ImportError { type_name, args }`), not live objects. At the
  *dynamic-call* boundary a raised import error becomes `OdooError::internal` carrying
  `exception.args[0]`; the info dict of `args[1]` is dropped there (inside the module the
  dict is preserved and `for_model` still enriches it with `field_path`).
- Python's `None` key of import records (display-name reference) is the **empty string**
  (`REFERENCING_FIELDS = ["", "id", ".id"]`); `db_id_for`'s `subfield=None` is likewise the
  empty string internally (the registered method maps `null` → `""`).
- `for_model` returns a callable in Python; the ported method applies it to one `record`
  (extra `record` kwarg) and returns `[converted, messages]` — `messages` are the
  `(field, exception)` pairs the `log` callback would have received (each exception as
  `[type_name, args...]`).
- `to_field` returns the converter's Python method name instead of a partial.
- `_get_selection_translations(field, src)` takes a `[model_name, field_name]` pair (or
  `{model_name, name}` dict) instead of a `Field` object.
- `_input_tz` returns the timezone *name* over the dynamic convention; an invalid context
  timezone falls back to UTC (`Environment::tz`) where Python falls back on the user tz too.
- `import_cache` (the LRU smuggled through the context) is read for lookups but writes do not
  propagate back (a context value cannot be mutated in place).
- The property dicts of `_str_to_properties` are mutated on a copy (Python mutates the
  caller's list in place).
- Python-unpack failures (`[record] = values`, `xmlid.split('.', 1)` on a dotless xmlid) are
  `ImportError(ValueError)` / internal errors with Python's message texts.
- `py_int` keeps Python's `int()` strictness for strings (a decimal string is not an
  integer), where `Value::to_i64` would truncate.
- `_get_boolean_translations` / `_get_selection_translations` cache into `cr.cache` as in the
  Python source; `code_translations.get_python_translations` (odoo/tools/translate.py, unit
  modules-translate) is not ported, so the translated variants contribute nothing for now
  (the hardcoded literals '1'/'true'/'yes' / ''/'0'/'false'/'no' still match, as in Python).

## Dependencies added
- None (odoo, odoo-tools, odoo-orm, serde_json, chrono already in the crate's Cargo.toml;
  `chrono-tz` is deliberately NOT named — the timezone type stays inferred).

## For the integrator
- `models.rs` already calls `ir_fields::defs()`; nothing to wire for the model itself.
- When porting `load` / `_convert_records` (unit orm-access), replace the two call sites
  above: the `import_flush` context callable (ir_fields.rs `records::db_id_for`) and the
  savepoint handling. `for_model` over the dynamic convention is
  `recs.model("ir.fields.converter").call("for_model", &[model_name], &vals!{"record": ...})`
  → `[converted, messages]`; the free functions of `models::ir_fields::{converters, records}`
  are the finer-grained API for in-addon callers.
- Wire `code_translations.get_python_translations('base', lang)` into
  `records::get_boolean_translations` once modules-translate lands.
- `field.get_description(env)['selection']` is ported as
  `odoo_orm::fields_selection::selection_description_selection`; the static-selection branch
  of `_str_to_selection` reads the label translations from `ir.model.fields.selection`
  (PostgreSQL — covered by no unit test here, the method-selection branch is).

## Verification
- `u.cmd base-ir-fields check` — 0 errors, 0 warnings.
- `u.cmd base-ir-fields test` — 30 passed, 0 failed, 1 ignored
  (`test_str_to_properties_definition_valid`, needs the ORM's properties `convert_to_cache`).
