//! Port of `odoo/tools/translate.py` lines 479-990 (unit: modules-translate):
//! `StoredTranslations` — the dict-like cache value of translated fields —
//! together with `ParsedTranslation`, `adapt_translated_field_value`,
//! `mark_as_copy` and the `FIELD_TRANSLATE` mapping helpers.
//!
//! `StoredTranslations` is a Python `dict` subclass (`{lang: {source: value}}`
//! JSONB value); the port is a newtype over `Object` with the same methods
//! (`__getitem__` with the language fallback chain, `copy`, `get`, ...).
//!
//! The Python methods receive the ORM `field` and read `field.translate` off
//! it (truthy/callable) and `env['res.lang']._get_active_by('code')`. The
//! Rust `FieldDef` cannot hold the cross-crate translate callable, so it is
//! an explicit `translate` argument; the `res.lang` lookup goes through the
//! ORM (`env.model("res.lang")`), so the public methods are `async` — the
//! `*_impl` variants take the resolved language set instead, which is what
//! the tests drive.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldArgs, FieldDef, FieldType, TranslateSpec};
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

use super::difflib::get_close_matches;
use super::lazy::get_translation;
use super::terms::{GetTextContentFn, IsTextFn, TermAdapterFn, TranslateCallback, TranslateFunc};

/// Python `ParsedTranslation(field, value)` (translate.py:915): the value,
/// the translation terms extracted from it, and the value with every term
/// replaced by `'X'` (its structure).
pub struct ParsedTranslation {
    /// The original value.
    pub value: String,
    /// The terms extracted from the value.
    pub terms: Vec<String>,
    /// The value with every term replaced by `'X'`.
    pub structure: String,
}

impl ParsedTranslation {
    /// Python `ParsedTranslation(field, value)`; `field.translate` is passed
    /// explicitly as `translate` — the Rust `FieldDef` cannot hold the
    /// cross-crate callable.
    pub fn new(translate: &TranslateFunc, value: &str) -> OdooResult<ParsedTranslation> {
        // assert isinstance(value, str)  (the &str parameter)
        let terms = RefCell::new(Vec::new());
        let translate_func = |term: &str| -> Option<String> {
            terms.borrow_mut().push(term.to_string());
            Some("X".to_string())
        };
        let structure = (translate.func)(&translate_func, &Value::from(value))?;
        let structure = structure.as_str().ok_or_else(|| {
            OdooError::internal("ParsedTranslation: translate callable returned a non-string value")
        })?;
        Ok(ParsedTranslation {
            value: value.to_string(),
            terms: terms.into_inner(),
            structure: structure.to_string(),
        })
    }
}

/// Python `StoredTranslations` (translate.py:492): dictionary-based cache
/// value that stores the raw JSON translations from the database.
///
/// This provides easier write operations at the cost of slower cache reads,
/// as it implements custom fallback logic in `get_item` (`__getitem__`). The
/// `'en_US'` key is expected to be present as the default fallback language.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoredTranslations(Object);

impl From<Object> for StoredTranslations {
    fn from(dict: Object) -> StoredTranslations {
        StoredTranslations(dict)
    }
}

impl FromIterator<(String, Value)> for StoredTranslations {
    fn from_iter<I: IntoIterator<Item = (String, Value)>>(iter: I) -> StoredTranslations {
        StoredTranslations(iter.into_iter().collect())
    }
}

impl StoredTranslations {
    /// `StoredTranslations(dict)`.
    pub fn new(dict: Object) -> StoredTranslations {
        StoredTranslations(dict)
    }

    /// The raw dict (`dict(self)`).
    pub fn as_dict(&self) -> &Object {
        &self.0
    }

    /// Consume into the raw dict.
    pub fn into_dict(self) -> Object {
        self.0
    }

    /// `len(self)`.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// `not self`.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `self.items()`.
    pub fn iter(&self) -> indexmap::map::Iter<'_, String, Value> {
        self.0.iter()
    }

    /// The keys of the raw dict.
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }

    /// `next(iter(self.values()))`: the first value in insertion order.
    pub fn first_value(&self) -> Option<&Value> {
        self.0.values().next()
    }

    /// `dict.get(self, key)`: the raw lookup, without the language fallback.
    pub fn raw_get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    /// `dict.__contains__(self, key)` — the raw lookup; `StoredTranslations::
    /// __contains__` itself always returns `True` (see [`contains`]).
    ///
    /// [`contains`]: #method.contains
    pub fn raw_contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// `self[key] = value` (the plain `dict.__setitem__` — no fallback).
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<Value>) {
        self.0.insert(key.into(), value.into());
    }

    /// `self.pop(key, None)` (the plain `dict.pop`).
    pub fn pop(&mut self, key: &str) -> Option<Value> {
        self.0.shift_remove(key)
    }

    /// `dict.setdefault(self, key, default)`.
    pub fn setdefault(&mut self, key: impl Into<String>, value: Value) -> Value {
        let key = key.into();
        match self.0.entry(key) {
            indexmap::map::Entry::Occupied(entry) => entry.get().clone(),
            indexmap::map::Entry::Vacant(entry) => {
                entry.insert(value.clone());
                value
            }
        }
    }

    /// The dict-repr used by the log/validation messages (`dict(self)`).
    fn dict_repr(&self) -> String {
        Value::Object(self.0.clone()).py_repr()
    }

    /// `fallback_langs(lang)` (a staticmethod): the language codes tried, in
    /// order, when reading the translation of `lang`.
    pub fn fallback_langs(lang: &str) -> Vec<String> {
        if lang == "_en_US" {
            return vec!["_en_US".to_string(), "en_US".to_string()];
        }
        if lang == "en_US" {
            return vec!["en_US".to_string()];
        }
        if let Some(stripped) = lang.strip_prefix('_') {
            return vec![
                lang.to_string(),
                stripped.to_string(),
                "_en_US".to_string(),
                "en_US".to_string(),
            ];
        }
        vec![lang.to_string(), "en_US".to_string()]
    }

    /// `__getitem__(self, key)`: retrieve the translation for the specified
    /// language code with automatic fallback.
    ///
    /// Fallback logic:
    /// - For normal language codes (e.g., 'fr_FR'): tries key -> 'en_US'
    /// - For technical language codes (prefixed with '_', e.g., '_fr_FR'):
    ///   tries key -> key[1:] -> '_en_US' -> 'en_US'
    ///
    /// Note: This fallback behavior is consistent with ``field.to_sql`` when
    /// ``prefetch_lang=False`` for translated fields. A stored `None` value
    /// counts as missing, like `dict.get(...) is None` in the Python.
    pub fn get_item(&self, key: &str) -> Option<Value> {
        // Direct dict method calls for performance optimization (bypass super())
        if let Some(res) = self.raw_get(key) {
            if !res.is_null() {
                return Some(res.clone());
            }
        }
        if let Some(stripped) = key.strip_prefix('_') {
            if let Some(res) = self.raw_get(stripped) {
                if !res.is_null() {
                    return Some(res.clone());
                }
            }
            if let Some(res) = self.raw_get("_en_US") {
                if !res.is_null() {
                    return Some(res.clone());
                }
            }
        }
        match self.raw_get("en_US") {
            Some(res) => Some(res.clone()),
            None => {
                log::warn!(
                    "StoredTranslations {} has no translation for 'en_US'",
                    self.dict_repr()
                );
                // return the same behavior as ``field.to_sql`` when
                // ``prefetch_lang=False`` if 'en_US' is missing for a NOT NULL
                // value
                None
            }
        }
    }

    /// `__contains__(self, key)`: the Python always returns `True`.
    pub fn contains(&self, _key: &str) -> bool {
        true
    }

    /// `copy(self)`.
    pub fn copy(&self) -> StoredTranslations {
        StoredTranslations(self.0.clone())
    }

    /// `get(self, key, default=None)`: the Python ignores `default` and
    /// returns `self[key]`.
    pub fn get(&self, key: &str) -> Option<Value> {
        self.get_item(key)
    }

    /// `_get_translation_dictionary(field, from_lang_value, to_lang_values)`:
    /// build a dictionary from terms in from_lang_value to terms in
    /// to_lang_values.
    ///
    /// * `field`: the translated field (Python keys the branches on
    ///   `callable(field.translate)`; the callable is the explicit
    ///   `translate` argument here — `None` means `translate=True`)
    /// * `from_lang_value`: from xml/html
    /// * `to_lang_values`: {lang: lang_value}
    ///
    /// Returns `{from_lang_term: {lang: lang_term}}`.
    pub fn _get_translation_dictionary(
        field: &FieldDef,
        translate: Option<&TranslateFunc>,
        from_lang_value: &Value,
        to_lang_values: &IndexMap<String, Value>,
    ) -> OdooResult<IndexMap<String, IndexMap<String, Option<String>>>> {
        let _ = field;
        let mut dictionary: IndexMap<String, IndexMap<String, Option<String>>> = IndexMap::new();
        let Some(from_str) = from_lang_value.as_str() else {
            // non-str source -> no terms
            return Ok(dictionary);
        };
        let from_lang_terms: Vec<String> = match translate {
            Some(translate) => {
                if from_str.is_empty() {
                    Vec::new()
                } else {
                    ParsedTranslation::new(translate, from_str)?.terms
                }
            }
            // Ensure translation terms are stringified. Double quotes inside
            // Markup are not escaped when the value is used as a
            // polib.POEntry msgid.
            None => vec![from_str.to_string()],
        };
        if from_lang_terms.is_empty() {
            return Ok(dictionary);
        }
        for from_lang_term in &from_lang_terms {
            dictionary.insert(from_lang_term.clone(), IndexMap::new());
        }

        for (lang, to_lang_value) in to_lang_values {
            let to_lang_terms: Vec<String> = match translate {
                Some(translate) => {
                    if to_lang_value.is_truthy() {
                        let value = to_lang_value.as_str().ok_or_else(|| {
                            OdooError::internal(
                                "_get_translation_dictionary: to_lang_value is not a string",
                            )
                        })?;
                        ParsedTranslation::new(translate, value)?.terms
                    } else {
                        Vec::new()
                    }
                }
                None => to_lang_value
                    .as_str()
                    .map(|s| vec![s.to_string()])
                    .unwrap_or_default(),
            };
            if from_lang_terms.len() != to_lang_terms.len() {
                for from_lang_term in &from_lang_terms {
                    dictionary
                        .entry(from_lang_term.clone())
                        .or_default()
                        .insert(lang.clone(), Some(from_lang_term.clone()));
                }
            } else {
                for (from_lang_term, to_lang_term) in
                    from_lang_terms.iter().zip(to_lang_terms.iter())
                {
                    dictionary
                        .entry(from_lang_term.clone())
                        .or_default()
                        .insert(lang.clone(), Some(to_lang_term.clone()));
                }
            }
        }
        Ok(dictionary)
    }

    /// `normalize(env, field)`: check and auto fix issues for stored
    /// translations and return a new StoredTranslations instance or None.
    pub async fn normalize(
        &self,
        env: &Environment,
        field: &FieldDef,
        translate: Option<&TranslateFunc>,
    ) -> OdooResult<Option<StoredTranslations>> {
        let valid_langs = _valid_langs(&_get_active_by_code(env).await?, translate.is_some());
        self._validate_impl(&valid_langs, field, translate, true, true)
    }

    /// `validate(env, field)`: validate stored translations against soft
    /// constraints for the translated field.
    pub async fn validate(
        &self,
        env: &Environment,
        field: &FieldDef,
        translate: Option<&TranslateFunc>,
    ) -> OdooResult<()> {
        let valid_langs = _valid_langs(&_get_active_by_code(env).await?, translate.is_some());
        self._validate_impl(&valid_langs, field, translate, true, false)
            .map(|_| ())
    }

    /// `_validate(env, field, check_structure=True, auto_fix=False)`: the
    /// body of `normalize`/`validate`. Python reads the active languages from
    /// `env['res.lang']._get_active_by('code')`; the port receives the
    /// resulting `valid_langs` set as an argument (the ORM is not available
    /// in this unit).
    pub(crate) fn _validate_impl(
        &self,
        valid_langs: &BTreeSet<String>,
        field: &FieldDef,
        translate: Option<&TranslateFunc>,
        check_structure: bool,
        auto_fix: bool,
    ) -> OdooResult<Option<StoredTranslations>> {
        let mut fixed_self = self.copy();
        let mut issues: Vec<String> = Vec::new();

        // clean up invalid languages and drop None values
        for (k, v) in self.iter() {
            if !valid_langs.contains(k) {
                if !auto_fix {
                    return Err(OdooError::validation(format!(
                        "Translations {} for field {} has invalid language '{}'",
                        self.dict_repr(),
                        field.display_name(),
                        k
                    )));
                }
                // Unlike other issues (usually coding errors), invalid
                // languages are typically caused by deactivating languages in
                // res.lang; clean them up silently.
                fixed_self.pop(k);
            } else if v.is_null() {
                if !auto_fix {
                    return Err(OdooError::validation(format!(
                        "Translations {} for field {} has None value for language '{}'",
                        self.dict_repr(),
                        field.display_name(),
                        k
                    )));
                }
                issues.push(format!("It has None value for language '{k}'."));
                fixed_self.pop(k);
            }
        }

        // en_US must exist
        if !fixed_self.raw_contains("en_US") {
            if !auto_fix {
                return Err(OdooError::validation(format!(
                    "Translations {} for field {} must have 'en_US'",
                    self.dict_repr(),
                    field.display_name()
                )));
            }
            issues.push("It has no 'en_US'.".to_string());
            if fixed_self.is_empty() {
                return Ok(None);
            }
            let first = fixed_self.first_value().cloned().unwrap_or(Value::Null);
            fixed_self.set("en_US", first);
        }

        // check technical languages which start with '_'
        // assert field.translate
        if !field.is_translated() {
            return Err(OdooError::internal(
                "StoredTranslations._validate: field is not translated",
            ));
        }
        if let Some(translate) = translate {
            let keys: Vec<String> = fixed_self.keys().cloned().collect();
            for k in keys {
                let stripped = k.strip_prefix('_').map(str::to_string);
                if let Some(stripped) = stripped {
                    if !fixed_self.raw_contains(&stripped) {
                        if !auto_fix {
                            return Err(OdooError::validation(format!(
                                "Translations {} for field {} has technical language {} but not corresponding language '{}'",
                                self.dict_repr(),
                                field.display_name(),
                                k,
                                stripped
                            )));
                        }
                        issues.push(format!(
                            "It has technical language '{k}' but not corresponding language '{stripped}'."
                        ));
                        let en_us = fixed_self.get_item("en_US").unwrap_or(Value::Null);
                        fixed_self.set(stripped, en_us);
                    }
                }
            }

            if check_structure {
                let mut translations: Vec<(String, Value)> = Vec::new();
                for k in fixed_self.keys() {
                    if !k.starts_with('_') {
                        translations.push((
                            k.clone(),
                            fixed_self.get_item(&format!("_{k}")).unwrap_or(Value::Null),
                        ));
                    }
                }
                // all translations must share the same structure
                let distinct: HashSet<String> =
                    translations.iter().map(|(_, v)| v.py_repr()).collect();
                if distinct.len() > 1 {
                    let translation_en = translations
                        .iter()
                        .find(|(k, _)| k == "en_US")
                        .map(|(_, v)| v.clone())
                        .ok_or_else(|| {
                            OdooError::internal("_validate: 'en_US' missing from translations")
                        })?;
                    let translation_en_str = translation_en.as_str().ok_or_else(|| {
                        OdooError::internal("_validate: 'en_US' value is not a string")
                    })?;
                    let structure_en =
                        ParsedTranslation::new(translate, translation_en_str)?.structure;
                    for (k, v) in &translations {
                        let v_str = v.as_str().ok_or_else(|| {
                            OdooError::internal("_validate: translation value is not a string")
                        })?;
                        if !v.py_eq(&translation_en)
                            && ParsedTranslation::new(translate, v_str)?.structure != structure_en
                        {
                            if !auto_fix {
                                return Err(OdooError::validation(format!(
                                    "Translations {} for field {} have different structures",
                                    self.dict_repr(),
                                    field.display_name()
                                )));
                            }
                            issues.push(format!(
                                "Its translation for language '{k}' has different structure from 'en_US.'"
                            ));
                            fixed_self.pop(k);
                            fixed_self.pop(&format!("_{k}"));
                        }
                    }
                }
            }
        }

        if !issues.is_empty() {
            log::info!(
                "Auto fix StoredTranslations for field {} from {} to {} because:\n{}",
                field.display_name(),
                self.dict_repr(),
                fixed_self.dict_repr(),
                issues.join(",\n")
            );
        }

        Ok(Some(fixed_self))
    }

    /// `written(env, field, translation_dict, adapt_close_terms=False,
    /// delay_translations=False)`: apply written translations and build a new
    /// stored mapping.
    ///
    /// * `env`: Current Odoo environment, used for validation and
    ///   language-aware errors.
    /// * `field`: A model_terms translated field (``callable(field.translate)``);
    ///   the callable itself is the explicit `translate` argument.
    /// * `translation_dict`: Mapping ``{lang_code: ParsedTranslation}`` for
    ///   languages explicitly written in this update.
    /// * `adapt_close_terms`: If ``True`` and supported by
    ///   ``field.translate.term_adapter``, remap old term translations to
    ///   close new terms.
    /// * `delay_translations`: If ``True``, keep current non-written language
    ///   values and store recomputed values in technical keys (``_lang``). If
    ///   ``False``, write recomputed values directly.
    ///
    /// Returns a new validated ``StoredTranslations`` result, or ``None``
    /// when no valid translation can be kept.
    pub async fn written(
        &self,
        env: &Environment,
        field: &FieldDef,
        translate: &TranslateFunc,
        translation_dict: &IndexMap<String, ParsedTranslation>,
        adapt_close_terms: bool,
        delay_translations: bool,
    ) -> OdooResult<Option<StoredTranslations>> {
        let valid_langs = _valid_langs(&_get_active_by_code(env).await?, true);
        self._written_impl(
            &valid_langs,
            field,
            translate,
            translation_dict,
            adapt_close_terms,
            delay_translations,
        )
    }

    /// The body of [`written`] (the ORM lookup done, `valid_langs` given).
    pub(crate) fn _written_impl(
        &self,
        valid_langs: &BTreeSet<String>,
        field: &FieldDef,
        translate: &TranslateFunc,
        translation_dict: &IndexMap<String, ParsedTranslation>,
        adapt_close_terms: bool,
        delay_translations: bool,
    ) -> OdooResult<Option<StoredTranslations>> {
        // assert callable(field.translate)  # model translated field is not supported
        let valid_self_opt =
            self._validate_impl(valid_langs, field, Some(translate), false, true)?;

        if translation_dict.is_empty() {
            return Ok(valid_self_opt);
        }

        let Some(mut valid_self) = valid_self_opt else {
            let mut st = StoredTranslations::new(Object::new());
            st.set(
                "en_US",
                Value::from(translation_dict.values().next().unwrap().value.as_str()),
            );
            for (k, v) in translation_dict {
                st.set(k.clone(), Value::from(v.value.as_str()));
            }
            return Ok(Some(st));
        };

        // use the first matched language as base language if its written
        // translation is the same as before; otherwise, use the first write
        // language as the base language. In practice, it is always recommended
        // to use the env.lang value as the first key of translation_dict
        let mut translate_terms_only = false;
        let mut base_lang = translation_dict.keys().next().unwrap().clone();
        for (k, v) in translation_dict {
            let stored = valid_self.get_item(&format!("_{k}"));
            if stored
                .map(|stored| Value::from(v.value.as_str()).py_eq(&stored))
                .unwrap_or(false)
            {
                base_lang = k.clone();
                translate_terms_only = true;
                break;
            }
        }

        if translate_terms_only {
            // Base language value is unchanged; update only term translations
            // for non-base languages.
            for (k, v) in translation_dict {
                valid_self.set(k.clone(), Value::from(v.value.as_str())); // update new translations
                valid_self.pop(&format!("_{k}")); // drop old technical sycnhronized translations for updated languages
            }
            return Ok(Some(valid_self));
        }

        let base_value = translation_dict[&base_lang].value.clone();
        let base_terms = &translation_dict[&base_lang].terms;
        let base_terms_set: HashSet<&String> = base_terms.iter().collect();
        let other_old_translations: IndexMap<String, Value> = valid_self
            .keys()
            .filter(|k| !k.starts_with('_') && !translation_dict.contains_key(*k))
            .map(|k| {
                (
                    k.clone(),
                    valid_self.get_item(&format!("_{k}")).unwrap_or(Value::Null),
                )
            })
            .collect();

        // parse the translation term mapping for old non-update translations
        let mut translation_dictionary = Self::_get_translation_dictionary(
            field,
            Some(translate),
            &valid_self
                .get_item(&format!("_{base_lang}"))
                .unwrap_or(Value::Null),
            &other_old_translations,
        )?;

        // best effort to migrate old translation terms to new close
        // translation terms
        let get_text_content_fn: GetTextContentFn = translate
            .get_text_content
            .unwrap_or(|term| term.to_string());
        let is_text_fn: IsTextFn = translate.is_text.unwrap_or(|_term| true);
        let term_adapter: Option<TermAdapterFn> =
            if adapt_close_terms { translate.term_adapter } else { None };
        let mut text2terms: IndexMap<String, Vec<String>> = IndexMap::new();
        for term in base_terms {
            let term_text = get_text_content_fn(term);
            if !term_text.is_empty() {
                text2terms.entry(term_text).or_default().push(term.clone());
            }
        }
        for old_term in translation_dictionary.keys().cloned().collect::<Vec<_>>() {
            if base_terms_set.contains(&old_term) {
                continue;
            }
            let old_term_text = get_text_content_fn(&old_term);
            // Find the new base term text which is most similar to the old
            // term's text (fuzzy match, cutoff 0.9)
            let closest_text =
                get_close_matches(&old_term_text, text2terms.keys().cloned(), 1, 0.9)
                    .into_iter()
                    .next();
            let Some(closest_text) = closest_text else {
                continue;
            };
            // Among new base terms sharing that text, find the specific new
            // base term closest to the old term
            let closest_term = get_close_matches(
                &old_term,
                text2terms.get(&closest_text).cloned().unwrap_or_default(),
                1,
                0.0,
            )
            .into_iter()
            .next()
            .ok_or_else(|| OdooError::internal("_written: no close term for the old term text"))?;
            if translation_dictionary.contains_key(&closest_term) {
                continue;
            }
            let old_is_text = is_text_fn(&old_term);
            let closest_is_text = is_text_fn(&closest_term);
            if !old_is_text && closest_is_text {
                // Don't migrate translations for an old non-text term to a new
                // text term in case the new text term is used for
                // TRANSLATED_ATTRS
                continue;
            }
            if !closest_is_text && term_adapter.is_some() {
                let adapter = (term_adapter.unwrap())(&closest_term)?;
                if adapter.adapt(&old_term)?.is_none() {
                    // Don't migrate if old term and closest_term have
                    // different structures when adapter is applied
                    continue;
                }
                let mut adapted: IndexMap<String, Option<String>> = IndexMap::new();
                for (k, v) in translation_dictionary.shift_remove(&old_term).unwrap_or_default() {
                    let value = match v {
                        Some(v) => adapter.adapt(&v)?,
                        None => None,
                    };
                    adapted.insert(k, value);
                }
                translation_dictionary.insert(closest_term, adapted);
            } else {
                let old_entry =
                    translation_dictionary.shift_remove(&old_term).unwrap_or_default();
                translation_dictionary.insert(closest_term, old_entry);
            }
        }

        // use the old translation mapping to get new translations for the not
        // directly updated languages
        let mut other_new_translations: IndexMap<String, Value> = IndexMap::new();
        for l in other_old_translations.keys() {
            let l = l.clone();
            let callback: &TranslateCallback = &|term: &str| -> Option<String> {
                translation_dictionary
                    .get(term)
                    .and_then(|lang2term| lang2term.get(&l))
                    .and_then(Option::clone)
            };
            let translated = (translate.func)(callback, &Value::from(base_value.as_str()))?;
            other_new_translations.insert(l, translated);
        }

        // update self for not directly updated languages
        if delay_translations {
            for (k, v) in other_new_translations {
                let current = valid_self.get_item(&k).unwrap_or(Value::Null);
                if v.py_eq(&current) {
                    valid_self.pop(&format!("_{k}"));
                } else {
                    valid_self.set(format!("_{k}"), v);
                }
            }
        } else {
            for (k, v) in other_new_translations {
                valid_self.pop(&format!("_{k}"));
                valid_self.set(k, v);
            }
        }

        // update self for directly updated languages
        for (k, v) in translation_dict {
            // remove old technical synchronized translations
            valid_self.pop(&format!("_{k}"));
            // use new updated translations
            valid_self.set(k.clone(), Value::from(v.value.as_str()));
        }
        Ok(Some(valid_self))
    }

    /// `translated(env, field, source_lang, term_updates, digest=None,
    /// overwrite=True, delay_translations=False)`: apply term-level
    /// translations and build a new stored mapping.
    ///
    /// * `env`: Current Odoo environment, used for validation and
    ///   language-aware errors.
    /// * `field`: A model_terms translated field (``callable(field.translate)``);
    ///   the callable itself is the explicit `translate` argument.
    /// * `source_lang`: Language of the source terms in ``term_updates``.
    /// * `term_updates`: Mapping ``{lang_code: {source_term: translated_term}}``
    ///   for languages explicitly updated in this call.
    /// * `digest`: Optional digest function for source terms in
    ///   ``term_updates`` when the caller sends digested source keys.
    /// * `overwrite`: Controls merge priority between incoming
    ///   ``term_updates`` and the prior term mappings derived from the stored
    ///   field value. When ``True`` (default), incoming updates take priority;
    ///   when ``False``, prior mappings take priority. Prior mappings are
    ///   those where the stored term differs from the source term
    ///   (``term != src``). see
    ///   ``TestStoredTranslations.test_translated_overwrite_false`` for more
    ///   details.
    /// * `delay_translations`: If ``True``, keep current non-updated language
    ///   values and store recomputed values in technical keys (``_lang``). If
    ///   ``False``, write recomputed values directly.
    ///
    /// Returns a new validated ``StoredTranslations`` result, or ``None``
    /// when no valid translation can be kept.
    #[allow(clippy::too_many_arguments)]
    pub async fn translated(
        &self,
        env: &Environment,
        field: &FieldDef,
        translate: &TranslateFunc,
        source_lang: &str,
        term_updates: &IndexMap<String, IndexMap<String, String>>,
        // `+ Send + Sync`: the async callers of the model methods hold the
        // digest across awaits (the future must stay Send), like the plain
        // `fn` pointer callbacks of terms.rs (`GetTextContentFn`).
        digest: Option<&(dyn Fn(&str) -> String + Send + Sync)>,
        overwrite: bool,
        delay_translations: bool,
    ) -> OdooResult<Option<StoredTranslations>> {
        let valid_langs = _valid_langs(&_get_active_by_code(env).await?, true);
        self._translated_impl(
            &valid_langs,
            field,
            translate,
            source_lang,
            term_updates,
            digest,
            overwrite,
            delay_translations,
        )
    }

    /// The body of [`translated`] (the ORM lookup done, `valid_langs` given).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn _translated_impl(
        &self,
        valid_langs: &BTreeSet<String>,
        field: &FieldDef,
        translate: &TranslateFunc,
        source_lang: &str,
        term_updates: &IndexMap<String, IndexMap<String, String>>,
        digest: Option<&(dyn Fn(&str) -> String + Send + Sync)>,
        overwrite: bool,
        delay_translations: bool,
    ) -> OdooResult<Option<StoredTranslations>> {
        // assert callable(field.translate)
        let mut valid_self = self
            ._validate_impl(valid_langs, field, Some(translate), false, true)?
            .unwrap_or_default();
        if valid_self.is_empty() {
            return Ok(None);
        }

        // For updated languages, use the latest synchronized value as base.
        if !delay_translations {
            for lang in term_updates.keys() {
                let technical = format!("_{lang}");
                if valid_self.raw_contains(&technical) {
                    let value = valid_self.pop(&technical).unwrap_or(Value::Null);
                    valid_self.set(lang.clone(), value);
                }
            }
        }

        let term_updates: IndexMap<String, IndexMap<String, String>> = term_updates
            .iter()
            .filter(|(_, src2term)| !src2term.is_empty())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if term_updates.is_empty() {
            return Ok(Some(valid_self));
        }

        let old_source_lang_value = valid_self
            .get_item(&format!("_{source_lang}"))
            .unwrap_or(Value::Null);
        let mut old_values_to_translate: IndexMap<String, Value> = IndexMap::new();
        for lang in term_updates.keys() {
            let value = valid_self
                .get_item(&format!("_{lang}"))
                .unwrap_or(Value::Null);
            if !value.py_eq(&old_source_lang_value) {
                old_values_to_translate.insert(lang.clone(), value);
            }
        }
        // {source_term: {lang: translated_term}}
        let old_translation_dictionary = Self::_get_translation_dictionary(
            field,
            Some(translate),
            &old_source_lang_value,
            &old_values_to_translate,
        )?;

        let mut term_updates = term_updates;
        if let Some(digest) = digest {
            // replace digested old source terms with real old source terms
            let digested2term: IndexMap<String, String> = old_translation_dictionary
                .keys()
                .map(|old_term| (digest(old_term), old_term.clone()))
                .collect();
            let mut updates: IndexMap<String, IndexMap<String, String>> = IndexMap::new();
            for (lang, src2term) in term_updates {
                let mut filtered: IndexMap<String, String> = IndexMap::new();
                for (src, term) in src2term {
                    if let Some(real) = digested2term.get(&src) {
                        filtered.insert(real.clone(), term);
                    }
                }
                updates.insert(lang, filtered);
            }
            term_updates = updates;
        }

        for (lang, src2term) in &term_updates {
            let mut old_src2term: IndexMap<String, String> = IndexMap::new();
            for (src, lang2term) in &old_translation_dictionary {
                if let Some(Some(term)) = lang2term.get(lang) {
                    if !term.is_empty() && term != src {
                        old_src2term.insert(src.clone(), term.clone());
                    }
                }
            }
            // new_src2term = {**old_src2term, **src2term} if overwrite else
            //                {**src2term, **old_src2term}
            let new_src2term: IndexMap<String, String> = if overwrite {
                let mut merged = old_src2term;
                merged.extend(src2term.clone());
                merged
            } else {
                let mut merged = src2term.clone();
                merged.extend(old_src2term);
                merged
            };
            let mut translation = (translate.func)(
                &|term: &str| -> Option<String> { new_src2term.get(term).cloned() },
                &old_source_lang_value,
            )?;
            if matches!(field.ty, FieldType::Html) {
                // a hack to sanitize html
                // Python: field._validated_cache_value(translation, env) — the
                // callable-translate branch of
                // `BaseString._validated_cache_value` (fields_textual.py:142):
                // value = self.translate(lambda t: None, value)
                translation = (translate.func)(&|_term: &str| None, &translation)?;
            }
            if delay_translations {
                valid_self.set(format!("_{lang}"), translation.clone());
                let en_us = valid_self.get_item("en_US").unwrap_or(Value::Null);
                valid_self.setdefault(lang.clone(), en_us);
            } else {
                valid_self.set(lang.clone(), translation.clone());
            }
        }
        Ok(Some(valid_self))
    }

    /// `extract_term_translations(env, field, source_lang, target_langs=None,
    /// include_identical=False)`: extract per-language term mappings from
    /// stored model_terms translations.
    ///
    /// * `env`: Odoo environment
    /// * `field`: A model_terms translated field; the callable itself is the
    ///   explicit `translate` argument
    /// * `source_lang`: Language of the source terms to extract against
    /// * `target_langs`: if provided, restrict output to these language codes
    /// * `include_identical`: if True, also keep terms where
    ///   translated_term == source_term
    ///
    /// Returns the terms mapping for each target language
    /// {lang: {src_term: translated_term}}.
    pub async fn extract_term_translations(
        &self,
        env: &Environment,
        field: &FieldDef,
        translate: &TranslateFunc,
        source_lang: &str,
        target_langs: Option<&BTreeSet<String>>,
        include_identical: bool,
    ) -> OdooResult<IndexMap<String, IndexMap<String, String>>> {
        let active_langs = _get_active_by_code(env).await?;
        let valid_langs = _valid_langs(&active_langs, true);
        self._extract_term_translations_impl(
            &valid_langs,
            &active_langs,
            field,
            translate,
            source_lang,
            target_langs,
            include_identical,
        )
    }

    /// The body of [`extract_term_translations`] (the ORM lookup done,
    /// `valid_langs`/`active_langs` given).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn _extract_term_translations_impl(
        &self,
        valid_langs: &BTreeSet<String>,
        active_langs: &BTreeSet<String>,
        field: &FieldDef,
        translate: &TranslateFunc,
        source_lang: &str,
        target_langs: Option<&BTreeSet<String>>,
        include_identical: bool,
    ) -> OdooResult<IndexMap<String, IndexMap<String, String>>> {
        let valid_self = self
            ._validate_impl(valid_langs, field, Some(translate), false, true)?
            .unwrap_or_default();
        if valid_self.is_empty() {
            return Ok(IndexMap::new());
        }

        let source_value = valid_self
            .get_item(&format!("_{source_lang}"))
            .unwrap_or(Value::Null);

        let mut target_lang_values: IndexMap<String, Value> = IndexMap::new();
        for lang in valid_self.keys() {
            if lang.starts_with('_') || lang == source_lang {
                continue;
            }
            if let Some(target_langs) = target_langs {
                if !target_langs.contains(lang) {
                    continue;
                }
            }
            let value = valid_self
                .get_item(&format!("_{lang}"))
                .unwrap_or(Value::Null);
            if !value.py_eq(&source_value) {
                target_lang_values.insert(lang.clone(), value);
            }
        }
        if target_lang_values.is_empty() && !include_identical {
            return Ok(IndexMap::new());
        }

        // {source_term: {lang: translated_term}}
        let translation_dictionary = Self::_get_translation_dictionary(
            field,
            Some(translate),
            &source_value,
            &target_lang_values,
        )?;

        // Invert to {lang: {source_term: translated_term}}
        let mut result: IndexMap<String, IndexMap<String, String>> = IndexMap::new();
        for (source_term, lang2term) in &translation_dictionary {
            for (lang, translated_term) in lang2term {
                let Some(translated_term) = translated_term else {
                    continue;
                };
                if include_identical || source_term.as_str() != translated_term.as_str() {
                    result
                        .entry(lang.clone())
                        .or_default()
                        .insert(source_term.clone(), translated_term.clone());
                }
            }
        }

        if include_identical {
            let langs: Vec<&String> = match target_langs {
                None => active_langs.iter().collect(),
                Some(target_langs) => target_langs.iter().collect(),
            };
            for lang in langs {
                if !result.contains_key(lang) {
                    result.insert(
                        lang.clone(),
                        translation_dictionary
                            .keys()
                            .map(|source_term| (source_term.clone(), source_term.clone()))
                            .collect(),
                    );
                }
            }
        }

        Ok(result)
    }
}

/// Python: `env['res.lang']._get_active_by('code')` — the active language
/// codes (the keys of the `{code: lang record}` mapping the model method
/// returns).
async fn _get_active_by_code(env: &Environment) -> OdooResult<BTreeSet<String>> {
    let result = env
        .model("res.lang")
        .call("_get_active_by", &[v!("code")], &Object::new())
        .await?;
    match result {
        Ret::Value(value) => Ok(value
            .as_object()
            .map(|object| object.keys().cloned().collect())
            .ok_or_else(|| OdooError::internal("_get_active_by did not return a dict"))?),
        _ => Err(OdooError::internal("_get_active_by did not return a dict")),
    }
}

/// `valid_langs = active_langs.keys() | {'en_US'}`, plus the `'_'`-prefixed
/// technical codes when the field is model_terms translated
/// (`valid_langs |= {'_' + lang for lang in valid_langs}`).
fn _valid_langs(active_langs: &BTreeSet<String>, technical: bool) -> BTreeSet<String> {
    let mut valid: BTreeSet<String> = active_langs.clone();
    valid.insert("en_US".to_string());
    if technical {
        let technical_codes: Vec<String> = valid.iter().map(|lang| format!("_{lang}")).collect();
        valid.extend(technical_codes);
    }
    valid
}

/// `adapt_translated_field_value(env, field, val, adapter)`: apply an adapter
/// to a translated field value, handling all supported value formats.
///
/// Translated fields accept either a plain string (single language) or a dict
/// mapping language codes to translated strings. This function applies the
/// adapter to each value, preserving None and False as-is.
///
/// * `env`: the Odoo environment
/// * `field`: the translated field
/// * `val`: the value to adapt; can be a dict {lang: value}, a plain string,
///   or None/False
/// * `adapter`: callable(lang, value) -> str; receives language code and
///   value, returns the adapted value for each translation
///
/// Returns the adapted value in the same format as ``val``. The
/// `StoredTranslations` dict branch lives in [`adapt_stored_translations`]
/// (the Rust port keeps the two shapes as separate types).
pub async fn adapt_translated_field_value(
    env: &Environment,
    field: &FieldDef,
    val: &Value,
    adapter: &dyn Fn(&str, &str) -> OdooResult<String>,
) -> OdooResult<Value> {
    if val.is_null() || matches!(val, Value::Bool(false)) {
        return Ok(val.clone());
    }
    let Some(dict) = val.as_object() else {
        // plain string: adapt with the environment language
        let lang = env.lang().await?.unwrap_or_else(|| "en_US".to_string());
        let value = val.as_str().ok_or_else(|| {
            OdooError::internal(
                "adapt_translated_field_value: value is neither a dict nor a string",
            )
        })?;
        return Ok(Value::from(adapter(&lang, value)?));
    };
    // assert field.translate
    debug_assert!(
        field.is_translated(),
        "adapt_translated_field_value requires a translated field"
    );
    // adapted = {k: adapter(k, v) for k, v in val.items()
    //            if k == 'en_US' or env['res.lang']._lang_get(k)}
    let mut adapted = Object::new();
    for (k, v) in dict {
        let value = v.as_str().ok_or_else(|| {
            OdooError::internal("adapt_translated_field_value: value is not a string")
        })?;
        if k == "en_US" || lang_get_is_truthy(env, k).await? {
            adapted.insert(k.clone(), Value::from(adapter(k, value)?));
        }
    }
    Ok(Value::Object(adapted))
}

/// Python: `env['res.lang']._lang_get(code)` — a recordset, truthy when
/// non-empty (the same match as `Environment::lang`).
async fn lang_get_is_truthy(env: &Environment, code: &str) -> OdooResult<bool> {
    Ok(match env
        .model("res.lang")
        .call("_lang_get", &[Value::from(code)], &Object::new())
        .await?
    {
        Ret::Value(value) => value.is_truthy(),
        Ret::Records(recs) => !recs.is_empty(),
        Ret::None => false,
    })
}

/// The `isinstance(val, StoredTranslations)` branch of Python's
/// `adapt_translated_field_value` (translate.py:956-962): filter the
/// languages, then keep the values the field accepts in cache.
pub async fn adapt_stored_translations(
    env: &Environment,
    field: &FieldDef,
    val: &StoredTranslations,
    adapter: &dyn Fn(&str, &str) -> OdooResult<String>,
) -> OdooResult<StoredTranslations> {
    // adapted = {k: adapter(k, v) for k, v in val.items()
    //            if k == 'en_US' or env['res.lang']._lang_get(k)}
    let mut adapted: IndexMap<String, Value> = IndexMap::new();
    for (k, v) in val.as_dict() {
        let value = v.as_str().ok_or_else(|| {
            OdooError::internal("adapt_stored_translations: value is not a string")
        })?;
        if k == "en_US" || lang_get_is_truthy(env, k).await? {
            adapted.insert(k.clone(), Value::from(adapter(k, value)?));
        }
    }
    // model = env[field.model_name]
    // StoredTranslations({
    //     k: cache_v for k, v in adapted.items()
    //     if (cache_v := field.convert_to_cache(v, model)) is not None
    // })
    let model = env.model(&field.model_name);
    let mut result = Object::new();
    for (k, v) in adapted {
        let cache_v = field.convert_to_cache(&v, &model, true).await?;
        if !cache_v.is_null() {
            result.insert(k, cache_v);
        }
    }
    Ok(StoredTranslations::new(result))
}

/// `mark_as_copy(field_name)`: factory for a
/// `:attr:`~odoo.fields.Field.copy` callable that appends `` (copy)``.
///
/// Usage (Python):
///
/// ```text
/// name = fields.Char(..., copy=mark_as_copy('name'))
/// ```
///
/// Python builds and returns the `_mark_as_copy(record)` closure; the port is
/// the closure body itself (`record` is `rec`). The translation module and
/// language the Python reads off the calling frame (`env._`) are explicit
/// arguments here.
pub async fn mark_as_copy(
    rec: &Records,
    field_name: &str,
    module: &str,
    lang: &str,
) -> OdooResult<Value> {
    let field = rec.class().fields.get(field_name).ok_or_else(|| {
        OdooError::internal(format!("record {} has no field {field_name}", rec.model_name()))
    })?;
    // assert field.type == 'char'
    debug_assert!(
        matches!(field.ty, FieldType::Char),
        "mark_as_copy requires a char field"
    );
    let env = rec.env();
    // assert not callable(field.translate)
    debug_assert!(
        !matches!(
            &field.args,
            FieldArgs::Char { translate: Some(TranslateSpec::Callable(_)), .. }
        ),
        "mark_as_copy requires translate=True, not a callable"
    );
    let copy_value = |value: &Value| -> OdooResult<Value> {
        // Python: env._('%s (copy)', value)
        let translated = get_translation(module, lang, "%s (copy)", value)?;
        Ok(Value::from(translated))
    };
    if field.is_translated() {
        // Python: translations = record._get_stored_translations(field_name)
        // if not translations: return False
        let Some(translations) = rec._get_stored_translations(field_name).await? else {
            return Ok(Value::Bool(false));
        };
        // adapt_translated_field_value(env, field, translations, lambda lang, v:
        //     record.with_context(lang=lang).env._('%s (copy)', v))
        // — `translations` is a StoredTranslations: the `isinstance` branch
        let stored = StoredTranslations::new(translations);
        return Ok(Value::Object(
            adapt_stored_translations(env, field, &stored, &|adapted_lang, value| {
                get_translation(module, adapted_lang, "%s (copy)", &Value::from(value))
            })
            .await?
            .into_dict(),
        ));
    }
    let value = rec.get(field_name).await?;
    if matches!(value, Value::Bool(false)) {
        return Ok(value);
    }
    copy_value(&value)
}

// ---------------------------------------------------------------------------
// tests — the cases of TestStoredTranslations in
// odoo/addons/test_base/tests/test_tools/test_translate.py that need no
// database (the res.lang lookup is passed through the `*_impl` variants)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The active languages of the Python test setup (en_US always, plus the
    /// activated fr_FR and nl_NL).
    fn active_langs() -> BTreeSet<String> {
        BTreeSet::from(["en_US".to_string(), "fr_FR".to_string(), "nl_NL".to_string()])
    }

    fn valid_langs(technical: bool) -> BTreeSet<String> {
        _valid_langs(&active_langs(), technical)
    }

    fn html_field() -> FieldDef {
        // Python: fields.Html() with translate = html_translate — the callable
        // itself is passed to the calls; the field only carries the flag
        let mut field = FieldDef::html("arch_db").translate(TranslateSpec::Bool(true));
        field.setup_attrs("ir.ui.view", "arch_db");
        field
    }

    /// A model_terms field of type text for the `translated()` tests: the
    /// `field.type == 'html'` branch (`field._validated_cache_value`) is a
    /// `todo!()` of the ORM unit; every other step of the algorithm is
    /// identical for both types.
    fn translated_test_field() -> FieldDef {
        let mut field = FieldDef::text("arch_db").translate(TranslateSpec::Bool(true));
        field.setup_attrs("ir.ui.view", "arch_db");
        field
    }

    fn xml_field() -> FieldDef {
        // Python: fields.Text() with translate = xml_translate
        let mut field = FieldDef::text("arch_db").translate(TranslateSpec::Bool(true));
        field.setup_attrs("ir.ui.view", "arch_db");
        field
    }

    fn char_field() -> FieldDef {
        let mut field = FieldDef::char("name").translate(TranslateSpec::Bool(true));
        field.setup_attrs("res.partner", "name");
        field
    }

    fn stored(pairs: &[(&str, &str)]) -> StoredTranslations {
        StoredTranslations::new(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), Value::from(*v)))
                .collect(),
        )
    }

    fn dict_of(stored: &StoredTranslations) -> Vec<(String, String)> {
        // sorted: Python's assertEqual on dicts ignores the insertion order
        let mut pairs: Vec<(String, String)> = stored
            .as_dict()
            .iter()
            .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_string()))
            .collect();
        pairs.sort();
        pairs
    }

    /// The expected (key, value) pairs, sorted like [`dict_of`].
    fn expected(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, s)| (k.to_string(), s.to_string()))
            .collect();
        v.sort();
        v
    }

    fn parsed(translate: &TranslateFunc, value: &str) -> ParsedTranslation {
        ParsedTranslation::new(translate, value).unwrap()
    }

    /// `{lang: value}` dict of plain strings.
    fn vals_dict(pairs: &[(&str, &str)]) -> IndexMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Value::from(*v)))
            .collect()
    }

    /// `{lang: value}` dict of optional strings (for the mapping comparison).
    fn vals_opt(pairs: &[(&str, &str)]) -> IndexMap<String, Option<String>> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), Some(v.to_string())))
            .collect()
    }

    // --- fallback_langs() ---

    #[test]
    fn test_fallback_langs() {
        // fallback_langs returns the correct fallback languages.
        assert_eq!(StoredTranslations::fallback_langs("en_US"), vec!["en_US"]);
        assert_eq!(StoredTranslations::fallback_langs("fr_FR"), vec!["fr_FR", "en_US"]);
        assert_eq!(
            StoredTranslations::fallback_langs("_en_US"),
            vec!["_en_US", "en_US"]
        );
        assert_eq!(
            StoredTranslations::fallback_langs("_fr_FR"),
            vec!["_fr_FR", "fr_FR", "_en_US", "en_US"]
        );
    }

    // --- _get_translation_dictionary() ---

    #[test]
    fn test_get_translation_dictionary() {
        let field = char_field();
        let html_field = html_field();
        let html = TranslateFunc::html();

        let mapping = StoredTranslations::_get_translation_dictionary(
            &field,
            None,
            &Value::from("Knife"),
            &vals_dict(&[("fr_FR", "Couteau"), ("nl_NL", "Mes")]),
        )
        .unwrap();
        assert_eq!(mapping.len(), 1);
        assert_eq!(
            mapping.get("Knife").unwrap(),
            &vals_opt(&[("fr_FR", "Couteau"), ("nl_NL", "Mes")])
        );

        let mapping = StoredTranslations::_get_translation_dictionary(
            &html_field,
            Some(&html),
            &Value::from("<p>Knife</p><p>Fork</p>"),
            &vals_dict(&[
                ("fr_FR", "<p>Couteau</p><p>Fourchette</p>"),
                ("nl_NL", "<p>Mes</p><p>Vork</p>"),
            ]),
        )
        .unwrap();
        assert_eq!(
            mapping.get("Knife").unwrap(),
            &vals_opt(&[("fr_FR", "Couteau"), ("nl_NL", "Mes")])
        );
        assert_eq!(
            mapping.get("Fork").unwrap(),
            &vals_opt(&[("fr_FR", "Fourchette"), ("nl_NL", "Vork")])
        );

        let mapping = StoredTranslations::_get_translation_dictionary(
            &field,
            None,
            &Value::from(""),
            &vals_dict(&[("fr_FR", "Couteau")]),
        )
        .unwrap();
        assert_eq!(mapping.get("").unwrap(), &vals_opt(&[("fr_FR", "Couteau")]));

        let mapping = StoredTranslations::_get_translation_dictionary(
            &field,
            None,
            &Value::from(""),
            &vals_dict(&[("fr_FR", "")]),
        )
        .unwrap();
        assert_eq!(mapping.get("").unwrap(), &vals_opt(&[("fr_FR", "")]));

        let mapping = StoredTranslations::_get_translation_dictionary(
            &html_field,
            Some(&html),
            &Value::from("<div></div>"),
            &vals_dict(&[("fr_FR", "<div></div>")]),
        )
        .unwrap();
        assert!(mapping.is_empty());
    }

    #[test]
    fn test_get_translation_dictionary_bad_from_lang_value() {
        let field = char_field();
        let html_field = html_field();
        let html = TranslateFunc::html();

        for source in [Value::Bool(false), Value::Null] {
            let mapping = StoredTranslations::_get_translation_dictionary(
                &field,
                None,
                &source,
                &vals_dict(&[("fr_FR", "Couteau")]),
            )
            .unwrap();
            assert!(mapping.is_empty());

            let mapping = StoredTranslations::_get_translation_dictionary(
                &html_field,
                Some(&html),
                &source,
                &vals_dict(&[("fr_FR", "Couteau")]),
            )
            .unwrap();
            assert!(mapping.is_empty());
        }
    }

    #[test]
    fn test_get_translation_dictionary_missing_to_lang_values() {
        let field = char_field();
        let html_field = html_field();
        let html = TranslateFunc::html();

        let mapping = StoredTranslations::_get_translation_dictionary(
            &field,
            None,
            &Value::from("Knife"),
            &IndexMap::new(),
        )
        .unwrap();
        assert_eq!(mapping.get("Knife").unwrap(), &IndexMap::new());

        let mapping = StoredTranslations::_get_translation_dictionary(
            &html_field,
            Some(&html),
            &Value::from("<p>Knife</p>"),
            &IndexMap::new(),
        )
        .unwrap();
        assert_eq!(mapping.get("Knife").unwrap(), &IndexMap::new());
    }

    #[test]
    fn test_get_translation_dictionary_bad_to_lang_values() {
        // bad to_lang_values will fallback to the from_lang_value
        let field = char_field();
        let html_field = html_field();
        let html = TranslateFunc::html();

        let to = IndexMap::from([
            ("fr_FR".to_string(), Value::from("Couteau")),
            ("nl_NL".to_string(), Value::Bool(false)),
            ("es_ES".to_string(), Value::Null),
        ]);
        let mapping = StoredTranslations::_get_translation_dictionary(
            &field,
            None,
            &Value::from("Knife"),
            &to,
        )
        .unwrap();
        assert_eq!(
            mapping.get("Knife").unwrap(),
            &vals_opt(&[("fr_FR", "Couteau"), ("nl_NL", "Knife"), ("es_ES", "Knife")])
        );

        let to = IndexMap::from([
            ("fr_FR".to_string(), Value::from("<p>Couteau</p>")),
            ("nl_NL".to_string(), Value::Null),
            ("es_ES".to_string(), Value::Bool(false)),
        ]);
        let mapping = StoredTranslations::_get_translation_dictionary(
            &html_field,
            Some(&html),
            &Value::from("<p>Knife</p><p>Fork</p>"),
            &to,
        )
        .unwrap();
        assert_eq!(
            mapping.get("Knife").unwrap(),
            &vals_opt(&[("fr_FR", "Knife"), ("nl_NL", "Knife"), ("es_ES", "Knife")])
        );
        assert_eq!(
            mapping.get("Fork").unwrap(),
            &vals_opt(&[("fr_FR", "Fork"), ("nl_NL", "Fork"), ("es_ES", "Fork")])
        );
    }

    // --- dict read tests: get_item, contains, get ---

    #[test]
    fn test_getitem() {
        let st = stored(&[
            ("en_US", "English"),
            ("fr_FR", "French"),
            ("nl_NL", "Dutch"),
            ("_nl_NL", "_Dutch"),
        ]);
        assert_eq!(st.get_item("en_US").unwrap().as_str(), Some("English"));
        assert_eq!(st.get_item("_en_US").unwrap().as_str(), Some("English"));
        assert_eq!(st.get_item("fr_FR").unwrap().as_str(), Some("French"));
        assert_eq!(st.get_item("_fr_FR").unwrap().as_str(), Some("French"));
        assert_eq!(st.get_item("nl_NL").unwrap().as_str(), Some("Dutch"));
        assert_eq!(st.get_item("_nl_NL").unwrap().as_str(), Some("_Dutch"));
        assert_eq!(st.get_item("es_ES").unwrap().as_str(), Some("English"));
        assert_eq!(st.get_item("_es_ES").unwrap().as_str(), Some("English"));
    }

    #[test]
    fn test_contains() {
        let st = stored(&[("en_US", "English"), ("fr_FR", "French")]);
        assert!(st.contains("en_US"));
        assert!(st.contains("_en_US"));
        assert!(st.contains("fr_FR"));
        assert!(st.contains("_fr_FR"));
        assert!(st.contains("nl_NL"));
        assert!(st.contains("_nl_NL"));
    }

    #[test]
    fn test_get() {
        let st = stored(&[
            ("en_US", "English"),
            ("fr_FR", "French"),
            ("nl_NL", "Dutch"),
            ("_nl_NL", "_Dutch"),
        ]);
        assert_eq!(st.get("en_US").unwrap().as_str(), Some("English"));
        assert_eq!(st.get("_en_US").unwrap().as_str(), Some("English"));
        assert_eq!(st.get("fr_FR").unwrap().as_str(), Some("French"));
        assert_eq!(st.get("_fr_FR").unwrap().as_str(), Some("French"));
        assert_eq!(st.get("nl_NL").unwrap().as_str(), Some("Dutch"));
        assert_eq!(st.get("_nl_NL").unwrap().as_str(), Some("_Dutch"));
        assert_eq!(st.get("es_ES").unwrap().as_str(), Some("English"));
        assert_eq!(st.get("_es_ES").unwrap().as_str(), Some("English"));
    }

    // illegal data: pin current best-effort behavior (not a contract; may change)
    #[test]
    fn test_read_none_value() {
        let mut st = stored(&[("en_US", "English"), ("fr_FR", "")]);
        st.set("fr_FR", Value::Null); // illegal: fr_FR is None
        assert_eq!(st.get_item("fr_FR").unwrap().as_str(), Some("English")); // consistent with sql query result
    }

    // illegal data: pin current best-effort behavior (not a contract; may change)
    #[test]
    fn test_read_missing_en() {
        let st = stored(&[("fr_FR", "French")]); // illegal: en_US is missing
        assert_eq!(st.get_item("en_US"), None);
    }

    // --- normalize() / validate() ---

    #[test]
    fn test_validate_success() {
        // validated with valid data passes without modification.
        let field = char_field();
        let st = stored(&[("en_US", "English"), ("fr_FR", "French")]);
        st._validate_impl(&valid_langs(false), &field, None, true, false)
            .unwrap();
        let result = st
            ._validate_impl(&valid_langs(false), &field, None, true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "English"),
                ("fr_FR", "French"),
            ])
        );

        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<div>English</div>"),
            ("_en_US", "<p>English</p>"),
            ("fr_FR", "<p>French</p>"),
        ]);
        st._validate_impl(&valid_langs(true), &html_field, Some(&html), true, false)
            .unwrap();
        let result = st
            ._validate_impl(&valid_langs(true), &html_field, Some(&html), true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<div>English</div>"),
                ("_en_US", "<p>English</p>"),
                ("fr_FR", "<p>French</p>"),
            ])
        );
    }

    #[test]
    fn test_validate_languages() {
        // validated with invalid languages.
        let field = char_field();
        let st = stored(&[
            ("en_US", "English"),
            ("fr_FR", "French"),
            ("fr_BE", "Invalid"), // non-active language
        ]);
        assert!(st
            ._validate_impl(&valid_langs(false), &field, None, true, false)
            .is_err());
        let result = st
            ._validate_impl(&valid_langs(false), &field, None, true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "English"),
                ("fr_FR", "French"),
                // fr_BE should be popped since the it is not active language
            ])
        );

        let st = stored(&[
            ("en_US", "English"),
            ("_en_US", "Invalid"), // technical language
            ("fr_FR", "French"),
        ]);
        assert!(st
            ._validate_impl(&valid_langs(false), &field, None, true, false)
            .is_err());
        let result = st
            ._validate_impl(&valid_langs(false), &field, None, true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "English"),
                // _en_US should be popped for `field.translate is True`
                ("fr_FR", "French"),
            ])
        );

        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<div>English</div>"),
            ("fr_FR", "<div>French</div>"),
            ("fr_BE", "<div>Invalid</div>"), // non-active language
        ]);
        assert!(st
            ._validate_impl(&valid_langs(true), &html_field, Some(&html), true, false)
            .is_err());
        let result = st
            ._validate_impl(&valid_langs(true), &html_field, Some(&html), true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<div>English</div>"),
                ("fr_FR", "<div>French</div>"),
                // fr_BE should be popped since the it is not active language
            ])
        );

        let st = stored(&[
            ("en_US", "<p>Old English</p>"),
            ("fr_FR", "<div>French</div>"),
            ("_en_US", "<div>English</div>"), // technical language
        ]);
        st._validate_impl(&valid_langs(true), &html_field, Some(&html), true, false)
            .unwrap(); // no error should be raised
        let result = st
            ._validate_impl(&valid_langs(true), &html_field, Some(&html), true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<p>Old English</p>"),
                ("fr_FR", "<div>French</div>"),
                // should be kept for callable(field.translate)
                ("_en_US", "<div>English</div>"),
            ])
        );
    }

    #[test]
    fn test_validate_none_value() {
        // validated with None value.
        let field = char_field();
        let mut st = stored(&[("en_US", "English"), ("fr_FR", "French")]);
        st.set("fr_FR", Value::Null);
        assert!(st
            ._validate_impl(&valid_langs(false), &field, None, true, false)
            .is_err());
        let result = st
            ._validate_impl(&valid_langs(false), &field, None, true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "English"),
                // fr_FR should be popped since it has None value
            ])
        );

        let mut st = stored(&[("en_US", "English"), ("fr_FR", "French")]);
        st.set("en_US", Value::Null);
        assert!(st
            ._validate_impl(&valid_langs(false), &field, None, true, false)
            .is_err());
        let result = st
            ._validate_impl(&valid_langs(false), &field, None, true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("fr_FR", "French"),
                // en_US should be popped and refilled
                ("en_US", "French"),
            ])
        );

        let mut st = stored(&[("en_US", "English"), ("fr_FR", "French")]);
        st.set("en_US", Value::Null);
        st.set("fr_FR", Value::Null);
        assert!(st
            ._validate_impl(&valid_langs(false), &field, None, true, false)
            .is_err());
        let result = st
            ._validate_impl(&valid_langs(false), &field, None, true, true)
            .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_validate_missing_en_us() {
        // validated with missing en_US.
        let field = char_field();
        let st = stored(&[("fr_FR", "French"), ("nl_NL", "Dutch")]);
        assert!(st
            ._validate_impl(&valid_langs(false), &field, None, true, false)
            .is_err());
        let result = st
            ._validate_impl(&valid_langs(false), &field, None, true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("fr_FR", "French"),
                ("nl_NL", "Dutch"),
                // en_US should be added
                ("en_US", "French"),
            ])
        );

        let st = StoredTranslations::new(Object::new());
        assert!(st
            ._validate_impl(&valid_langs(false), &field, None, true, false)
            .is_err());
        let result = st
            ._validate_impl(&valid_langs(false), &field, None, true, true)
            .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_validate_technical_languages() {
        // validated with technical languages
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<div>Hello</div>"),
            ("_en_US", "<p>Hello</p>"),
            ("_fr_FR", "<p>Bonjour</p>"), // has _fr_FR but not fr_FR
            ("nl_NL", "<p>Hallo</p>"),
        ]);
        assert!(st
            ._validate_impl(&valid_langs(true), &html_field, Some(&html), true, false)
            .is_err());
        let result = st
            ._validate_impl(&valid_langs(true), &html_field, Some(&html), true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<div>Hello</div>"),
                ("_en_US", "<p>Hello</p>"),
                ("_fr_FR", "<p>Bonjour</p>"),
                ("nl_NL", "<p>Hallo</p>"),
                // _fr_FR should be added with en_US value
                ("fr_FR", "<div>Hello</div>"),
            ])
        );
    }

    #[test]
    fn test_validate_callable_translate() {
        // validated with callable(field.translate)
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<div>Hello</div>"),
            ("fr_FR", "<div>Bonjour</div>"),
            ("_fr_FR", "<p>Bonjour</p>"), // different structure from en_US
        ]);
        assert!(st
            ._validate_impl(&valid_langs(true), &html_field, Some(&html), true, false)
            .is_err());
        let result = st
            ._validate_impl(&valid_langs(true), &html_field, Some(&html), true, true)
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<div>Hello</div>"),
                // fr_FR and _fr_FR are popped since they have different structure from en_US
            ])
        );
    }

    // --- written() ---

    #[test]
    fn test_written_empty_translation_dict() {
        // written with empty translation_dict returns early.
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = StoredTranslations::new(Object::new());
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &IndexMap::new(),
                false,
                false,
            )
            .unwrap();
        assert!(result.is_none());

        let st = stored(&[("fr_FR", "<div>French</div>")]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &IndexMap::new(),
                false,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("fr_FR", "<div>French</div>"),
                // should auto fix en_US
                ("en_US", "<div>French</div>"),
            ])
        );
    }

    #[test]
    fn test_written_to_empty_stored_translations() {
        // written to empty StoredTranslations updates values.
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = StoredTranslations::new(Object::new());
        let translation_dict = IndexMap::from([
            ("fr_FR".to_string(), parsed(&html, "<div>New French</div>")),
            ("nl_NL".to_string(), parsed(&html, "<div>New Dutch</div>")),
        ]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &translation_dict,
                false,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<div>New French</div>"),
                ("fr_FR", "<div>New French</div>"),
                ("nl_NL", "<div>New Dutch</div>"),
            ])
        );

        let st = StoredTranslations::new(Object::new());
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &IndexMap::new(),
                false,
                false,
            )
            .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_written_model_terms_translations_terms_only() {
        // written for model terms translated fields without terms updated only
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<p>Old Knife</p>"),
            ("_en_US", "<div>Knife</div>"),
            ("fr_FR", "<p>Vieux Couteau</p>"),
            ("_fr_FR", "<div>Couteau</div>"),
        ]);
        let translation_dict = IndexMap::from([
            // new translation for nl_NL
            ("nl_NL".to_string(), parsed(&html, "<div>Mes</div>")),
            // confirm the fr_FR translation is not changed
            ("fr_FR".to_string(), parsed(&html, "<div>Couteau</div>")),
        ]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &translation_dict,
                false,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                // delay translation for en_US is kept
                ("en_US", "<p>Old Knife</p>"),
                // en_US term translation shouldn't be lost
                ("_en_US", "<div>Knife</div>"),
                // confirms old value
                ("fr_FR", "<div>Couteau</div>"),
                // use new translation mapping Knife -> Mes
                ("nl_NL", "<div>Mes</div>"),
            ])
        );
    }

    #[test]
    fn test_written_model_terms_translations_content_change() {
        // written for model terms translated fields with content changes
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<div>Knife</div>"),
            ("fr_FR", "<p>Couteau</p>"),
            ("_fr_FR", "<div>Couteau</div>"),
            ("nl_NL", "<p>Mes</p>"),
            ("_nl_NL", "<div>Mes</div>"),
        ]);
        let translation_dict = IndexMap::from([
            (
                "en_US".to_string(),
                parsed(&html, "<div>Knife</div><div>Fork</div>"),
            ),
            (
                "fr_FR".to_string(),
                parsed(&html, "<div>Couteau</div><div>Fourchette</div>"),
            ),
        ]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &translation_dict,
                false,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                (
                    "en_US",
                    "<div>Knife</div><div>Fork</div>"
                ),
                (
                    "fr_FR",
                    "<div>Couteau</div><div>Fourchette</div>"
                ),
                (
                    "nl_NL",
                    "<div>Mes</div><div>Fork</div>"
                ),
            ])
        );
    }

    #[test]
    fn test_written_model_terms_translations_content_change_delay_translations() {
        // written with `delay_translations=True`
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<p>Knife</p>"),
            ("fr_FR", "<div>Couteau</div>"),
            ("_fr_FR", "<p>Couteau</p>"),
            ("nl_NL", "<div>Mes</div>"),
            ("_nl_NL", "<p>Mes</p>"),
        ]);
        let translation_dict = IndexMap::from([
            ("en_US".to_string(), parsed(&html, "<div>Fork</div>")),
            ("fr_FR".to_string(), parsed(&html, "<div>Fourchette</div>")),
        ]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &translation_dict,
                false,
                true,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<div>Fork</div>"),
                ("fr_FR", "<div>Fourchette</div>"),
                // delay translation for nl_NL is kept
                ("nl_NL", "<div>Mes</div>"),
                ("_nl_NL", "<div>Fork</div>"),
            ])
        );

        let st = stored(&[
            ("en_US", "<p>Knife</p>"),
            ("fr_FR", "<div>Couteau</div>"),
            ("_fr_FR", "<p>Couteau</p>"),
            ("nl_NL", "<div>Mes</div>"),
            ("_nl_NL", "<p>Mes</p>"),
        ]);
        let translation_dict = IndexMap::from([
            ("en_US".to_string(), parsed(&html, "<div>Knife</div>")),
            ("fr_FR".to_string(), parsed(&html, "<div>Couteau</div>")),
        ]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &translation_dict,
                false,
                true,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<div>Knife</div>"),
                ("fr_FR", "<div>Couteau</div>"),
                // new _nl_NL is the same as the old nl_NL, merge them into nl_NL
                ("nl_NL", "<div>Mes</div>"),
            ])
        );
    }

    #[test]
    fn test_written_model_terms_translations_close_match() {
        // written can migrate term translations from an old term to a new
        // close term
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<p>placeholder</p>"),
            ("_en_US", "<div>Hella World</div>"), // typo "Hella"
            ("fr_FR", "<p>Bonjour le monde</p>"),
            ("_fr_FR", "<div>Bonjour le monde</div>"),
        ]);
        let translation_dict = IndexMap::from([(
            "en_US".to_string(),
            parsed(&html, "<div>Hello World</div>"),
        )]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &translation_dict,
                false,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<div>Hello World</div>"),
                ("fr_FR", "<div>Bonjour le monde</div>"),
            ])
        );

        let st = stored(&[
            ("en_US", "<p>placeholder</p>"),
            // typo "Hella"
            ("_en_US", "<div>Hella World</div><div>Hello World</div>"),
            // typo "Bonjaur"
            ("fr_FR", "<p>Bonjaur le monde</p><div>Bonjour le monde</div>"),
            ("_fr_FR", "<p>Bonjaur le monde</p><div>Bonjour le monde</div>"),
        ]);
        let translation_dict = IndexMap::from([(
            "en_US".to_string(),
            parsed(&html, "<div>Hello World</div><div>Hello World</div>"),
        )]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &translation_dict,
                false,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                (
                    "en_US",
                    "<div>Hello World</div><div>Hello World</div>"
                ),
                (
                    "fr_FR",
                    "<div>Bonjour le monde</div><div>Bonjour le monde</div>"
                ),
            ])
        );
    }

    #[test]
    fn test_written_model_terms_translations_close_match_term_adapter() {
        // written with `adapt_close_terms=True` adapts close terms with term_adapter.
        let xml_field = xml_field();
        let xml = TranslateFunc::xml();
        let st = stored(&[
            (
                "en_US",
                "<form>English<div><i>English</i></div><div><span invisible=\"1\">English</span></div></form>",
            ),
            (
                "fr_FR",
                "<form>French<div><i>French</i></div><div><span invisible=\"1\">French</span></div></form>",
            ),
        ]);
        let translation_dict = IndexMap::from([(
            "en_US".to_string(),
            parsed(&xml, "<form><div><span invisible=\"0\">English</span></div></form>"),
        )]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &xml_field,
                &xml,
                &translation_dict,
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                (
                    "en_US",
                    "<form><div><span invisible=\"0\">English</span></div></form>"
                ),
                // <span invisible="1">French</span> is adapted to invisible="0"
                (
                    "fr_FR",
                    "<form><div><span invisible=\"0\">French</span></div></form>"
                ),
            ])
        );
    }

    #[test]
    fn test_written_model_terms_translations_term_no_get_text_content() {
        // Ensure terms without text content do not trigger incorrect
        // translation migration.
        let html_field = html_field();
        let html = TranslateFunc::html();
        assert_eq!(
            super::super::terms::get_text_content("<span help=\"Knife\"></span>"),
            ""
        );
        assert_eq!(
            super::super::terms::get_text_content("<span title=\"Knife\"></span>"),
            ""
        );
        let st = stored(&[
            (
                "en_US",
                "<div><span help=\"Knife\"></span></div><div><span help=\"Fork\"></span></div>",
            ),
            (
                "fr_FR",
                "<div><span help=\"Couteau\"></span></div><div><span help=\"Fourchette\"></span></div>",
            ),
        ]);
        let translation_dict = IndexMap::from([(
            "fr_FR".to_string(),
            parsed(
                &html,
                "<div><span title=\"Couteau\"></span></div><div><span title=\"Fourchette\"></span></div>",
            ),
        )]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &html_field,
                &html,
                &translation_dict,
                false,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                (
                    "en_US",
                    "<div><span title=\"Couteau\"></span></div><div><span title=\"Fourchette\"></span></div>"
                        
                ),
                (
                    "fr_FR",
                    "<div><span title=\"Couteau\"></span></div><div><span title=\"Fourchette\"></span></div>"
                        
                ),
            ])
        );
    }

    #[test]
    fn test_written_model_terms_translations_close_match_term_adapter_skip() {
        // written with `adapt_close_terms=True` skips migration.
        let field = xml_field();
        let xml = TranslateFunc::xml();
        let st = stored(&[
            (
                "en_US",
                "<form><i>English</i><div><span invisible=\"1\">English</span></div></form>",
            ),
            (
                "fr_FR",
                "<form><i>French</i><div><span invisible=\"1\">French</span></div></form>",
            ),
        ]);
        let translation_dict = IndexMap::from([(
            "en_US".to_string(),
            parsed(&xml, "<form><div title=\"English\"/>English</form>"),
        )]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &field,
                &xml,
                &translation_dict,
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                (
                    "en_US",
                    "<form><div title=\"English\"/>English</form>"
                ),
                (
                    "fr_FR",
                    "<form><div title=\"English\"/>English</form>"
                ),
            ])
        );

        let st = stored(&[
            (
                "en_US",
                "<form><i>English</i><div><span invisible=\"1\">English</span></div></form>",
            ),
            (
                "fr_FR",
                "<form><i>French</i><div><span invisible=\"1\">French</span></div></form>",
            ),
        ]);
        let translation_dict = IndexMap::from([(
            "en_US".to_string(),
            parsed(&xml, "<form><b>English</b></form>"),
        )]);
        let result = st
            ._written_impl(
                &valid_langs(true),
                &field,
                &xml,
                &translation_dict,
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<form><b>English</b></form>"),
                ("fr_FR", "<form><b>English</b></form>"),
            ])
        );
    }

    // --- translated() ---

    #[test]
    fn test_translated() {
        let html_field = translated_test_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<p>Knife</p><p>Fork</p>"),
            ("fr_FR", "<p>Couteau</p><p>Fourchette</p>"),
            ("nl_NL", "<p>Mes</p><p>Fork</p>"),
        ]);
        let term_updates = IndexMap::from([
            (
                "fr_FR".to_string(),
                IndexMap::from([("Knife".to_string(), "Canif".to_string())]),
            ),
            (
                "nl_NL".to_string(),
                IndexMap::from([("Fork".to_string(), "Vork".to_string())]),
            ),
        ]);
        let result = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "en_US",
                &term_updates,
                None,
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<p>Knife</p><p>Fork</p>"),
                ("fr_FR", "<p>Canif</p><p>Fourchette</p>"),
                ("nl_NL", "<p>Mes</p><p>Vork</p>"),
            ])
        );
    }

    #[test]
    fn test_translated_overwrite_false_scenario_a() {
        // overwrite=False preserves stored terms where source_term != lang_term.
        // It does NOT simply mean "preserve untranslated terms".
        let html_field = translated_test_field();
        let html = TranslateFunc::html();

        // --- Scenario A: Write FR, update EN translations, then update NL ---
        // Step 1: record written in French; en_US == fr_FR == fr1_fr2
        let st = stored(&[
            ("en_US", "<p>bonjour</p><p>monde</p>"),
            ("fr_FR", "<p>bonjour</p><p>monde</p>"),
        ]);

        // Step 2: update EN with FR-keyed terms; nl still falls back to the
        // new en_US
        let term_updates = IndexMap::from([(
            "en_US".to_string(),
            IndexMap::from([
                ("bonjour".to_string(), "hello".to_string()),
                ("monde".to_string(), "world".to_string()),
            ]),
        )]);
        let st = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "fr_FR",
                &term_updates,
                None,
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&st), expected(&[
                ("fr_FR", "<p>bonjour</p><p>monde</p>"),
                ("en_US", "<p>hello</p><p>world</p>"),
                // nl_NL not stored; falls back to en_US
            ])
        );

        // Step 3: update NL -> only term2 'monde'->'wereld'; term1 not
        // provided, inherited from the en_US fallback
        let term_updates = IndexMap::from([(
            "nl_NL".to_string(),
            IndexMap::from([("monde".to_string(), "wereld".to_string())]),
        )]);
        let st = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "fr_FR",
                &term_updates,
                None,
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&st), expected(&[
                ("fr_FR", "<p>bonjour</p><p>monde</p>"),
                ("en_US", "<p>hello</p><p>world</p>"),
                // term1 = 'hello' (inherited from en_US fallback via old_src2term)
                ("nl_NL", "<p>hello</p><p>wereld</p>"),
            ])
        );

        // Step 4: overwrite=False NL update -> term1 'hello' is treated as a
        // real translation and NOT overwritten by 'hallo'
        let term_updates = IndexMap::from([(
            "nl_NL".to_string(),
            IndexMap::from([("bonjour".to_string(), "hallo".to_string())]),
        )]);
        let st = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "fr_FR",
                &term_updates,
                None,
                false,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&st), expected(&[
                ("fr_FR", "<p>bonjour</p><p>monde</p>"),
                ("en_US", "<p>hello</p><p>world</p>"),
                // term1 unchanged: 'hello' != FR source 'bonjour' -> protected
                ("nl_NL", "<p>hello</p><p>wereld</p>"),
            ])
        );
    }

    #[test]
    fn test_translated_overwrite_false_scenario_b() {
        let html_field = translated_test_field();
        let html = TranslateFunc::html();

        // --- Scenario B: Write FR, update NL translations, then update EN ---
        // Step 1: record written in French; en_US == fr_FR == fr1_fr2
        let st = stored(&[
            ("en_US", "<p>bonjour</p><p>monde</p>"),
            ("fr_FR", "<p>bonjour</p><p>monde</p>"),
        ]);

        // Step 2: update NL first -> nl is not stored; its fallback equals the
        // FR source, so term1 falls back to the FR source, stored explicitly
        let term_updates = IndexMap::from([(
            "nl_NL".to_string(),
            IndexMap::from([("monde".to_string(), "wereld".to_string())]),
        )]);
        let st = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "fr_FR",
                &term_updates,
                None,
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&st), expected(&[
                ("en_US", "<p>bonjour</p><p>monde</p>"),
                ("fr_FR", "<p>bonjour</p><p>monde</p>"),
                // term1 = 'bonjour' (FR source) stored explicitly
                ("nl_NL", "<p>bonjour</p><p>wereld</p>"),
            ])
        );

        // Step 3: update EN with FR-keyed terms; nl_NL is not in term_updates
        let term_updates = IndexMap::from([(
            "en_US".to_string(),
            IndexMap::from([
                ("bonjour".to_string(), "hello".to_string()),
                ("monde".to_string(), "world".to_string()),
            ]),
        )]);
        let st = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "en_US",
                &term_updates,
                None,
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&st), expected(&[
                ("fr_FR", "<p>bonjour</p><p>monde</p>"),
                ("en_US", "<p>hello</p><p>world</p>"),
                // term1 = 'bonjour' != new en1 'hello', but not updated
                ("nl_NL", "<p>bonjour</p><p>wereld</p>"),
            ])
        );

        // Step 4: overwrite=False NL update -> term1 updated ('bonjour' ==
        // FR source 'bonjour' -> not protected)
        let term_updates = IndexMap::from([(
            "nl_NL".to_string(),
            IndexMap::from([("bonjour".to_string(), "hallo".to_string())]),
        )]);
        let st = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "fr_FR",
                &term_updates,
                None,
                false,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&st), expected(&[
                ("fr_FR", "<p>bonjour</p><p>monde</p>"),
                ("en_US", "<p>hello</p><p>world</p>"),
                // term1 updated
                ("nl_NL", "<p>hallo</p><p>wereld</p>"),
            ])
        );
    }

    #[test]
    fn test_translated_delay_translations() {
        let html_field = translated_test_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<p>Knife</p><p>Fork</p>"),
            ("fr_FR", "<p>Couteau</p><p>Fourchette</p>"),
        ]);
        let term_updates = IndexMap::from([
            (
                "fr_FR".to_string(),
                IndexMap::from([("Knife".to_string(), "Canif".to_string())]),
            ),
            (
                "nl_NL".to_string(),
                IndexMap::from([("Knife".to_string(), "Mes".to_string())]),
            ),
        ]);
        let result = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "en_US",
                &term_updates,
                None,
                true,
                true,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<p>Knife</p><p>Fork</p>"),
                ("fr_FR", "<p>Couteau</p><p>Fourchette</p>"),
                ("nl_NL", "<p>Knife</p><p>Fork</p>"),
                ("_fr_FR", "<p>Canif</p><p>Fourchette</p>"),
                ("_nl_NL", "<p>Mes</p><p>Fork</p>"),
            ])
        );
    }

    #[test]
    fn test_translated_with_digest() {
        let html_field = translated_test_field();
        let html = TranslateFunc::html();
        let digest = |term: &str| -> String {
            use sha2::{Digest, Sha256};
            format!("{:x}", Sha256::digest(term.as_bytes()))
        };
        let st = stored(&[("en_US", "<p>Knife</p>"), ("fr_FR", "<p>Couteau</p>")]);
        let term_updates = IndexMap::from([(
            "fr_FR".to_string(),
            IndexMap::from([(digest("Knife"), "Canif".to_string())]),
        )]);
        let result = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "en_US",
                &term_updates,
                Some(&digest),
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<p>Knife</p>"),
                ("fr_FR", "<p>Canif</p>"),
            ])
        );
    }

    #[test]
    fn test_translated_xml_field() {
        let xml_field = xml_field();
        let xml = TranslateFunc::xml();
        let st = stored(&[
            ("en_US", "<form>Knife</form>"),
            ("fr_FR", "<form>Couteau</form>"),
        ]);
        let term_updates = IndexMap::from([(
            "fr_FR".to_string(),
            IndexMap::from([("Knife".to_string(), "Canif".to_string())]),
        )]);
        let result = st
            ._translated_impl(
                &valid_langs(true),
                &xml_field,
                &xml,
                "en_US",
                &term_updates,
                None,
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<form>Knife</form>"),
                ("fr_FR", "<form>Canif</form>"),
            ])
        );
    }

    #[test]
    fn test_translated_empty_stored_translations() {
        let html_field = translated_test_field();
        let html = TranslateFunc::html();
        let st = StoredTranslations::new(Object::new());
        let term_updates = IndexMap::from([(
            "fr_FR".to_string(),
            IndexMap::from([("Knife".to_string(), "Couteau".to_string())]),
        )]);
        let result = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "en_US",
                &term_updates,
                None,
                true,
                false,
            )
            .unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn test_translated_empty_term_updates() {
        let html_field = translated_test_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<p>Knife</p>"),
            ("fr_FR", "<p>Couteau</p>"),
            ("_fr_FR", "<p>Canif</p>"),
        ]);
        let term_updates = IndexMap::from([("fr_FR".to_string(), IndexMap::new())]);
        // confirms translations in '_fr_FR'
        let result = st
            ._translated_impl(
                &valid_langs(true),
                &html_field,
                &html,
                "en_US",
                &term_updates,
                None,
                true,
                false,
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            dict_of(&result), expected(&[
                ("en_US", "<p>Knife</p>"),
                ("fr_FR", "<p>Canif</p>"),
            ])
        );
    }

    // --- extract_term_translations() ---

    #[test]
    fn test_extract_term_translations() {
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<p>Knife</p><p>Fork</p>"),
            ("fr_FR", "<p>Couteau</p><p>Fourchette</p>"),
            ("_fr_FR", "<p>Canif</p><p>Fourchette</p>"),
            ("nl_NL", "<p>Mes</p><p>Fork</p>"),
        ]);
        let result = st
            ._extract_term_translations_impl(
                &valid_langs(true),
                &active_langs(),
                &html_field,
                &html,
                "en_US",
                None,
                false,
            )
            .unwrap();
        assert_eq!(result.len(), 2);
        assert_eq!(
            result.get("fr_FR").unwrap(),
            &IndexMap::from([
                ("Knife".to_string(), "Canif".to_string()),
                ("Fork".to_string(), "Fourchette".to_string()),
            ])
        );
        assert_eq!(
            result.get("nl_NL").unwrap(),
            &IndexMap::from([("Knife".to_string(), "Mes".to_string())])
        );

        let st = stored(&[("en_US", "<p>Knife</p><p>Fork</p>")]);
        let result = st
            ._extract_term_translations_impl(
                &valid_langs(true),
                &active_langs(),
                &html_field,
                &html,
                "en_US",
                None,
                false,
            )
            .unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn test_extract_term_translations_target_languages() {
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<p>Knife</p><p>Fork</p>"),
            ("fr_FR", "<p>Couteau</p><p>Fourchette</p>"),
            ("nl_NL", "<p>Mes</p><p>Fork</p>"),
        ]);
        let target_langs = BTreeSet::from(["nl_NL".to_string()]);
        let result = st
            ._extract_term_translations_impl(
                &valid_langs(true),
                &active_langs(),
                &html_field,
                &html,
                "en_US",
                Some(&target_langs),
                false,
            )
            .unwrap();
        assert_eq!(
            result,
            IndexMap::from([(
                "nl_NL".to_string(),
                IndexMap::from([("Knife".to_string(), "Mes".to_string())])
            )])
        );

        let st = stored(&[("en_US", "<p>Knife</p><p>Fork</p>")]);
        let target_langs = BTreeSet::from(["fr_FR".to_string()]);
        let result = st
            ._extract_term_translations_impl(
                &valid_langs(true),
                &active_langs(),
                &html_field,
                &html,
                "en_US",
                Some(&target_langs),
                false,
            )
            .unwrap();
        assert!(result.is_empty());
    }

    #[test]
    fn test_extract_term_translations_include_identical() {
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = stored(&[
            ("en_US", "<p>Knife</p><p>Fork</p>"),
            ("nl_NL", "<p>Mes</p><p>Fork</p>"),
        ]);
        let target_langs = BTreeSet::from(["nl_NL".to_string()]);
        let result = st
            ._extract_term_translations_impl(
                &valid_langs(true),
                &active_langs(),
                &html_field,
                &html,
                "en_US",
                Some(&target_langs),
                true,
            )
            .unwrap();
        assert_eq!(
            result.get("nl_NL").unwrap(),
            &IndexMap::from([
                ("Knife".to_string(), "Mes".to_string()),
                ("Fork".to_string(), "Fork".to_string()),
            ])
        );

        // fr_FR is filled since it is an active language
        let result = st
            ._extract_term_translations_impl(
                &valid_langs(true),
                &active_langs(),
                &html_field,
                &html,
                "en_US",
                None,
                true,
            )
            .unwrap();
        assert_eq!(result.len(), 3); // en_US, fr_FR, nl_NL
        assert_eq!(
            result.get("en_US").unwrap(),
            &IndexMap::from([
                ("Knife".to_string(), "Knife".to_string()),
                ("Fork".to_string(), "Fork".to_string()),
            ])
        );
        assert_eq!(
            result.get("fr_FR").unwrap(),
            &IndexMap::from([
                ("Knife".to_string(), "Knife".to_string()),
                ("Fork".to_string(), "Fork".to_string()),
            ])
        );
        assert_eq!(
            result.get("nl_NL").unwrap(),
            &IndexMap::from([
                ("Knife".to_string(), "Mes".to_string()),
                ("Fork".to_string(), "Fork".to_string()),
            ])
        );
    }

    #[test]
    fn test_extract_term_translations_empty_stored_translations() {
        let html_field = html_field();
        let html = TranslateFunc::html();
        let st = StoredTranslations::new(Object::new());
        let result = st
            ._extract_term_translations_impl(
                &valid_langs(true),
                &active_langs(),
                &html_field,
                &html,
                "en_US",
                None,
                false,
            )
            .unwrap();
        assert!(result.is_empty());
    }
}
