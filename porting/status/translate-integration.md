# translate-integration
- Crate: odoo-tools, odoo-modules, odoo_addon_base, odoo_addon_web, odoo_addon_mail
- Source: odoo/tools/translate.py (PO read/write, TranslationImporter, export),
  odoo/tools/convert.py call sites, odoo/modules/loading.py, addons/base/models/ir_module.py
  (999-1016), addons/base/wizard/base_import_language.py, addons/web/controllers/utils.py
  (_local_web_translations), addons/mail/models/template_reset_mixin.py
- Status: complete (within the assigned scope; see "Not ported" for the gaps left open)
- Verification (final tree, all commands one at a time, output in %TEMP% logs):
  `c.cmd check -p odoo-tools | odoo-modules | odoo_addon_base` — zero errors,
  zero warnings; `c.cmd test -p odoo-tools` 605 passed / 0 failed;
  `c.cmd test -p odoo-modules` 214 passed / 0 failed; `c.cmd test -p
  odoo_addon_base` 731 passed / 6 ignored / 0 failed; `c.cmd test -p
  odoo_addon_web` 189 passed / 0 failed; `c.cmd test -p odoo_addon_mail`
  cannot build yet — its dependency `odoo_addon_html_editor` is mid-edit by
  another worker (missing file diff_utils/ir_attachment.rs), not this task's
  change.

## Ported
- odoo-tools/src/pofile.rs (NEW, declared in odoo-tools/src/lib.rs): the PO-file
  engine Python gets from `polib` (translate.py imports polib; the lead brief
  mentioned babel.messages.pofile — the parser follows polib 1.2.0, which is
  what translate.py actually uses): `escape`/`unescape`, the `textwrap`
  port polib relies on, the `PoEntry`/`PoFile` data model (msgid, msgid_plural,
  msgstr, msgstr[n], msgctxt, obsolete, `#`/`#.`/`#:`/`#,`/`#|` comments,
  metadata header), the state-machine parser (`PoFile::parse`, polib
  `_POFileParser`), the printer (`PoFile::to_po_string`, byte-identical to
  polib's output on the tree's real .pot), `merge`, `metadata_as_entry`,
  `ordered_metadata`. Tests: the 12 engine tests moved here from
  odoo-modules/translate_io/po.rs plus two new ones parsing a
  Python-generated (babel `write_po`) sample covering every entry shape and
  its write-back round trip.
- odoo-modules/src/translate_io/po.rs: keeps only the translate.py-level code
  (`PoFileReader` with the POT merge, `PoFileWriter`, `TarFileWriter`); the
  engine is `pub use odoo_tools::pofile::{PoEntry, PoFile, escape, unescape}`,
  so `translate_io::PoFile`/`PoEntry` users keep working.
- odoo-modules/src/translate_io/babel.rs (NEW): the Babel code extractors of
  `TranslationModuleReader._babel_extract_terms` (translate.py:2070):
  `extract_python` (babel extract.py + the `tokenize` distinctions it uses)
  for `_()`/`_lt()`, `extract_javascript` (babel extract.py +
  `babel.messages.jslexer` hand lexer) for `_t()`. Tests cover the babel
  doctest, escapes/continuations/raw strings/triple quotes, non-string and
  empty first arguments, nested calls, the `_[key]` quirk, JS `+`
  concatenation, keyword\`template\` calls, regex/division disambiguation,
  `function` declarations and the escape unquoting (including babel's
  line-join and partial-hex quirks).
- odoo-modules/src/translate_io.rs: `field_translate_func(field)` helper —
  the `TranslateFunc` of a callable-translate field resolved from the field
  type (Html → `html_translate` like fields_textual.py:644, Char/Text →
  `xml_translate` like the declarations pass); `babel` submodule; `get_locales`
  narrowed to `get_locales(lang: &str) -> Vec<String>`.
- odoo-modules/src/translate_io/code.rs: `_get_translation_upgrade_queries`
  model_terms branch completed (translate.py:2749-2778) — `ParsedTranslation`
  through `field_translate_func`, the per-language `terms_mapping` merge
  (`setdefault` vs overwrite by `noupdate`), `new_values` through
  `field.translate(terms_mapping.get, src_value)`, the `en_US`/`extra`/missing
  -languages backfills.
- odoo-modules/src/translate_io/export.rs: the four `todo!()`s completed —
  `export_string_translation` (Python default True, see Deviations),
  `StoredTranslations._get_translation_dictionary` (translate.py:1851, with
  the `except Exception: continue` of the Python), `model._translate` (Python
  default True, see Deviations), and the python/js babel extraction dispatch
  (translate.py:2070, with the `except Exception: log + drop the file's
  remaining terms` of the Python).
- odoo-modules/src/translate_io/importer.rs: `TranslationImporter::save`
  completed (translate.py:2276) — `StoredTranslations(values).translated(env,
  field, env.lang or 'en_US', term_updates, overwrite=do_overwrite)` through
  `field_translate_func`, then the per-language `changed_values` of the
  Python.
- odoo-modules/src/translate/lazy.rs: removed the workspace-breaking
  `impl Add<LazyGettext> for String` (it made every `String + &str` in the
  workspace ambiguous); the `__radd__` test now spells the concatenation out.
- addons/base/src/models/ir_module/module.rs: the `TranslationImporter` shim
  replaced by the ported `odoo_modules::translate_io::importer::TranslationImporter`;
  `manifest_for_addon`, `get_po_paths`, `get_datafile_translation_path` and
  `manifest_get_translations` wired to odoo-modules (all former `todo!()`).
- addons/base/src/models/ir_module/module/manifest.rs: `_load_module_terms`
  (ir_module.py:999-1016) fully wired — `TranslationImporter::new(cr,
  verbose=False)`, `load_file(po_path, lang)`, `load_file(data_path, lang,
  module=module_name)` (the shim had dropped the `module=` argument),
  `imported_langs` check and `save(overwrite)`; `_load_non_installed_modules
  _manifest_terms` (1018-1029) wired through the real
  `Manifest.get_translations` + `get_values_from_terp_values`.
- addons/base/src/models/res_config/base_import_language.rs: `import_lang`
  (base_import_language.py:29-49) fully wired — `TranslationImporter(cr)`
  (verbose=True), `load(buf, fileformat, code)` on the uploaded binary, the
  `UserError` of a malformed file, and `save(overwrite=overwrite)`.
- addons/base/src/models/ir_http/res_device.rs: compile fix in `capitalize`
  (`String + &String` → `format!`) — done on the lead's instruction.
- addons/web/src/controllers/session/utils.rs: `_local_web_translations`
  (utils.py:271-281) completed through `odoo_tools::pofile::PoFile` — the
  `odoo-javascript` auto-comments (`#.` lines), the babel truthiness rules
  for `x.id`/`x.string` (plural ids/strings are tuples), plural `msgstr[n]`
  tuples, `None` on unreadable/malformed files. Test added.
- addons/mail/src/models/res_role/template_reset_mixin.rs:
  `_override_translation_term` (template_reset_mixin.py:61-68) wired to the
  ported `TranslationImporter` (`load_file(po_path, lang, xmlids)`,
  `save(overwrite=True, force_overwrite=True)`).

## Not ported (todo!() in code)
- The remaining `todo!()`s of base/src/models/ir_module/module.rs are not
  translation-related and stay for their owners: `get_module_info`
  (ir_module.py:176), `all_addon_manifests` (815), `create_categories` (902),
  `topological_sort` (917), `apply_description_images` (184), `publish_string`
  (210), `module_current_test` (613).
- mail template_reset_mixin.rs: `create` (get_resource_from_path) and
  `reset_template` (lxml XPath with variables) — outside this task's scope.
- mail CANNOT COMPILE until `odoo-modules = { path = "../../core/odoo-modules" }`
  is added below the marker in crates/addons/mail/Cargo.toml (the file is
  outside this task's scope; see "For the integrator").

## Dropped (no Rust equivalent needed)
- `get_locales(lang=None)` / `resetlocale()` (translate.py:2378, 2406): pure
  C-`locale` machinery (`locale.getlocale` / `locale.setlocale`) — the Rust
  server never sets the C locale, so there is nothing to query or restore.
  `get_locales(lang)` keeps the documented deviation of the previous port (no
  `locale.normalize`, UTF-8 only).
- Babel's translator-comment collection (`comment_tags`): Odoo calls the
  extractors without comment tags (translate.py:2070), so `comments` is always
  empty and the collection code of babel is not ported.

## Deviations from the Python behaviour
- `export_string_translation` (fields.py:308, default True): `FieldDef` has no
  slot for it, so the `ir.model.fields.field_description` filter of
  `_export_imdinfo` (translate.py:1842) is a no-op — the few fields declared
  with `export_string_translation=False` (mostly enterprise addons) are
  exported here.
- `Model._translate` (models.py:492, default True): `ModelClass` has no slot;
  every model is treated as translatable (no ported model declares False).
- A callable `field.translate` is resolved from the field type (`Html` →
  `html_translate`, other textual fields → `xml_translate`) — the port's
  `TranslateSpec::Callable` stores an opaque closure, the concrete function is
  not carried on the field.
- babel `extract_python`: every f-string is skipped with a warning (babel
  extracts constant f-strings only); `\N{...}` named escapes and unknown
  escapes make a literal unextractable (they would need the Unicode name
  database / would raise in babel's `compile`); sources are read as UTF-8 (no
  coding-cookie or `future_flags` handling; the Odoo sources are UTF-8).
- babel `extract_javascript`: the lexer quirks are reproduced faithfully —
  babel's `number` rule is dead (a digit-starting word lexes as a name), the
  `\<newline>` join of `_unquote_string` keeps the newline (only the
  backslash disappears), `u` escapes consume up to four hex digits.
- The PO engine tests moved from odoo-modules (translate_io/po.rs) to
  odoo-tools (pofile.rs): the per-crate test counts shift by 12 (odoo-modules
  lost them, odoo-tools gained 14 — 12 moved + 2 new babel-sample tests).

## Dependencies added
- odoo_addon_base: `odoo-modules = { path = "../../core/odoo-modules" }`
  (below the marker; cycle-free — odoo-modules depends on odoo/odoo-tools/
  odoo-orm only).
- odoo-tools: none (pofile.rs uses existing deps: odoo, indexmap).
- NEEDED (not added, out of scope): odoo_addon_mail `odoo-modules` path dep.

## For the integrator
- crates/addons/mail/Cargo.toml: add `odoo-modules = { path =
  "../../core/odoo-modules" }` below the marker, otherwise template_reset_mixin.rs
  does not compile (`odoo_modules::translate_io`).
- crates/addons/base/src/models/assetsbundle/stylesheets.rs (test only): its
  comment says `String + &String` is broken by the `impl Add<LazyGettext> for
  String` — that impl is now removed; the `format!` stays valid, the comment
  is stale (file outside this task's scope).
- `get_locales` lost its `Option<&str>` parameter and `resetlocale` is gone;
  the only Python caller (`res.lang._create_lang`, itself a `todo!()`) should
  call `get_locales(&lang)` and skip the reset.
- `_babel_extract_terms` now dispatches `extract_python` / `extract_javascript`
  to `translate_io::babel`; a different `extract_method` logs and drops the
  file's terms (the Python would log the ValueError of `extract()` the same
  way).
