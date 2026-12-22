//! Port of `odoo/orm/models.py` lines 2821-3014 — the field translations of
//! `BaseModel`: `update_field_translations`, `_update_field_translations`,
//! `get_field_translations`, `_get_stored_translations` and `_get_base_lang`
//! (unit: orm-read).
//!
//! The `StoredTranslations` class lives in `odoo/tools/translate.py`
//! (`fields_textual.py` imports it from `odoo.orm.fields_textual`); its port
//! belongs to unit modules-translate and is not available here: the write
//! paths stop at `todo!()` where Python builds or translates a
//! `StoredTranslations`. `check_access` (unit orm-access) and
//! `res.lang.get_installed` (unit base) are reached by name through the
//! method chain, like every model-to-model call.

use std::collections::HashSet;
use std::sync::Arc;

use odoo::prelude::*;

use crate::fields::{FieldArgs, FieldDef, FieldType, TranslateSpec};
use crate::method::{Method, Params, Ret};
use crate::records::Records;

/// The `digest` parameter of `_update_field_translations` (Python:
/// `Callable[[str], str] | None`). A callable cannot travel through `call`
/// (contract §13); the registered form passes none.
pub type DigestFn = Arc<dyn Fn(&str) -> String + Send + Sync>;

impl Records {
    /// `update_field_translations(field_name, translations, source_lang='')`
    /// (models.py:2821): update the translations for a given field; see
    /// [`Records::_update_field_translations`].
    pub async fn update_field_translations(
        &self,
        field_name: &str,
        translations: Object,
        source_lang: &str,
    ) -> OdooResult<bool> {
        self._update_field_translations(field_name, translations, None, source_lang).await
    }

    /// `_update_field_translations(field_name, translations, digest=None,
    /// source_lang='')` (models.py:2833): update the translations for a given
    /// field, with support for handling old terms using an optional digest
    /// function.
    ///
    /// If ``field.translate`` is ``True``, ``translations`` maps a language to
    /// a new value: a ``str`` sets the translation of that language, ``False``
    /// removes it and falls back to the latest en_US value. If
    /// ``field.translate`` is a callable, ``translations`` maps a language to
    /// `{old_source_lang_term: new_term}` (or
    /// `{digest(old_source_lang_term): new_term}` when ``digest`` is given),
    /// where a non-empty ``str`` sets the translation and ``False`` or `''`
    /// removes it.
    pub async fn _update_field_translations(
        &self,
        field_name: &str,
        translations: Object,
        digest: Option<DigestFn>,
        source_lang: &str,
    ) -> OdooResult<bool> {
        self.ensure_one()?;

        // Python: `self.check_access('write')` — by name through the chain
        // (unit orm-access)
        self.call("check_access", &[v!("write")], &Object::new()).await?;
        let field = self.class().get_field(field_name)?.clone();
        self.check_field_access(&field, "write").await?;

        // Python: `valid_langs = set(code for code, _ in
        // self.env['res.lang'].get_installed()) | {'en_US'}`
        let mut valid_langs: HashSet<String> = HashSet::from(["en_US".to_string()]);
        let installed = match self.env().model("res.lang").call("get_installed", &[], &Object::new()).await? {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("res.lang.get_installed() did not return a value")),
        };
        for pair in installed.as_slice().unwrap_or_default() {
            if let Some(code) = pair.as_slice().and_then(|items| items.first()).and_then(Value::as_str) {
                valid_langs.insert(code.to_string());
            }
        }
        let source_lang = if source_lang.is_empty() { "en_US" } else { source_lang };
        let mut missing_langs: Vec<String> = {
            let mut mentioned: Vec<String> = translations.keys().cloned().collect();
            mentioned.push(source_lang.to_string());
            mentioned
        };
        missing_langs.retain(|lang| !valid_langs.contains(lang));
        missing_langs.sort();
        if !missing_langs.is_empty() {
            return Err(OdooError::user(format!(
                "The following languages are not activated: {}",
                missing_langs.join(", "),
            )));
        }

        if !field.is_translated() {
            return Ok(false); // or raise error
        }

        if field.store != Some(true) && field.related.is_none() && field.compute.is_some() {
            // a non-related non-stored computed field cannot be translated,
            // even if it has inverse function
            return Ok(false);
        }

        // Strictly speaking, a translated related/computed field cannot be
        // stored because the compute function only support one language
        // `not field.store` is a redundant logic. But some developers store
        // translated related fields. In these cases, only all translations of
        // the first stored translation field will be updated. For other
        // stored related translated field, the translation for the flush
        // language will be updated
        if field.related.is_some() && field.store != Some(true) {
            // Python: `related_path, field_name = field.related.rsplit(".", 1)`
            let related = field.related.clone().unwrap_or_default();
            let (related_path, field_name) = related.rsplit_once('.').unwrap_or(("", &related));
            let records = self.mapped_recs(related_path).await?;
            // Box::pin cuts the async cycle: the delegation recurses
            return Box::pin(records._update_field_translations(field_name, translations, digest, "")).await;
        }

        if translate_is_true(&field) {
            // falsy values (except emtpy str) are used to void the
            // corresponding translation
            if translations.values().any(|translation| translation.is_truthy() && translation.as_str().is_none()) {
                return Err(OdooError::user(
                    "Translations for model translated fields only accept falsy values and str",
                ));
            }
            let mut translations = translations;
            let value_en = translations.get("en_US").cloned().unwrap_or(Value::Bool(true));
            if !value_en.is_truthy() && !value_en.py_eq(&v!("")) {
                // Python: `translations.pop('en_US')` — keeps the order of the
                // other keys
                translations.shift_remove("en_US");
            }
            if translations.is_empty() {
                return Ok(false);
            }

            let drop_langs: Vec<String> = translations
                .iter()
                .filter(|(_, value)| value.as_str().is_none())
                .map(|(lang, _)| lang.clone())
                .collect();
            let mut remaining = Object::new();
            for (lang, value) in &translations {
                if !drop_langs.iter().any(|dropped| dropped == lang) {
                    remaining.insert(lang.clone(), value.clone());
                }
            }
            if !drop_langs.is_empty() {
                let stored_translations = self._get_stored_translations(field_name).await?;
                if field.ty == FieldType::Html {
                    // Python: `translations = {lang:
                    // field._validated_cache_value(value, self.env) ...}`
                    let mut validated = Object::new();
                    for (lang, value) in &remaining {
                        let value = value.as_str().unwrap_or_default().to_string();
                        validated.insert(
                            lang.clone(),
                            crate::fields_textual::html_validated_cache_value(&field, value, self).await?,
                        );
                    }
                    remaining = validated;
                }
                if let Some(stored_translations) = stored_translations {
                    // Python: `write_value = StoredTranslations({**{lang: value
                    // for lang, value in stored_translations.items() if lang
                    // not in drop_langs}, **translations})`
                    let mut merged = Object::new();
                    for (lang, value) in &stored_translations {
                        if !drop_langs.iter().any(|dropped| dropped == lang) {
                            merged.insert(lang.clone(), value.clone());
                        }
                    }
                    for (lang, value) in remaining {
                        merged.insert(lang, value);
                    }
                    let _ = merged;
                    todo!("TODO(port): models.py:2934 uses StoredTranslations (odoo-modules translate.rs, unit modules-translate)");
                }
                if remaining.is_empty() {
                    return Ok(false);
                }
                // Python: `write_value = StoredTranslations({'en_US':
                // translations.get(self.env.lang or 'en_US', next(iter(
                // translations.values()))), **translations})`
                let mut merged = Object::new();
                let lang = self.env().lang().await?.unwrap_or_else(|| "en_US".to_string());
                let first = remaining.get(&lang).cloned().or_else(|| {
                    remaining.values().next().cloned()
                }).unwrap_or(Value::Bool(false));
                merged.insert("en_US".to_string(), first);
                for (lang, value) in remaining {
                    merged.insert(lang, value);
                }
                let _ = merged;
                todo!("TODO(port): models.py:2929 uses StoredTranslations (odoo-modules translate.rs, unit modules-translate)");
            }
            // Python: `self[field_name] = write_value` — the whole assignment
            // machinery of `Field.__set__` (fields.py:1994)
            self.set(field_name, Value::Object(remaining)).await?;
            return Ok(true);
        }
        // field.translate is a callable
        let stored_translations = self._get_stored_translations(field_name).await?;
        let has_translations = stored_translations.as_ref().is_some_and(|stored| !stored.is_empty());
        if !has_translations {
            return Ok(false);
        }
        // Python: `write_value = stored_translations.translated(self.env,
        // field, source_lang, translations, digest=digest,
        // delay_translations=bool(self.env.context.get('delay_translations')))`
        let _ = (stored_translations, digest, source_lang);
        todo!("TODO(port): models.py:2946 uses StoredTranslations.translated (odoo-modules translate.rs, unit modules-translate)");
    }

    /// `get_field_translations(field_name, langs=None)` (models.py:2953): get
    /// model/model_term translations for records. Returns the translations —
    /// a list of dicts like `{"lang": lang, "source": source_term, "value":
    /// value_term}` — and the context `{"translation_type": "text"/"char",
    /// "translation_show_source": True/False}`.
    pub async fn get_field_translations(&self, field_name: &str, langs: Option<&[String]>) -> OdooResult<(Vec<Value>, Object)> {
        self.ensure_one()?;
        let field = self.class().get_field(field_name)?.clone();
        // We don't forbid reading inactive/non-existing languages
        let langs: Vec<String> = match langs {
            Some(langs) if !langs.is_empty() => langs.to_vec(),
            _ => {
                let installed = match self.env().model("res.lang").call("get_installed", &[], &Object::new()).await? {
                    Ret::Value(value) => value,
                    _ => return Err(OdooError::internal("res.lang.get_installed() did not return a value")),
                };
                installed
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|pair| {
                        pair.as_slice()
                            .and_then(|items| items.first())
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    .collect()
            }
        };
        let self_lang = self.with_context(vals! {"check_translations": true, "prefetch_langs": true});
        let val_en = self_lang.with_context(vals! {"lang": "en_US"}).get(field_name).await?;

        let mut translations: Vec<Value> = Vec::new();
        if !field.is_translated() {
            // translations = []
        } else if translate_is_true(&field) {
            // Python keys a set; the port keeps the order of the langs given
            // (see the status file)
            for lang in &langs {
                let value = self_lang.with_context(vals! {"lang": Value::from(lang.as_str())}).get(field_name).await?;
                let mut row = Object::new();
                row.insert("lang".to_string(), Value::from(lang.as_str()));
                row.insert("source".to_string(), val_en.clone());
                row.insert("value".to_string(), value);
                translations.push(Value::Object(row));
            }
        } else {
            // Python: `translation_dictionary =
            // StoredTranslations._get_translation_dictionary(field, val_en,
            // {lang: self_lang.with_context(lang=lang)[field_name] for lang in
            // langs})`
            todo!("TODO(port): models.py:2978 uses StoredTranslations._get_translation_dictionary (unit modules-translate)");
        }
        let mut context = Object::new();
        context.insert(
            "translation_type".to_string(),
            Value::from(match field.ty {
                FieldType::Text | FieldType::Html => "text",
                _ => "char",
            }),
        );
        context.insert("translation_show_source".to_string(), Value::from(translate_is_callable(&field)));
        Ok((translations, context))
    }

    /// `_get_stored_translations(field_name)` (models.py:2993): return the
    /// cached StoredTranslations for ``field_name``, or ``None`` if the
    /// column is NULL. For non-stored related fields, follows the related
    /// path to the first stored translated field.
    pub async fn _get_stored_translations(&self, field_name: &str) -> OdooResult<Option<Object>> {
        self.ensure_one()?;
        let mut field = self.class().get_field(field_name)?.clone();
        let mut record = self.clone();
        while field.related.is_some() && field.store != Some(true) {
            // Python: `record = record.mapped(field.related.rsplit('.', 1)[0])[:1]`
            let related = field.related.clone().unwrap_or_default();
            let path = related.rsplit_once('.').map(|(prefix, _)| prefix).unwrap_or(&related);
            record = record.mapped_recs(path).await?.slice(0, Some(1));
            if record.is_empty() {
                return Ok(None);
            }
            // Python: `field = field.related_field`
            field = crate::models_defaults::related_base_field(&field, self.env().registry())?;
        }
        if field.store != Some(true) {
            return Ok(None);
        }
        // Python: `field._get_stored_translations(record)`
        crate::fields_textual::base_string_get_stored_translations(&field, &record).await
    }

    /// `_get_base_lang()` (models.py:3011): return the base language of the
    /// record.
    pub fn _get_base_lang(&self) -> OdooResult<&'static str> {
        self.ensure_one()?;
        Ok("en_US")
    }
}

/// The `translate` parameter of a string field, when it has one.
fn translate_spec_of(field: &FieldDef) -> Option<&TranslateSpec> {
    match &field.args {
        FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => translate.as_ref(),
        _ => None,
    }
}

/// Python `field.translate is True`.
fn translate_is_true(field: &FieldDef) -> bool {
    matches!(translate_spec_of(field), Some(TranslateSpec::Bool(true)))
}

/// Python `callable(field.translate)`.
fn translate_is_callable(field: &FieldDef) -> bool {
    matches!(translate_spec_of(field), Some(TranslateSpec::Callable(_)))
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `update_field_translations(field_name, translations, source_lang='')`
    /// (models.py:2821). Deviation: the ``digest`` callable cannot travel
    /// through `call` (contract §13); use the inherent method for it.
    pub async fn update_field_translations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let translations: Object = p.get("translations", Object::new())?;
        let source_lang: String = p.get("source_lang", String::new())?;
        p.done()?;
        let updated = recs.update_field_translations(&field_name, translations, &source_lang).await?;
        Ok(Ret::Value(Value::from(updated)))
    }

    /// `_update_field_translations(field_name, translations, digest=None,
    /// source_lang='')` (models.py:2833); no ``digest`` through `call`.
    #[allow(non_snake_case)]
    pub async fn _update_field_translations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let translations: Object = p.get("translations", Object::new())?;
        let source_lang: String = p.get("source_lang", String::new())?;
        p.done()?;
        let updated = recs._update_field_translations(&field_name, translations, None, &source_lang).await?;
        Ok(Ret::Value(Value::from(updated)))
    }

    /// `get_field_translations(field_name, langs=None)` (models.py:2953):
    /// the `(translations, context)` pair.
    pub async fn get_field_translations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let langs: Option<Vec<String>> = p.opt("langs")?;
        p.done()?;
        let (translations, context) = recs.get_field_translations(&field_name, langs.as_deref()).await?;
        Ok(Ret::Value(Value::Tuple(vec![Value::from_vec(translations), Value::Object(context)])))
    }

    /// `_get_stored_translations(field_name)` (models.py:2993).
    #[allow(non_snake_case)]
    pub async fn _get_stored_translations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        p.done()?;
        let stored = recs._get_stored_translations(&field_name).await?;
        Ok(Ret::Value(stored.map(Value::Object).unwrap_or(Value::Bool(false))))
    }

    /// `_get_base_lang()` (models.py:3011).
    #[allow(non_snake_case)]
    pub async fn _get_base_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::from(recs._get_base_lang()?)))
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("update_field_translations", update_field_translations),
        Method::new("_update_field_translations", _update_field_translations),
        Method::new("get_field_translations", get_field_translations),
        Method::new("_get_stored_translations", _get_stored_translations),
        Method::new("_get_base_lang", _get_base_lang),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::identifiers::Id;
    use crate::method::MethodCtx;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the base method chains on a class, plus the given extras —
    /// most-derived first, like the registry composition (the extras stand
    /// for the overrides this fixture provides).
    fn install_base_methods_with(mut class: ModelClass, extras: &[(&'static str, crate::method::MethodFn)]) -> ModelClass {
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for (name, func) in extras {
            chains.entry(name.to_string()).or_default().push(Method::new(name, *func));
        }
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    /// A registry with `res.partner(name(translate=True, stored), title
    /// (translate=True, related to name, non-stored), computed_translated
    /// (translate=True, computed, non-stored), plain(no translate))`,
    /// `res.lang(get_installed, _lang_get)` and the `check_access` stand-in
    /// of unit orm-access.
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("test_db_translations", Vec::new());

        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert(
            "name".into(),
            defined("res.partner", FieldDef::char("name").translate(true).store(true)),
        );
        let title = defined(
            "res.partner",
            FieldDef::char("title").translate(true).related("name"),
        );
        class.fields.insert("title".into(), title);
        class.fields.insert(
            "computed_translated".into(),
            defined(
                "res.partner",
                FieldDef::char("computed_translated").translate(true).compute("_compute_translated"),
            ),
        );
        class.fields.insert("plain".into(), defined("res.partner", FieldDef::char("plain").store(false)));
        let class = Arc::new(install_base_methods_with(class, &[
            ("_compute_translated", dummy),
            ("check_access", check_access_ok),
        ]));
        registry.set_model("res.partner", Arc::clone(&class));

        // res.lang: the installed languages
        let mut langs = ModelClass::new("res.lang", ModelMeta::new("res.lang"));
        langs.fields.insert("id".into(), defined("res.lang", FieldDef::id()));
        langs.fields.insert("code".into(), defined("res.lang", FieldDef::char("code")));
        registry.set_model("res.lang", Arc::new(install_base_methods_with(langs, &[
            ("get_installed", get_installed),
            ("_lang_get", lang_get_ok),
        ])));

        let env = Environment::detached(Arc::new(registry));
        (env, class)
    }

    crate::method! {
        async fn dummy(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::None)
        }

        /// The `check_access` of unit orm-access, standing in for the tests.
        async fn check_access_ok(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::None)
        }

        async fn get_installed(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!([v!(["en_US", "English (US)"]), v!(["fr_FR", "French / Français"])])))
        }

        async fn lang_get_ok(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::Bool(true)))
        }
    }

    /// Cache the whole translation dict of `name` on the record, like a
    /// `prefetch_langs` fetch would (`_insert_cache`, fields_textual.py:266).
    async fn cache_translations(record: &Records, translations: Object) {
        let field = record.class().get_field("name").unwrap().clone();
        record.env().cache().set(record, &field, Value::Object(translations), false).await.unwrap();
    }

    #[tokio::test]
    async fn test_get_base_lang() {
        let (env, class) = test_env();
        let record = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        assert_eq!(record._get_base_lang().unwrap(), "en_US");
        // the registered form
        let ret = record.call("_get_base_lang", &[], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::Value(ref value) if value.as_str() == Some("en_US")));
        // a singleton is required
        let multi = Records::new(env, class, vec![Id::Db(1), Id::Db(2)]);
        assert!(multi._get_base_lang().is_err());
    }

    #[tokio::test]
    async fn test_update_field_translations_checks() {
        let (env, class) = test_env();
        let record = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        // a non-translated field: no update
        let updated = record.update_field_translations("plain", vals! {"en_US": "X"}, "").await.unwrap();
        assert!(!updated);
        // a non-stored non-related computed translated field: no update
        let updated = record
            .update_field_translations("computed_translated", vals! {"en_US": "X"}, "")
            .await
            .unwrap();
        assert!(!updated);
        // an unknown language: a UserError listing it
        let err = record
            .update_field_translations("name", vals! {"de_DE": "X", "fr_FR": "Y"}, "")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("The following languages are not activated"), "{err}");
        assert!(err.to_string().contains("de_DE"), "{err}");
        // a falsy non-str value: a UserError
        let err = record
            .update_field_translations("name", vals! {"fr_FR": 42}, "")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("only accept falsy values and str"), "{err}");
        // ensure_one is required
        let multi = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        assert!(multi.update_field_translations("plain", Object::new(), "").await.is_err());
    }

    /// Removing a language rewrites the whole StoredTranslations; the path
    /// first reads the stored translations (`_get_stored_translations`), whose
    /// field helper is a `todo!()` of fields_textual.rs, which panics.
    #[tokio::test]
    #[should_panic(expected = "needs prefetch_langs fetch + StoredTranslations")]
    async fn test_update_field_translations_drop_langs_needs_stored_translations() {
        let (env, class) = test_env();
        let record = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        cache_translations(&record, vals! {"en_US": "Hello", "fr_FR": "Bonjour"}).await;
        record.update_field_translations("name", vals! {"fr_FR": false}, "").await.unwrap();
    }

    /// The no-drop path assigns through `Field.__set__`, which writes real
    /// records through `write` (unit orm-write, landed): the write reaches
    /// the database and fails on the connection-less cursor.
    #[tokio::test]
    #[should_panic(expected = "Cursor already closed")]
    async fn test_update_field_translations_write_needs_write() {
        let (env, class) = test_env();
        let record = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        record.update_field_translations("name", vals! {"en_US": "Hello", "fr_FR": "Bonjour"}, "").await.unwrap();
    }

    /// `title` is a non-stored related translated field: the update is
    /// delegated to the mapped path, i.e. `name` — whose assignment goes
    /// through the write machinery (unit orm-write, landed) and fails on the
    /// connection-less cursor.
    #[tokio::test]
    #[should_panic(expected = "Cursor already closed")]
    async fn test_update_field_translations_related_redirects() {
        let (env, class) = test_env();
        let record = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        record.update_field_translations("title", vals! {"en_US": "Hello"}, "").await.unwrap();
    }

    #[tokio::test]
    async fn test_get_field_translations_non_translated() {
        let (env, class) = test_env();
        let record = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        // the value of the non-translated field, as the fetch machinery would
        // have put it in cache
        let plain = record.class().get_field("plain").unwrap().clone();
        record.env().cache().set(&record, &plain, v!("Some text"), false).await.unwrap();
        let (translations, context) = record.get_field_translations("plain", None).await.unwrap();
        assert!(translations.is_empty());
        assert_eq!(context.get("translation_type").and_then(Value::as_str), Some("char"));
        assert_eq!(context.get("translation_show_source").map(Value::is_truthy), Some(false));
        // a text field would report the text type; the html of the char is
        // the same context shape through the registered form
        let ret = record.call("get_field_translations", &[v!("plain")], &Object::new()).await.unwrap();
        let Ret::Value(Value::Tuple(pair)) = ret else { panic!("expected a pair") };
        assert!(pair[0].as_slice().unwrap().is_empty());
        let context = pair[1].as_object().unwrap();
        assert_eq!(context.get("translation_type").and_then(Value::as_str), Some("char"));
    }

    #[tokio::test]
    async fn test_get_field_translations_translate_true() {
        let (env, class) = test_env();
        let record = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        cache_translations(&record, vals! {"en_US": "Hello", "fr_FR": "Bonjour"}).await;
        let (translations, context) = record
            .get_field_translations("name", Some(&["fr_FR".to_string(), "en_US".to_string()]))
            .await
            .unwrap();
        // one row per requested language, `source` being the en_US value
        assert_eq!(translations.len(), 2);
        assert_eq!(translations[0].get("lang").and_then(Value::as_str), Some("fr_FR"));
        assert_eq!(translations[0].get("source").and_then(Value::as_str), Some("Hello"));
        assert_eq!(translations[0].get("value").and_then(Value::as_str), Some("Bonjour"));
        assert_eq!(translations[1].get("lang").and_then(Value::as_str), Some("en_US"));
        assert_eq!(translations[1].get("value").and_then(Value::as_str), Some("Hello"));
        // translate=True is not callable: no source shown
        assert_eq!(context.get("translation_show_source").map(Value::is_truthy), Some(false));
        // the registered form, with the default langs from res.lang
        let ret = record.call("get_field_translations", &[v!("name")], &Object::new()).await.unwrap();
        let Ret::Value(Value::Tuple(pair)) = ret else { panic!("expected a pair") };
        assert_eq!(pair[0].as_slice().unwrap().len(), 2);
    }

    /// The callable-translate branch of `get_field_translations` needs the
    /// translation machinery of `odoo.tools.translate`: reading the en_US
    /// value of a callable-translated field already stops at the
    /// `convert_to_record` todo of fields_textual.rs, which panics.
    #[tokio::test]
    #[should_panic(expected = "needs ParsedTranslation + edit_translations")]
    async fn test_get_field_translations_callable_needs_stored_translations() {
        let (env, class) = test_env();
        // a callable translate, spelled the way `translate=callable` arrives
        // in the port (a `TranslateSpec::Callable`)
        let mut field = crate::fields::FieldDef::char("termed");
        field.args = crate::fields::FieldArgs::Char {
            translate: Some(crate::fields::TranslateSpec::Callable(Arc::new(
                |_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx| {
                    Box::pin(async { Ok(Ret::None) })
                },
            ))),
            trim: None,
            size: None,
        };
        field.setup_attrs("res.partner", "termed");
        let mut class = (*class).clone();
        class.fields.insert("termed".into(), field);
        let class = Arc::new(install_base_methods_with(class, &[]));
        let record = Records::new(env, class, vec![Id::Db(1)]);
        // the value of the field, as the fetch machinery would have cached it
        let termed = record.class().get_field("termed").unwrap().clone();
        record.env().cache().set(&record, &termed, v!("Some <p>terms</p>"), false).await.unwrap();
        record.get_field_translations("termed", None).await.unwrap();
    }

    /// `_get_stored_translations` ends in the field helper of
    /// fields_textual.rs — itself a `todo!()` for the units porting the
    /// per-language fetch (fields_textual.py:217).
    #[tokio::test]
    #[should_panic(expected = "needs prefetch_langs fetch + StoredTranslations")]
    async fn test_get_stored_translations_needs_field_helper() {
        let (env, class) = test_env();
        let record = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        record._get_stored_translations("name").await.unwrap();
    }

    #[tokio::test]
    async fn test_get_stored_translations_non_stored() {
        let (env, class) = test_env();
        let record = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        // a translated related non-stored field follows the related path to
        // the first stored translated field — here `name`, whose helper is
        // the same todo; a plain non-stored non-related field returns None
        let stored = record._get_stored_translations("plain").await.unwrap();
        assert_eq!(stored, None);
    }
}
