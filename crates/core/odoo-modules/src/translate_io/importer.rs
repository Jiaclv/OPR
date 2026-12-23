//! Port of the import side of `odoo/tools/translate.py` (unit:
//! modules-translate-io): `DeepDefaultDict` (translate.py:2133) and
//! `TranslationImporter` (translate.py:2137).
//!
//! Python `DeepDefaultDict()` is an infinitely nested `defaultdict`; the port
//! unfolds it into the explicit nested `IndexMap`s on
//! [`TranslationImporter`] (the importer only ever indexes the four levels
//! written by `_load`, so the entries are created with
//! `entry(...).or_default()` as they are written â€” same shape, explicit).

use std::collections::HashSet;
use std::io::Read as _;

use indexmap::IndexMap;

use odoo::prelude::*;
use odoo::sql_db::{Cursor, IN_MAX};
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldArgs, TranslateSpec};
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_tools::misc::split_every;
use odoo_tools::misc;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

use super::{
    get_base_langs, translation_file_reader, TranslationFileReader, TranslationSource,
};

/// `{model_name: {field_name: {xmlid: {lang: value}}}}` â€” the `model`
/// translations collected by [`TranslationImporter::_load`] (the Python
/// `self.model_translations` `DeepDefaultDict`).
pub type ModelTranslations = IndexMap<String, IndexMap<String, IndexMap<String, IndexMap<String, String>>>>;

/// `{model_name: {field_name: {xmlid: {src: {lang: value}}}}}` â€” the
/// `model_terms` translations (the Python `self.model_terms_translations`
/// `DeepDefaultDict`).
pub type ModelTermsTranslations =
    IndexMap<String, IndexMap<String, IndexMap<String, IndexMap<String, IndexMap<String, String>>>>>;

/// `TranslationImporter` (translate.py:2137): helper object for importing
/// translation files to a database. This class provides a convenient API to
/// load the translations from many files and import them all at once, which
/// helps speeding up the whole import.
pub struct TranslationImporter {
    /// `self.cr`.
    pub cr: Cursor,
    /// `self.verbose`.
    pub verbose: bool,
    /// `self.env`.
    pub(crate) env: Environment,
    /// `self.model_translations`.
    pub model_translations: ModelTranslations,
    /// `self.model_terms_translations`.
    pub model_terms_translations: ModelTermsTranslations,
    /// `self.imported_langs`.
    pub imported_langs: HashSet<String>,
}

impl TranslationImporter {
    /// `TranslationImporter(cr, verbose=True)`: `api.Environment(cr,
    /// SUPERUSER_ID, {})` resolves the registry through the cursor's database.
    pub fn new(cr: Cursor, verbose: bool) -> OdooResult<TranslationImporter> {
        let registry = Registry::get_or_new(cr.dbname())?;
        let env = Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), true, registry)?;
        Ok(TranslationImporter {
            cr,
            verbose,
            env,
            model_translations: IndexMap::new(),
            model_terms_translations: IndexMap::new(),
            imported_langs: HashSet::new(),
        })
    }

    /// The constructor with an explicit registry (the unit tests inject one
    /// while `Registry::get_or_new` still belongs to unit orm-registry).
    #[cfg(test)]
    pub(crate) fn with_registry(
        cr: Cursor,
        verbose: bool,
        registry: std::sync::Arc<Registry>,
    ) -> OdooResult<TranslationImporter> {
        use odoo_orm::utils::SUPERUSER_ID as _SU;
        let env = Environment::new(cr.clone(), _SU, Object::new(), true, registry)?;
        Ok(TranslationImporter {
            cr,
            verbose,
            env,
            model_translations: IndexMap::new(),
            model_terms_translations: IndexMap::new(),
            imported_langs: HashSet::new(),
        })
    }

    /// `load_file(self, filepath, lang, xmlids=None, module=None)`: load
    /// translations from the given file path.
    ///
    /// :param filepath: file path to open
    /// :param lang: language code of the translations contained in the file;
    ///              the language must be present and activated in the database
    /// :param xmlids: if given, only translations for records with xmlid in
    ///                xmlids will be loaded
    /// :param module: if given, the file will be interpreted as a data file
    ///                containing translations
    #[allow(unreachable_code, unused_variables)] // res.lang._lang_get is a base addon model method
    pub async fn load_file(
        &mut self,
        filepath: &str,
        lang: &str,
        xmlids: Option<&HashSet<String>>,
        module: Option<&str>,
    ) -> OdooResult<()> {
        let file = misc::file_open(filepath, "rb", &[], &[]);
        // with suppress(FileNotFoundError)
        let Ok(mut file) = file else { return Ok(()) };
        if self.verbose {
            log::info!("loading base translation file {filepath} for language {lang}");
        }
        let fileformat = std::path::Path::new(filepath)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default()
            .to_lowercase();
        let mut content = Vec::new();
        file.read_to_end(&mut content)?;
        self.load(TranslationSource::named(filepath, content), &fileformat, lang, xmlids, module)
            .await
    }

    /// `load(self, fileobj, fileformat, lang, xmlids=None, module=None)`:
    /// load translations from the given file object.
    ///
    /// :param fileobj: buffer open to a translation file (the buffered
    ///                 content in the port)
    /// :param fileformat: format of the `fileobj` file, one of 'po', 'csv',
    ///                    or 'xml'
    /// :param lang: language code of the translations contained in `fileobj`;
    ///              the language must be present and activated in the database
    /// :param xmlids: if given, only translations for records with xmlid in
    ///                xmlids will be loaded
    /// :param module: if given, the file will be interpreted as a data file
    ///                containing translations
    pub async fn load(
        &mut self,
        fileobj: TranslationSource<'_>,
        fileformat: &str,
        lang: &str,
        xmlids: Option<&HashSet<String>>,
        module: Option<&str>,
    ) -> OdooResult<()> {
        if self.verbose {
            log::info!("loading translation file for language {lang}");
        }
        // if not self.env['res.lang']._lang_get(lang): — the model method
        // resolves once the base addon registers it (called by name, like
        // every model-to-model call)
        let found = match self
            .env
            .model("res.lang")
            .call("_lang_get", &[Value::from(lang)], &Object::new())
            .await?
        {
            odoo_orm::method::Ret::Value(value) => value.is_truthy(),
            odoo_orm::method::Ret::Records(recs) => !recs.is_empty(),
            odoo_orm::method::Ret::None => false,
        };
        if !found {
            log::error!("Couldn't read translation for lang '{lang}', language not found");
            return Ok(());
        }
        // try: ... except IOError: — the readers raise OdooError on
        // malformed content; the Python handler logs and gives up
        match translation_file_reader(fileobj, fileformat, module) {
            Ok(reader) => self.load_rows(reader, lang, xmlids),
            Err(err) => {
                // iso_lang = get_iso_codes(lang)
                let iso_lang = crate::translate::get_iso_codes(lang);
                let filename = format!("[lang: {}][format: {}]", if iso_lang.is_empty() { "new" } else { &iso_lang }, fileformat);
                log::error!("couldn't read translation file {filename}: {err}");
                Ok(())
            }
        }
    }

    /// `_load(self, reader, lang, xmlids=None)`.
    pub(crate) fn load_rows(
        &mut self,
        reader: TranslationFileReader,
        lang: &str,
        xmlids: Option<&HashSet<String>>,
    ) -> OdooResult<()> {
        let valid_langs = get_base_langs(lang);
        for row in reader {
            let row = row?;
            // ignore empty translations
            if row.get("value").map_or(true, str::is_empty) || row.get("src").map_or(true, str::is_empty) {
                continue;
            }
            // ignore code translations
            if row.get("type") == Some("code") {
                continue;
            }
            if !valid_langs.iter().any(|valid| valid == row.get("lang").unwrap_or(lang)) {
                continue;
            }
            let Some(model_name) = row.imd_model.clone() else {
                continue;
            };
            let Some(module_name) = row.module.clone() else {
                // Python `row['module']` raises KeyError
                return Err(OdooError::internal("KeyError: 'module'"));
            };
            if !self.env.contains_model(&model_name) {
                continue;
            }
            // field_name = row['name'].split(',')[1]
            let Some(name) = row.name.clone() else {
                return Err(OdooError::internal("KeyError: 'name'"));
            };
            let mut name_parts = name.splitn(2, ',');
            let _model_part = name_parts.next();
            let Some(field_name) = name_parts.next() else {
                // Python raises IndexError on a name without ','
                return Err(OdooError::internal(format!("IndexError: {name:?} has no ','")));
            };
            let Some(field) = std::sync::Arc::clone(self.env.model(&model_name).class())
                .field(field_name)
                .cloned()
            else {
                continue;
            };
            if !field.is_translated() || field.store != Some(true) {
                continue;
            }
            let Some(imd_name) = row.imd_name.clone() else {
                return Err(OdooError::internal("KeyError: 'imd_name'"));
            };
            let xmlid = format!("{module_name}.{imd_name}");
            if let Some(xmlids) = xmlids {
                if !xmlids.contains(&xmlid) {
                    continue;
                }
            }
            if row.get("type") == Some("model") && translate_is_true(&field) {
                self.model_translations
                    .entry(model_name)
                    .or_default()
                    .entry(field_name.to_string())
                    .or_default()
                    .entry(xmlid)
                    .or_default()
                    .insert(lang.to_string(), row.value.clone().unwrap_or_default());
                self.imported_langs.insert(lang.to_string());
            } else if row.get("type") == Some("model_terms") && translate_is_callable(&field) {
                self.model_terms_translations
                    .entry(model_name)
                    .or_default()
                    .entry(field_name.to_string())
                    .or_default()
                    .entry(xmlid)
                    .or_default()
                    .entry(row.src.clone().unwrap_or_default())
                    .or_default()
                    .insert(lang.to_string(), row.value.clone().unwrap_or_default());
                self.imported_langs.insert(lang.to_string());
            }
        }
        Ok(())
    }

    /// `save(self, overwrite=False, force_overwrite=False)`: save translations
    /// to the database.
    ///
    /// For a record with 'noupdate' in `ir_model_data`, its existing
    /// translations will be overwritten if
    /// `force_overwrite or (not noupdate and overwrite)`.
    ///
    /// An existing translation means:
    /// * model translation: the `jsonb` value in database has the language
    ///   code as key;
    /// * model terms translation: the term value in the language is different
    ///   from the term value in `en_US`.
    pub async fn save(&mut self, overwrite: bool, force_overwrite: bool) -> OdooResult<()> {
        if self.model_translations.is_empty() && self.model_terms_translations.is_empty() {
            return Ok(());
        }

        let env = self.env.clone();
        env.flush_all().await?;

        for (model_name, model_dictionary) in &self.model_terms_translations {
            let model = env.model(model_name);
            let model_table = model.class().table();
            let fields = model.class();
            // field_name, {xmlid: {src: {lang: value}}}
            for (field_name, field_dictionary) in model_dictionary {
                // Python `field = fields.get(field_name)`; a missing field
                // fails inside `StoredTranslations.translated` below, like the
                // AttributeError of Python on `field.translate`
                let field = fields.field(field_name);
                for sub_xmlids in split_every(
                    IN_MAX,
                    field_dictionary.keys().cloned().collect::<Vec<String>>(),
                ) {
                    // [module_name, imd_name, module_name, imd_name, ...]
                    let params: Vec<(String, String)> = sub_xmlids
                        .iter()
                        .map(|xmlid| match xmlid.split_once('.') {
                            Some((module, name)) => (module.to_string(), name.to_string()),
                            None => (String::new(), xmlid.clone()),
                        })
                        .collect();
                    let or_clauses: Vec<SQL> = params
                        .iter()
                        .map(|param| {
                            SQL::format("(imd.module = %s AND imd.name = %s)", [
                                SqlArg::Value(Value::from(param.0.as_str())),
                                SqlArg::Value(Value::from(param.1.as_str())),
                            ])
                        })
                        .collect::<OdooResult<Vec<_>>>()?;
                    let or_sql = SQL::new(" OR ")?.join(or_clauses.into_iter().map(SqlArg::Sql))?;
                    let select_sql = SQL::format(
                        r#"
                        SELECT m.id, imd.module || '.' || imd.name, m.%s, imd.noupdate
                        FROM %s m, "ir_model_data" imd
                        WHERE m.id = imd.res_id
                        AND (%s)
                    "#,
                        [
                            SqlArg::Sql(SQL::identifier(field_name)?),
                            SqlArg::Sql(SQL::identifier(&model_table)?),
                            SqlArg::Sql(or_sql),
                        ],
                    )?;
                    let rows = env.execute_query(&select_sql).await?;

                    // [id, translations, id, translations, ...]
                    let mut params: Vec<(Value, Value)> = Vec::new();
                    for row in rows {
                        let mut row = row.into_iter();
                        let id_ = row.next().and_then(|v| v.to_i64());
                        let xmlid = row.next().and_then(|v| v.as_str().map(str::to_string));
                        let values = row.next();
                        let imd_noupdate = row.next().and_then(|v| v.as_bool());
                        let (Some(id_), Some(xmlid), Some(values), Some(imd_noupdate)) =
                            (id_, xmlid, values, imd_noupdate)
                        else {
                            return Err(OdooError::internal("bad row in the importer select"));
                        };
                        if values.is_null() || !values.is_truthy() {
                            continue;
                        }
                        // _value_en = values.get('_en_US', values['en_US'])
                        let value_en = values
                            .get("_en_US")
                            .or_else(|| values.get("en_US"))
                            .cloned()
                            .unwrap_or(Value::Null);
                        if !value_en.is_truthy() {
                            continue;
                        }

                        // {src: {lang: term_lang}}
                        let Some(record_dictionary) = field_dictionary.get(&xmlid) else {
                            continue;
                        };
                        // {lang: {src: term_lang}}
                        let mut term_updates: IndexMap<String, IndexMap<String, String>> =
                            IndexMap::new();
                        for (term_en, translations) in record_dictionary {
                            for (lang, value) in translations {
                                term_updates
                                    .entry(lang.clone())
                                    .or_default()
                                    .insert(term_en.clone(), value.clone());
                            }
                        }
                        let do_overwrite = force_overwrite || (!imd_noupdate && overwrite);
                        // updated_values = dict(StoredTranslations(values).translated(
                        //     env, field, env.lang or 'en_US', term_updates,
                        //     overwrite=do_overwrite,
                        // ))
                        let Some(field) = field else {
                            // Python: `field.translate` on None raises
                            // AttributeError inside `.translated(...)`
                            return Err(OdooError::internal(format!(
                                "AttributeError: model {model_name:?} has no field {field_name:?}"
                            )));
                        };
                        let translate = super::field_translate_func(field);
                        let stored = crate::translate::stored::StoredTranslations::new(
                            values.as_object().cloned().ok_or_else(|| {
                                OdooError::internal("bad jsonb value in the importer select")
                            })?,
                        );
                        let source_lang = match env.lang().await? {
                            Some(lang) => lang,
                            None => "en_US".to_string(),
                        };
                        let updated = stored
                            .translated(
                                &env,
                                field,
                                &translate,
                                &source_lang,
                                &term_updates,
                                None,
                                do_overwrite,
                                false,
                            )
                            .await?;
                        // dict(...) of the returned StoredTranslations
                        let updated_values: IndexMap<String, String> = match updated {
                            Some(translations) => translations
                                .iter()
                                .filter_map(|(lang, value)| {
                                    value.as_str().map(|value| (lang.clone(), value.to_string()))
                                })
                                .collect(),
                            None => IndexMap::new(),
                        };
                        let mut changed_values: IndexMap<String, Value> = IndexMap::new();
                        for lang in term_updates.keys() {
                            let new_val = updated_values.get(lang);
                            if let Some(new_val) = new_val {
                                if values.get(lang).and_then(Value::as_str) != Some(new_val.as_str()) {
                                    changed_values.insert(lang.clone(), Value::from(new_val.as_str()));
                                }
                            }
                            if values.get(&format!("_{lang}")).is_some() {
                                changed_values.insert(format!("_{lang}"), Value::Null);
                            }
                        }
                        if !changed_values.is_empty() {
                            params.push((Value::Int(id_), Value::from(changed_values)));
                        }
                    }
                    if !params.is_empty() {
                        let value_rows: Vec<SQL> = params
                            .iter()
                            .map(|param| {
                                SQL::format("(%s, %s::jsonb)", [
                                    SqlArg::Value(param.0.clone()),
                                    SqlArg::Value(param.1.clone()),
                                ])
                            })
                            .collect::<OdooResult<Vec<_>>>()?;
                        let values_sql = SQL::new(", ")?.join(value_rows.into_iter().map(SqlArg::Sql))?;
                        let update_sql = SQL::format(
                            r#"
                            UPDATE %s AS m
                            SET %s = jsonb_strip_nulls(%s || t.value)
                            FROM (
                                VALUES %s
                            ) AS t(id, value)
                            WHERE m.id = t.id
                        "#,
                            [
                                SqlArg::Sql(SQL::identifier(&model_table)?),
                                SqlArg::Sql(SQL::identifier(field_name)?),
                                SqlArg::Sql(SQL::identifier(field_name)?),
                                SqlArg::Sql(values_sql),
                            ],
                        )?;
                        env.cr().execute_sql(&update_sql).await?;
                    }
                }
            }
        }

        self.model_terms_translations.clear();

        for (model_name, model_dictionary) in &self.model_translations {
            let model = env.model(model_name);
            let model_table = model.class().table();
            for (field_name, field_dictionary) in model_dictionary {
                for sub_field_dictionary in split_every(
                    IN_MAX,
                    field_dictionary.iter().map(|(xmlid, translations)| (xmlid.clone(), translations.clone())).collect::<Vec<_>>(),
                ) {
                    // Parallel arrays + ORDINALITY preserve
                    // sub_field_dictionary order so colliding xmlids merge
                    // deterministically in SQL.
                    let mut imd_modules: Vec<String> = Vec::new();
                    let mut imd_names: Vec<String> = Vec::new();
                    let mut values: Vec<Value> = Vec::new();
                    for (xmlid, translations) in &sub_field_dictionary {
                        let Some((module, name)) = xmlid.split_once('.') else {
                            return Err(OdooError::internal(format!(
                                "ValueError: not enough values to unpack in xmlid {xmlid:?}"
                            )));
                        };
                        imd_modules.push(module.to_string());
                        imd_names.push(name.to_string());
                        // Json(translations)
                        values.push(Value::Object(
                            translations
                                .iter()
                                .map(|(lang, value)| (lang.clone(), Value::from(value.as_str())))
                                .collect(),
                        ));
                    }

                    let field = SQL::identifier(field_name)?;
                    let value_query = if force_overwrite {
                        SQL::format("m.%s || merged.noupdate_value || merged.update_value", [SqlArg::Sql(field.clone())])?
                    } else if overwrite {
                        SQL::format("merged.noupdate_value || m.%s || merged.update_value", [SqlArg::Sql(field.clone())])?
                    } else {
                        SQL::format("merged.noupdate_value || merged.update_value || m.%s", [SqlArg::Sql(field.clone())])?
                    };

                    // Single UPDATE via CTEs:
                    // 1. input: unnest imported (module, name, translations)
                    //    with ordinality
                    // 2. entries: resolve xmlid -> res_id and expand jsonb keys
                    // 3. merged: aggregate per res_id
                    let sql = SQL::format(
                        r#"
                        WITH input(imd_module, imd_name, value, id) AS (
                            SELECT * FROM unnest(%s::text[], %s::text[], %s::jsonb[]) WITH ORDINALITY
                        ),
                        entries AS (
                            SELECT imd.res_id, imd.noupdate, input.id, translation.key, translation.value
                            FROM input
                            JOIN "ir_model_data" AS imd
                            ON imd.model = %s
                            AND imd.module = input.imd_module
                            AND imd.name = input.imd_name
                            CROSS JOIN LATERAL jsonb_each(input.value) AS translation(key, value)
                        ),
                        merged AS (
                            SELECT
                                res_id,
                                COALESCE(
                                    jsonb_object_agg(key, value ORDER BY id ASC) FILTER (WHERE noupdate),
                                    '{}'::jsonb
                                ) AS noupdate_value,
                                COALESCE(
                                    jsonb_object_agg(key, value ORDER BY id ASC) FILTER (WHERE NOT noupdate),
                                    '{}'::jsonb
                                ) AS update_value
                            FROM entries
                            GROUP BY res_id
                        )
                        UPDATE %s AS m
                        SET %s = %s
                        FROM merged
                        WHERE m.id = merged.res_id
                    "#,
                        [
                            SqlArg::Value(Value::Array(imd_modules.iter().map(Value::from).collect())),
                            SqlArg::Value(Value::Array(imd_names.iter().map(Value::from).collect())),
                            SqlArg::Value(Value::Array(values.clone())),
                            SqlArg::Value(Value::from(model_name.as_str())),
                            SqlArg::Sql(SQL::identifier(&model_table)?),
                            SqlArg::Sql(field.clone()),
                            SqlArg::Sql(value_query),
                        ],
                    )?;
                    env.cr().execute_sql(&sql).await?;
                }
            }
        }

        self.model_translations.clear();

        env.invalidate_all(true).await?;
        env.transaction().invalidate_ormcache("default");
        if self.verbose {
            log::info!("translations are loaded successfully");
        }
        Ok(())
    }
}

/// `field.translate is True`.
fn translate_is_true(field: &odoo_orm::fields::FieldDef) -> bool {
    match &field.args {
        FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => {
            matches!(translate, Some(TranslateSpec::Bool(true)))
        }
        _ => false,
    }
}

/// `callable(field.translate)`.
fn translate_is_callable(field: &odoo_orm::fields::FieldDef) -> bool {
    match &field.args {
        FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => {
            matches!(translate, Some(TranslateSpec::Callable(_)))
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A registry with the models the tests mention (`Registry::get_or_new`
    /// is unit orm-registry, so the tests inject the registry directly).
    fn test_registry() -> std::sync::Arc<Registry> {
        use odoo_orm::fields::FieldDef;
        let mut registry = Registry::init("translate_io_test", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "res.partner",
            odoo_orm::model_class::ModelMeta::new("res.partner"),
        );
        class.fields.insert("id".into(), FieldDef::id());
        // field.translate is True
        class.fields.insert("name".into(), FieldDef::char("name").translate(true).store(true));
        // callable(field.translate): a stub closure, only its type matters
        let stub: odoo_orm::fields::ClosureFn =
            std::sync::Arc::new(|_recs: &odoo_orm::records::Records,
                                 _args: &[Value],
                                 _kwargs: &Object,
                                 _cx: &mut odoo_orm::method::MethodCtx| {
                Box::pin(async { Ok(odoo_orm::method::Ret::Value(Value::Null)) })
            });
        class.fields.insert(
            "comment".into(),
            FieldDef::text("comment")
                .translate(odoo_orm::fields::TranslateSpec::Callable(stub))
                .store(true),
        );
        registry.models.insert("res.partner".into(), std::sync::Arc::new(class));
        std::sync::Arc::new(registry)
    }

    /// A `TranslationImporter` on a detached cursor: `_load` never touches the
    /// database (the models of the registry are looked up by name only).
    fn importer() -> TranslationImporter {
        TranslationImporter::with_registry(odoo::sql_db::Cursor::detached("test"), false, test_registry())
            .unwrap()
    }

    fn po_rows(content: &'static str) -> Vec<OdooResult<super::super::TranslationEntry>> {
        let reader = translation_file_reader(TranslationSource::bytes(content.as_bytes()), "po", None)
            .unwrap();
        reader.collect()
    }

    #[test]
    fn test_load_rows_filters_and_groups() {
        let content = "\
#. module: base
#: model:res.partner,name:base.main
msgid \"Partner\"
msgstr \"Partenaire\"

#. module: base
#: model_terms:res.partner,comment:base.main
msgid \"Hello\"
msgstr \"Bonjour\"

#. module: base
#: code:addons/base/models/res_users.py:0
msgid \"User\"
msgstr \"Utilisateur\"

#. module: base
#: model:res.partner,name:base.main
msgid \"Empty\"
msgstr \"\"
";
        let mut imp = importer();
        imp.load_rows(
            translation_file_reader(TranslationSource::bytes(content.as_bytes()), "po", None).unwrap(),
            "fr_FR",
            None,
        )
        .unwrap();

        // code translations are ignored, empty translations are ignored; a
        // `model` row goes to model_translations (translate is True) and a
        // `model_terms` row to model_terms_translations (callable translate)
        assert_eq!(imp.model_translations.len(), 1);
        let partner = &imp.model_translations["res.partner"];
        let name = &partner["name"];
        assert_eq!(name["base.main"]["fr_FR"], "Partenaire");
        let comment = &imp.model_terms_translations["res.partner"]["comment"]["base.main"];
        assert_eq!(comment["Hello"]["fr_FR"], "Bonjour");
        assert_eq!(imp.imported_langs, HashSet::from(["fr_FR".to_string()]));
    }

    #[test]
    fn test_load_rows_groups_model_terms_by_source() {
        let content = "\
#. module: base
#: model_terms:res.partner,comment:base.main
msgid \"Hello\"
msgstr \"Bonjour\"

#. module: base
#: model_terms:res.partner,comment:base.main
msgid \"Bye\"
msgstr \"Au revoir\"
";
        let mut imp = importer();
        imp.load_rows(
            translation_file_reader(TranslationSource::bytes(content.as_bytes()), "po", None).unwrap(),
            "nl_BE",
            None,
        )
        .unwrap();
        let comment = &imp.model_terms_translations["res.partner"]["comment"]["base.main"];
        assert_eq!(comment["Hello"]["nl_BE"], "Bonjour");
        assert_eq!(comment["Bye"]["nl_BE"], "Au revoir");
        assert!(imp.model_translations.is_empty());
    }

    #[test]
    fn test_load_rows_valid_langs() {
        // row lang (from data files) not in get_base_langs('fr_BE') is
        // dropped; get_base_langs gives fr, fr_BE
        let content = "\
#. module: base
#: model:res.partner,name:base.main
msgid \"Partner\"
msgstr \"Partenaire\"
";
        let mut imp = importer();
        // the po rows carry no lang: the loader lang is used
        imp.load_rows(
            translation_file_reader(TranslationSource::bytes(content.as_bytes()), "po", None).unwrap(),
            "fr_BE",
            None,
        )
        .unwrap();
        assert!(imp.model_translations["res.partner"]["name"]["base.main"]
            .contains_key("fr_BE"));

        // an xmlids filter keeps only the listed records
        let mut imp = importer();
        let xmlids = HashSet::from(["base.other".to_string()]);
        imp.load_rows(
            translation_file_reader(TranslationSource::bytes(content.as_bytes()), "po", None).unwrap(),
            "fr_BE",
            Some(&xmlids),
        )
        .unwrap();
        assert!(imp.model_translations.is_empty());
    }

    #[test]
    fn test_save_empty_is_noop() {
        let mut imp = importer();
        // no database access without collected translations
        futures::executor::block_on(imp.save(false, false)).unwrap();
        assert!(imp.imported_langs.is_empty());
    }

    #[test]
    fn test_po_rows_helper() {
        let rows = po_rows("#. module: base\n#: model:res.partner,name:base.main\nmsgid \"A\"\nmsgstr \"B\"\n");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].as_ref().unwrap().src.as_deref(), Some("A"));
    }
}
