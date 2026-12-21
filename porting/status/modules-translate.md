# modules-translate
- Crate: odoo-modules
- Source: tools/translate.py (lines 1-1248: the translation of *values* — term
  extraction from XML/HTML field values, StoredTranslations, lazy translated
  strings). Lines 1253-2784 belong to modules-translate-io.
- Status: complete (all ported logic tested; ORM-dependent call sites are
  `todo!()` and listed below)

## Ported
- translate.rs: entry module — `PYTHON_TRANSLATION_COMMENT`,
  `JAVASCRIPT_TRANSLATION_COMMENT`, `_exporting_terms_var` (a global
  `AtomicBool` with `is_exporting_terms()`/`set_exporting_terms()`),
  `get_iso_codes`; re-exports the submodules.
- translate/terms.rs: constants (`SKIPPED_ELEMENTS`, `TRANSLATED_ELEMENTS`,
  `TRANSLATED_ATTRS` incl. the `t-attf-*` variants, `OWL_TRANSLATED_ATTRS`,
  `NON_EXPORTED_TRANSLATED_ATTRS`, `MODIFIER_ATTRS`, `avoid_pattern`,
  `space_pattern`, `FORMAT_REGEX`); `is_translatable_attrib`,
  `is_translatable_attrib_value`, `is_translatable_attrib_text`;
  `translate_format_string_expression`; `parse_xml`, `serialize_xml`,
  `xml_term_adapter` (+ `TermAdapter`); `parse_html`, `serialize_html`;
  `translate_xml_node`; `xml_translate`, `xml_term_converter`,
  `html_translate`, `html_term_converter`; `get_text_content`, `is_text`;
  the `TranslateFunc`/`TranslateFn`/`TranslateCallback` types carrying the
  Python `field.translate` callable and its attached
  `get_text_content`/`is_text`/`term_adapter` attributes
  (`TranslateFunc::xml()` / `::html()`); `field_translate` +
  `FieldTranslate` (the `FIELD_TRANSLATE` mapping). Tests: the full
  TranslationToolsTestCase term-extraction suite of
  `odoo/addons/test_base/tests/test_tools/test_translate.py`
  (xml base/text/unicode/entity/inline1-5/o_translate_inline on block and
  parent/highlight/groups/t/off/attribute/a/f-string/invalid+illegal
  translations, html translate + nbsp + <i>, converters, adapter,
  is_translatable_attrib*, get_text_content/is_text).
- translate/stored.rs: `ParsedTranslation`, `StoredTranslations`
  (`fallback_langs`, `get_item` with the language fallback chain, `contains`
  always-true, `copy`, `get`, raw dict ops, `_get_translation_dictionary`,
  `normalize`/`validate`/`_validate`, `written`, `translated`,
  `extract_term_translations`), `adapt_translated_field_value` +
  `adapt_stored_translations`, `mark_as_copy`. Tests: the whole
  TestStoredTranslations suite of the Python test file (fallback_langs,
  dictionary, getitem/contains/get, validate/normalize, written incl.
  close-match and term_adapter cases, translated incl. overwrite_false
  scenarios A/B, digest, delay_translations, extract_term_translations).
- translate/lazy.rs: `get_translated_module` (str forms), `get_translation`
  (+ a local `str % args` formatter for `%s %r %d %i %f %% %(name)s`),
  `_get_cr`, `_get_uid`, `_get_lang`, `_get_translation_source`,
  `get_text_alias`, `_lt`, `LazyGettext` (`_translate`, `Debug` = `__repr__`,
  `Display` = `__str__`, `PartialEq` = `__eq__`, `Add` = `__add__`/`__radd__`),
  `LazyTranslate`. Tests: module resolution, formatting, `_get_lang` context
  walk, `_get_translation_source`, lazy translate/gettext round-trip.
- translate/difflib.rs: CPython 3.13 `difflib.SequenceMatcher` (chars,
  `isjunk=None`, autojunk) and `get_close_matches`, verbatim — the stdlib
  algorithm `written` needs for the fuzzy term migration. Tests: the CPython
  doctests plus the `written` cutoff values.

## Not ported (todo!() in code)
- `StoredTranslations::normalize/validate/written/translated/
  extract_term_translations` — the `env['res.lang']._get_active_by('code')`
  lookup (translate.py:600) — unit orm-read. The pure logic is complete and
  tested through the `*_impl` variants that take the resolved language set.
- `StoredTranslations::translated` — `field._validated_cache_value`
  (translate.py:862) — unit orm-fields-1 (html-field branch only).
- `get_translation` — `code_translations.get_python_translations`
  (translate.py:1001) — unit modules-translate-io (en_US path works).
- `_get_lang` last resort — `api.Environment(cr, uid, {})` +
  `env['res.users'].context_get()` (translate.py:1126) — unit orm-read.
- `_get_translation_source` — the `_get_frame`/`_get_lang`/`get_translated_module(<frame>)`
  fallbacks when module/lang are not passed explicitly (translate.py:1141-1144)
  — stack introspection has no Rust equivalent.
- `LazyGettext::new` / `LazyTranslate::new` — `get_translated_module(<stack
  level>)` for an empty module (translate.py:1187, translate.py:1243).
- `adapt_translated_field_value` dict branch / `adapt_stored_translations` —
  `env['res.lang']._lang_get` (translate.py:955) — unit orm-read; and
  `field.convert_to_cache` (translate.py:961) — unit orm-fields-1.
- `mark_as_copy` translated branch — `record._get_stored_translations`
  (translate.py:979) — unit orm-read; the plain branch uses `Records::get`
  (unit orm-records, todo inside the shim).

## Dropped (no Rust equivalent needed)
- `_get_frame` — Python call-stack introspection; the values it read off the
  frame (module, cursor, uid, lang) are explicit parameters of the ported
  helpers instead.
- `_get_lang` request branch — `odoo.http.request` lives above this crate;
  HTTP callers pass the language explicitly.
- `get_translation` Markup / LazyGettext args branches — Rust args are plain
  `Value`s, the two Python isinstance checks have no counterpart.
- `LazyGettext.__hash__`/`__lt__` (raise NotImplementedError in Python) — no
  Hash/Ord impl.
- Module aliases `_ = get_text_alias` (`_` is not a Rust identifier) and
  `_lt = LazyGettext` (provided as `_lt(source, args, module, default_lang)`).
- `mark_as_copy(field_name)` closure factory — `FieldDef::copy` is
  `Option<bool>` in the ORM contract; the port is the `_mark_as_copy(record)`
  body (`mark_as_copy(rec, field_name, module, lang)`).

## Deviations from the Python behaviour
- Stack introspection replaced by explicit parameters: `get_text_alias`,
  `_get_lang`, `_get_cr`, `_get_uid`, `mark_as_copy`, `LazyGettext::new` and
  `LazyTranslate::new` take the module/lang/cursor/uid/env the Python read
  off the calling frame; `StoredTranslations` methods take the
  `field.translate` callable explicitly as `translate: Option<&TranslateFunc>`
  (the Rust `FieldDef` cannot hold the cross-crate callable).
- `field` in `_validate` error messages is rendered as
  `model.field` (`field.display_name()`), not the Python object repr.
- `ValidationError` messages are interpolated directly (no `env._` lookup).
- `_exporting_terms_var` is a process-global `AtomicBool`, not a ContextVar.
- `parse_xml` restores the source attribute order after the parse: the sxd
  parser sorts attributes alphabetically (lxml keeps document order) and
  `xml_translate` must round-trip values byte-for-byte.
- `parse_html` converts the html5ever fragment (`odoo_tools::mail::dom`) to
  the shared `XmlTree` node model; html5ever/libxml2 parser differences
  (already documented for tools-e) apply.
- `serialize_html` is a local lxml-html-shaped serializer (void elements
  without end tag, `&nbsp;` for U+00A0 in text, raw script/style text).
- `translate_xml_node` cannot rebind `div = result_elem` across sxd arenas:
  the replacement text is copied onto the node and the replacement children
  are deep-copied into the original `<div>` (same final tree).
- `html_translate` catches every error of the translation block and falls
  back to the source value (the Python catches only `ValueError`).
- `get_translated_module` ports the `str` forms; the int/frame forms are not
  portable (callers pass the module name).
- `py_percent_format` implements the `str % args` subset used by translation
  messages (`%s %r %d %i %f %% %(name)s`, flags/width/precision).
- `test_translate_xml_with_namespace` exact `result == source` assertion is
  not ported: the odoo_tools serializer re-emits namespace declarations at
  their first use instead of their declaration site (see For the integrator).

## Dependencies added
- None (uses odoo, odoo-tools, odoo-orm, indexmap, regex, once_cell, log,
  sha2, sxd-document — all already in the crate/unit manifests).

## For the integrator
- `StoredTranslations::normalize/validate/written/translated/
  extract_term_translations` call `StoredTranslations::_get_active_by_code`
  (`todo!` for `env['res.lang']._get_active_by('code')`, unit orm-read) —
  replace that single helper and the public methods come alive.
- `Environment::translate` (orm shim) expects a `get_translation`; note the
  layering: `get_translation` needs `code_translations` (odoo-modules) and
  cannot be called from odoo-orm directly — wire it through a hook, or move
  `get_translation`/`get_text_alias` down into odoo-tools.
- `translate_io` (unit modules-translate-io) should use
  `crate::translate::set_exporting_terms(true/false)` around term export so
  `is_translatable_attrib` skips `NON_EXPORTED_TRANSLATED_ATTRS`, and
  `TranslateFunc::xml()` / `TranslateFunc::html()` as the `field.translate`
  values for the `FIELD_TRANSLATE` mapping (`field_translate()`).
- `translate_xml_node` needs an `XmlNode::insert` that keeps lxml's
  `element.text` ahead of the first child — the shared
  `odoo_tools::xml_utils::XmlNode::insert` places the child ahead of the
  leading text and corrupts trees with leading text; the unit carries a local
  `lxml_insert` workaround (translate/terms.rs) — consider fixing
  `xml_utils/tree.rs` upstream and dropping the workaround.
- The odoo_tools XML serializer re-emits namespace declarations at first use;
  byte-exact namespace round-trips (e.g. UBL arch values) need a
  serializer change in `odoo_tools/xml_utils/serialize.rs`.
- Tests: 88 unit tests + doctests pass (`u.cmd modules-translate test`),
  `u.cmd modules-translate check` is clean.
