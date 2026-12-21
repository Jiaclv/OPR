//! Port of `odoo/tools/translate.py` lines 1-1248 (unit: modules-translate):
//! the translation of *values* — term extraction from XML/HTML field values,
//! the stored-translations cache value, and the lazy translated strings.
//!
//! Lines 1253-2784 (reading/writing translation files, import/export) are the
//! `translate_io` module (unit modules-translate-io); the two module-level
//! aliases right at the boundary (`_ = get_text_alias`, `_lt = LazyGettext`)
//! are re-exported here under their callable names, since `_` is not a legal
//! Rust identifier.
//!
//! Layout, mirroring the Python file by topic:
//!
//! | Python symbols                                   | Here                     |
//! |--------------------------------------------------|--------------------------|
//! | constants, `is_translatable_attrib*`, term       | [`terms`]                |
//! | extraction, `xml_translate`, `html_translate`    |                          |
//! | `StoredTranslations`, `ParsedTranslation`,       | [`stored`]               |
//! | `adapt_translated_field_value`, `mark_as_copy`   |                          |
//! | `LazyGettext`, `LazyTranslate`, `_get_*`, `get_translation` | [`lazy`]       |
//! | `difflib.get_close_matches` (CPython stdlib)     | [`difflib`]              |
//!
//! Python's stack introspection (`_get_frame` / `inspect.stack`) has no Rust
//! equivalent: the values it pulled off the calling frame (module, cursor,
//! uid, language) are explicit arguments of the ported helpers instead (see
//! the status file for the exact deviations).

#[path = "translate/terms.rs"]
pub mod terms;
#[path = "translate/stored.rs"]
pub mod stored;
#[path = "translate/lazy.rs"]
pub mod lazy;
#[path = "translate/difflib.rs"]
pub mod difflib;

pub use lazy::{get_text_alias, get_translation, get_translated_module, LazyGettext, LazyTranslate};
pub use stored::{
    adapt_stored_translations, adapt_translated_field_value, mark_as_copy, ParsedTranslation,
    StoredTranslations,
};
pub use terms::{
    field_translate, get_text_content, html_term_converter, html_translate, is_text,
    is_translatable_attrib, is_translatable_attrib_text, is_translatable_attrib_value, parse_html,
    parse_xml, serialize_html, serialize_xml, translate_format_string_expression,
    translate_xml_node, xml_term_adapter, xml_term_converter, xml_translate, FieldTranslate,
    GetTextContentFn, IsTextFn, ParseFn, SerializeFn, TermAdapter, TermAdapterFn, TranslateCallback,
    TranslateFn, TranslateFunc,
};

use std::sync::atomic::{AtomicBool, Ordering};

/// Translation comment/reference used for Python code terms
/// (`PYTHON_TRANSLATION_COMMENT`).
pub const PYTHON_TRANSLATION_COMMENT: &str = "odoo-python";

/// Translation used for javascript code in web client
/// (`JAVASCRIPT_TRANSLATION_COMMENT`).
pub const JAVASCRIPT_TRANSLATION_COMMENT: &str = "odoo-javascript";

/// `_exporting_terms_var`: set by `TranslationReader._export_imdinfo` (unit
/// modules-translate-io) while it extracts terms, so that
/// [`is_translatable_attrib`] skips `NON_EXPORTED_TRANSLATED_ATTRS`. Python
/// uses a `ContextVar`; the port uses a plain global flag (deviation: not
/// async-context local).
static EXPORTING_TERMS: AtomicBool = AtomicBool::new(false);

/// `_exporting_terms_var.get()`.
pub fn is_exporting_terms() -> bool {
    EXPORTING_TERMS.load(Ordering::Relaxed)
}

/// `_exporting_terms_var.set(value)`.
pub fn set_exporting_terms(value: bool) {
    EXPORTING_TERMS.store(value, Ordering::Relaxed);
}

/// `get_iso_codes(lang)`: `fr_FR` stays `fr_FR`, `fr_fr` collapses to `fr`.
pub fn get_iso_codes(lang: &str) -> String {
    if lang.contains('_') {
        let lang_items: Vec<&str> = lang.split('_').collect();
        if lang_items.len() >= 2 && lang_items[0] == lang_items[1].to_lowercase() {
            return lang_items[0].to_string();
        }
    }
    lang.to_string()
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_iso_codes() {
        // fr == FR.lower(): the country part is dropped
        assert_eq!(get_iso_codes("fr_FR"), "fr");
        assert_eq!(get_iso_codes("fr_fr"), "fr");
        // en != us: the code is kept as-is
        assert_eq!(get_iso_codes("en_US"), "en_US");
        assert_eq!(get_iso_codes("en_us"), "en_us");
    }
}
