# modules-translate-io
- Crate: crates/core/odoo-modules (module `translate_io`, submodules under `src/translate_io/`)
- Source: tools/translate.py lines 1253-2784 (the translation-file half; lines 1-1248 are unit modules-translate)
- Status: complete (every symbol ported; the DB-dependent bodies carry `todo!()` at the exact call sites owned by other units)

## Ported
- translate_io.rs (entry): `quote`, `unquote` (+ `_sub_replacement`/`re_escaped_char` folded in), `parse_xmlid`,
  `is_meaningful_term`, `get_locales`, `resetlocale`, `load_language`, `get_base_langs`, `get_po_paths`,
  `get_datafile_translation_path`, `translation_file_reader`, `TranslationFileWriter` (+ the `TranslationSource`
  / `TranslationEntry` / `ExportRow` types the readers and writers exchange), the shared constants
  (`PYTHON_TRANSLATION_COMMENT`, `JAVASCRIPT_TRANSLATION_COMMENT`, `SKIPPED_ELEMENTS`, `TRANSLATED_ATTRS`,
  `NON_EXPORTED_TRANSLATED_ATTRS`, `OWL_TRANSLATED_ATTRS`, `_exporting_terms_var` → `EXPORTING_TERMS`) and
  `is_translatable_attrib`.
- translate_io/csv.rs: `CSVFileReader`, `CSVDataFileReader`, `CSVFileWriter` (unix dialect: quote-all, `\n`).
- translate_io/po.rs: a minimal but polib-exact PO reader/writer (parser state machine, escaping, textwrap
  port, metadata/header handling, `PoFile::merge`), plus `PoFileReader`, `PoFileWriter`, `TarFileWriter`
  (`w|gz`, one `.po`/`.pot` per module). Verified byte-identical against the tree's real `base.pot`
  (genuine polib output) and semantically against `fr.po` (see Deviations 1).
- translate_io/xml.rs: `XMLDataFileReader`, `_extract_translatable_qweb_terms`, `babel_extract_qweb`,
  `extract_formula_terms`, `extract_spreadsheet_terms`.
- translate_io/export.rs: `ImdInfo`, `TranslationReader`, `TranslationRecordReader`,
  `TranslationModuleReader`, `trans_export`, `trans_export_records` (+ `_push_translation`,
  `_export_imdinfo`, `_get_translatable_records`, `_export_translatable_records`,
  `_export_translatable_resources`, `_babel_extract_terms`, `_verified_module_filepaths`,
  `_get_module_from_path`).
- translate_io/importer.rs: `TranslationImporter` (`new`, `load_file`, `load`, `_load`, `save`;
  `DeepDefaultDict` unfolded into the `ModelTranslations` / `ModelTermsTranslations` nested `IndexMap` types).
- translate_io/code.rs: `CodeTranslations` (all methods) + the `code_translations` global,
  `get_translations_for_references`, `_get_translation_upgrade_queries` (+ the testable body
  `translation_upgrade_queries_for`).

## Not ported (todo!() in code)
- `get_locales(None)` — `locale.getlocale` has no Rust equivalent (tools/translate.py:2380).
- `resetlocale` — `locale.setlocale` (translate.py:2410).
- `load_language` — `res.lang` search (unit orm-search) and `Records.create` (unit orm-crud) (translate.py:2426-2427).
- `get_datafile_translation_path` — `Manifest.for_addon` (unit modules-graph) (translate.py:2459).
- `TranslationReader::new` / `TranslationImporter::new` / `_get_translation_upgrade_queries` call
  `Registry::get_or_new`, whose body is still `todo!` in the shim (registry.py:119, unit orm-registry);
  the constructors are otherwise fully ported and the tests inject a registry.
- `export_imdinfo` — `FieldDef.export_string_translation` (unit orm-fields-1/2, translate.py:1842);
  `StoredTranslations._get_translation_dictionary` (unit modules-translate, translate.py:1851).
- `get_translatable_records` — `ModelClass._translate` (unit orm-records, translate.py:1877);
  `Records.exists` (unit orm-search, translate.py:1881).
- `TranslationRecordReader::_export_translatable_records` — `FieldDef.inherited_field`
  (unit orm-fields-1/2, translate.py:1940); `Records._ensure_xml_id` (unit orm-records, translate.py:1949).
- `TranslationModuleReader::new` — `odoo.addons.__path__` (unit modules-graph) and
  `Records.search_read` (unit orm-search) (translate.py:1982-1985).
- `_babel_extract_terms` — `babel.messages.extract.extract` for the Python/JavaScript extractors
  (translate.py:2070; no Rust equivalent — the QWeb and spreadsheet extractors are fully ported).
- `_export_translatable_resources` — `ir.module.module._extract_resource_attachment_translations`
  (base addon models, translate.py:2129).
- `TranslationImporter::load` — `res.lang._lang_get` (base addon models, translate.py:2182);
  the IOError logging path needs `get_iso_codes` (unit modules-translate, translate.py:2190).
- `CodeTranslations::get_code_translations` IOError path — `get_iso_codes` (unit modules-translate,
  translate.py:2636).
- `_get_translation_upgrade_queries` model_terms branch — the per-record row loop needs
  `ParsedTranslation` (unit modules-translate) and invoking the field's `translate` callable
  (unit orm-fields-1/2); the `translate is True` branch and every SQL statement are fully ported and tested.

## Dropped (no Rust equivalent needed)
- `_sub_replacement` / `re_escaped_char` — folded into `unquote` (same semantics).
- `DeepDefaultDict` — unfolded into explicit nested `IndexMap`s with `entry().or_default()`.
- `locale.normalize` / `locale.getpreferredencoding()` in `get_locales` — C-library data; the port yields
  the UTF-8 variant and the bare code, which matches the Linux sequence.
- lxml source lines (`el.sourceline`) — sxd-document keeps none; the QWeb callback always receives `None`.
- PO charsets other than UTF-8 in `get_translations_for_references` — the tree ships UTF-8 files only;
  other header charsets raise.

## Deviations from the Python behaviour
- polib is replaced by the in-module reader/writer (`translate_io/po.rs`), written against polib 1.2.0's
  exact parser/printer/wrapping. Evidence: reading `addons/base/i18n/base.pot` and re-writing its entries
  is byte-identical (test). The shipped `.po` files (e.g. `fr.po`) were re-wrapped by the gettext tooling
  (they break long lines inside multiline fields), so their test round-trip is semantic
  (write → re-parse → same entry data), not byte-based.
- The readers buffer the file content (`TranslationSource { name, content }`) and the CSV readers parse
  records eagerly; the Python readers stream the file objects.
- `unquote` keeps Python's exact behaviour: it does not strip the wrap seam of `quote()`'s multiline form
  (the PO parser strips the seams before unquoting, like polib); the round trip therefore holds only for
  terms without newlines, as in Python.
- `_exporting_terms_var` (a task-local `ContextVar`) is a process-wide `AtomicBool` (`EXPORTING_TERMS`);
  it is only toggled around the export loop.
- The first-half constants and `is_translatable_attrib` are re-declared here (they belong to
  tools/translate.py lines 1-1248, unit modules-translate); `is_translatable_attrib` takes
  `(key, has_t_call)` and the callers pass the node's `'t-call'` presence. The `t-attf-*` variants of
  `TRANSLATED_ATTRS` are matched by stripping the prefix instead of duplicating the list.
- `fnmatch` is reduced to the two patterns the module reader uses (`'*/static/src*'`, `'*/data/*'`),
  with semantics equal to Python's `fnmatch` for them (verified: a bare walk root does not match
  `'*/data/*'`).
- `extract_formula_terms` replaces `tokenize.generate_tokens` with a hand-rolled scan of the same token
  sequence (`_t` `(` STRING `)`); quotes are stripped, escapes kept raw; an unterminated string yields
  nothing where Python would raise.
- `extract_spreadsheet_terms` collects terms in a `BTreeSet` where Python uses a `set` (Python's output
  order is unspecified; the port is deterministic).
- `_str_field` splits multiline fields on `'\n'` only (Python `splitlines` also splits on a bare `\r`
  and exotic line boundaries — Odoo terms only ever carry `\n`).
- `TarFileWriter` writes GNU tar headers (tar-rs) where Python's `tarfile` defaults to PAX; member paths
  use `/` (Python's `os.path.join` would use `\` on Windows).
- `CodeTranslations` is one global instance with `Mutex`-protected caches (the Python module keeps one
  global instance whose dicts are equally unguarded).
- `translation_file_reader` errors (`Bad file format`, malformed rows) are `OdooError::internal`,
  matching the Python `Exception`/`ValueError` raised mid-iteration.
- The unit tests inject a registry (`Registry::init`-built, like the ORM shim's own tests) via
  `#[cfg(test)]` constructors `with_registry`, because `Registry::get_or_new` still belongs to unit
  orm-registry. The `base.pot`/`fr.po` round-trip tests locate the raw Python tree by walking up from the
  crate and skip silently when it is not next to the repo.
- `get_po_paths` suppresses the not-found errors of both the `file_path` port ("File not found: ...") and
  the `File::open` port ("os error 2"/"os error 3") — the two shapes `FileNotFoundError` takes in the port.

## Dependencies added
- none (all crates used were already in `crates/core/odoo-modules/Cargo.toml`: csv, tar, flate2, serde_json,
  indexmap, regex, once_cell, chrono, walkdir, quick-xml/sxd via odoo-tools).

## For the integrator
- Unify the duplicated first-half items: `translate.rs` (unit modules-translate) defines
  `PYTHON_TRANSLATION_COMMENT`, `JAVASCRIPT_TRANSLATION_COMMENT`, `SKIPPED_ELEMENTS`, `TRANSLATED_ATTRS`,
  `NON_EXPORTED_TRANSLATED_ATTRS`, `OWL_TRANSLATED_ATTRS`, `is_translatable_attrib` and `get_iso_codes`;
  keep one definition (suggest: translate.rs re-exports the translate_io ones or vice-versa) and replace
  the `todo!("... uses get_iso_codes (unit modules-translate)")` call sites at translate.py:2190, 2636.
- Replace the `StoredTranslations` todos with `crate::translate` (unit modules-translate):
  `_get_translation_dictionary` (translate.py:1851), `StoredTranslations.translated` (translate.py:2276),
  `ParsedTranslation` (translate.py:2754/2760) and the `field.translate(callback, value)` invocation
  (translate.py:2764-2774).
- ORM gaps to close (each `todo!` names its unit): `Registry::get_or_new`/`Registry::new` (orm-registry),
  `Records.exists` / `search_read` / `search` (orm-search), `Records.create` (orm-crud),
  `Records._ensure_xml_id` (orm-records), `ModelClass._translate` (orm-records),
  `FieldDef.export_string_translation` and `FieldDef.inherited_field` (orm-fields-1/2),
  `Manifest.for_addon` and `odoo.addons.__path__` (modules-graph),
  `res.lang._lang_get` and `ir.module.module._extract_resource_attachment_translations` (base addon crates).
- The generated unit crate needed `odoo-orm = { path = "deps/odoo-orm" }` added by hand (the generator
  writes `Without` before the shims); the integrator's regenerated crates must keep it or use the fixed
  generator.
