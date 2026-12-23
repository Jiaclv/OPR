//! Port of the export side of `odoo/tools/translate.py` (unit:
//! modules-translate-io): `ImdInfo` (translate.py:1790), `TranslationReader`
//! (translate.py:1793), `TranslationRecordReader` (translate.py:1912),
//! `TranslationModuleReader` (translate.py:1968), `trans_export`
//! (translate.py:1618) and `trans_export_records` (translate.py:1627).
//!
//! Everything that reads the database goes through the ORM of
//! `docs/ORM_DESIGN.md` (`recs.get`/`recs.call`/`env.execute_query`). The
//! field's `TranslateFunc` is resolved from the field type
//! ([`super::field_translate_func`]); the two class-attribute gaps that the
//! `ModelClass` of odoo-orm cannot carry (`_translate` and
//! `export_string_translation`) keep their Python defaults (see the status
//! file).

use std::collections::HashSet;
use std::io::Read as _;
use std::io::Write;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::config;
use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldArgs, TranslateSpec};
use odoo_orm::model_class::ModelClass;
use odoo_orm::records::Records;
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_tools::misc;
use odoo_tools::sql::{SQL, SqlArg};

use super::code::code_translations;
use super::xml::{babel_extract_qweb, extract_spreadsheet_terms, BabelExtracted};
use super::{
    is_meaningful_term, translation_file_reader, ExportRow, TranslationFileWriter, TranslationSource,
    JAVASCRIPT_TRANSLATION_COMMENT, PYTHON_TRANSLATION_COMMENT,
};

/// `ImdInfo = namedtuple('ExternalId', ['name', 'model', 'res_id', 'module'])`
/// (translate.py:1790).
#[derive(Debug, Clone, PartialEq)]
pub struct ImdInfo {
    pub name: String,
    pub model: String,
    pub res_id: i64,
    pub module: String,
}

/// One row collected by a `TranslationReader` (the `self._to_translate`
/// tuples of `(module, source, name, res_id, ttype, comments, record_id,
/// value)`).
#[derive(Debug, Clone)]
struct ToTranslate {
    module: String,
    source: String,
    name: String,
    /// The xml name for model/model_terms rows, the line number for code.
    res_id: Value,
    ttype: String,
    comments: Vec<String>,
    /// `record_id` is the database id of the record being translated (kept in
    /// the Python tuples too, read only by the callers of the readers).
    #[allow(dead_code)]
    record_id: Option<Value>,
    value: Option<String>,
}

/// `TranslationReader` (translate.py:1793).
pub struct TranslationReader {
    /// `self._cr`.
    pub(crate) cr: Cursor,
    /// `self._lang`.
    pub(crate) lang: String,
    /// `self.env`.
    pub(crate) env: Environment,
    /// `self._to_translate`.
    to_translate: Vec<ToTranslate>,
}

impl TranslationReader {
    /// `TranslationReader(cr, lang=None)`: `api.Environment(cr, SUPERUSER_ID, {})`
    /// resolves the registry through the cursor's database.
    pub fn new(cr: Cursor, lang: Option<&str>) -> OdooResult<TranslationReader> {
        let registry = Registry::get_or_new(cr.dbname())?;
        let env = Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), true, registry)?;
        Ok(TranslationReader {
            cr,
            lang: lang.unwrap_or("en_US").to_string(),
            env,
            to_translate: Vec::new(),
        })
    }

    /// The constructor with an explicit registry (the unit tests inject one
    /// while `Registry::get_or_new` still belongs to unit orm-registry).
    #[cfg(test)]
    pub(crate) fn with_registry(
        cr: Cursor,
        lang: Option<&str>,
        registry: std::sync::Arc<Registry>,
    ) -> OdooResult<TranslationReader> {
        use odoo_orm::utils::SUPERUSER_ID as _SU;
        let env = Environment::new(cr.clone(), _SU, Object::new(), true, registry)?;
        Ok(TranslationReader {
            cr,
            lang: lang.unwrap_or("en_US").to_string(),
            env,
            to_translate: Vec::new(),
        })
    }

    /// `__bool__`.
    pub fn is_truthy(&self) -> bool {
        !self.to_translate.is_empty()
    }

    /// `__iter__`: the rows in the shape the file writers consume.
    pub fn rows(&self) -> Vec<ExportRow> {
        self.to_translate
            .iter()
            .map(|row| ExportRow {
                module: row.module.clone(),
                type_: row.ttype.clone(),
                name: row.name.clone(),
                res_id: row.res_id.clone(),
                src: row.source.clone(),
                trad: row.value.clone().unwrap_or_default(),
                comments: row.comments.clone(),
            })
            .collect()
    }

    /// `_push_translation` (translate.py:1808): insert a translation that
    /// will be used in the file generation. In a po file this creates an
    /// entry `#: <ttype>:<name>:<res_id>` / `#, <comment>` /
    /// `msgid "<source>"`; `record_id` is the database id of the record being
    /// translated.
    pub(crate) fn push_translation(
        &mut self,
        module: &str,
        ttype: &str,
        name: &str,
        res_id: Value,
        source: &str,
        comments: Option<Vec<String>>,
        record_id: Option<Value>,
        value: Option<String>,
    ) {
        if is_meaningful_term(source) {
            self.to_translate.push(ToTranslate {
                module: module.to_string(),
                source: source.to_string(),
                name: name.to_string(),
                res_id,
                ttype: ttype.to_string(),
                comments: comments.unwrap_or_default(),
                record_id,
                value,
            });
        }
    }

    /// `_export_imdinfo` (translate.py:1819).
    #[allow(unreachable_code, unused_variables)] // StoredTranslations belongs to unit modules-translate
    pub(crate) async fn export_imdinfo(
        &mut self,
        model: &str,
        imd_per_id: &IndexMap<i64, ImdInfo>,
    ) -> OdooResult<()> {
        let records = self.get_translatable_records(imd_per_id.values()).await?;
        if records.is_empty() {
            return Ok(());
        }

        let records = records.with_context(
            [("check_translations".to_string(), Value::from(true))]
                .into_iter()
                .collect::<Object>(),
        );
        for record in records.iter() {
            let record_id = record.int_ids()?[0];
            let Some(info) = imd_per_id.get(&record_id) else {
                continue;
            };
            let info = info.clone();
            let export_module = if model == "ir.module.module" {
                record.get("name").await?.to_string()
            } else {
                info.module.clone()
            };
            let xml_name = format!("{}.{}", info.module, info.name);
            // for field_name, field in record._fields.items()
            for (field_name, field) in record.class().fields.iter() {
                // ir_actions_actions.name is filtered because unlike other
                // inherited fields, this field is inherited as postgresql
                // inherited columns. From our business perspective, the
                // parent column is no need to be translated, but it is need
                // to be set to jsonb column, since the child columns need to
                // be translated. And export the parent field may make one
                // value to be translated twice in transifex.
                //
                // Some ir_model_fields.field_description are filtered because
                // their fields have falsy attribute export_string_translation
                let is_translated_stored = field.is_translated() && field.store == Some(true);
                if !is_translated_stored || field.display_name() == "ir.actions.actions.name" {
                    continue;
                }
                if field.display_name() == "ir.model.fields.field_description" {
                    let field_model_name = record.get("model").await?.to_string();
                    let field_record_name = record.get("name").await?.to_string();
                    let field_model = self.env.model(&field_model_name);
                    let Some(target) = field_model.class().field(&field_record_name) else {
                        continue;
                    };
                    let _ = target;
                    // `not env[record.model]._fields[record.name].export_string_translation`
                    // — the `FieldDef` of the port has no
                    // `export_string_translation` slot, so every field keeps
                    // the Python default `True` (fields.py:308) and the
                    // filter is a no-op; the few fields declared with
                    // `export_string_translation=False` are exported here
                    // (deviation, see the status file).
                }
                let name = format!("{model},{field_name}");
                let value_en = falsy_to_empty(record.get(field_name).await?);
                let value_lang = falsy_to_empty(
                    record
                        .with_context(
                            [("lang".to_string(), Value::from(self.lang.as_str()))]
                                .into_iter()
                                .collect::<Object>(),
                        )
                        .get(field_name)
                        .await?,
                );
                let trans_type = translate_callable(field).then_some("model_terms").unwrap_or("model");
                // token = _exporting_terms_var.set(True)
                crate::translate::set_exporting_terms(true);
                // translation_dictionary = StoredTranslations._get_translation_dictionary(
                //     field, value_en, {self._lang: value_lang})
                let translate =
                    translate_callable(field).then(|| super::field_translate_func(field));
                let mut to_lang_values: IndexMap<String, Value> = IndexMap::new();
                to_lang_values.insert(self.lang.clone(), Value::from(value_lang.as_str()));
                let translation_dictionary = crate::translate::StoredTranslations::_get_translation_dictionary(
                    field,
                    translate.as_ref(),
                    &Value::from(value_en.as_str()),
                    &to_lang_values,
                );
                // finally: _exporting_terms_var.reset(token)
                crate::translate::set_exporting_terms(false);
                let translation_dictionary = match translation_dictionary {
                    Ok(dictionary) => dictionary,
                    // except Exception:
                    //     _logger.exception("Failed to extract terms from %s %s", xml_name, name)
                    Err(err) => {
                        log::error!("Failed to extract terms from {xml_name} {name}: {err}");
                        continue;
                    }
                };
                for (term_en, term_langs) in &translation_dictionary {
                    let term_lang = term_langs.get(&self.lang).and_then(|term| term.as_deref());
                    self.push_translation(
                        &export_module,
                        trans_type,
                        &name,
                        Value::from(xml_name.as_str()),
                        term_en,
                        None,
                        Some(Value::Int(record_id)),
                        Some(match term_lang {
                            Some(term) if term != term_en.as_str() => term.to_string(),
                            _ => String::new(),
                        }),
                    );
                }
            }
        }
        Ok(())
    }

    /// `_get_translatable_records` (translate.py:1861): filter the records
    /// that are translatable.
    ///
    /// A record is considered as untranslatable if:
    /// - it does not exist
    /// - the model is flagged with `_translate=False`
    /// - it is a field of a model flagged with `_translate=False`
    /// - it is a selection of a field of a model flagged with `_translate=False`
    ///
    /// :param imd_records: a list of `ImdInfo` belonging to the same model
    pub(crate) async fn get_translatable_records<'a>(
        &self,
        mut imd_records: impl ExactSizeIterator<Item = &'a ImdInfo>,
    ) -> OdooResult<Records> {
        let Some(first) = imd_records.next() else {
            // Python `next(iter(imd_records))` raises StopIteration
            return Err(OdooError::internal("StopIteration: no imd records"));
        };
        let model = first.model.clone();
        if !self.env.contains_model(&model) {
            log::error!("Unable to find object {model:?}");
            // Python `self.env["_unknown"].browse()` raises KeyError
            return Err(OdooError::internal(format!("KeyError: '_unknown' ({model:?})")));
        }

        let model_records = self.env.model(&model);
        if !model_is_translatable(model_records.class()) {
            return Ok(self.env.model(&model).browse(Vec::<i64>::new()));
        }

        let res_ids: Vec<i64> = imd_records.by_ref().map(|r| r.res_id).collect();
        let res_ids_count = res_ids.len();
        // records = self.env[model].browse(res_ids).exists()
        let records = self.env.model(&model).browse(res_ids).exists().await?;
        if records.len() < res_ids_count {
            let found: HashSet<i64> = records.int_ids()?.into_iter().collect();
            let missing_records: Vec<String> = imd_records
                .filter(|r| !found.contains(&r.res_id))
                .map(|r| format!("{}.{}", r.module, r.name))
                .collect();
            log::warn!(
                "Unable to find records of type {:?} with external ids {}",
                model,
                missing_records.join(", ")
            );
            if records.is_empty() {
                return Ok(records);
            }
        }

        if model == "ir.model.fields.selection" {
            let mut fields: IndexMap<i64, Records> = IndexMap::new();
            for selection in records.iter() {
                let field_id = selection.get("field_id").await?.to_i64();
                let Some(field_id) = field_id else {
                    return Err(OdooError::internal("missing field_id on ir.model.fields.selection"));
                };
                fields.insert(field_id, selection.clone());
            }
            for selection in fields.into_values() {
                let field_name = selection.get("name").await?.to_string();
                let field_model_name = selection.get("model").await?.to_string();
                let field_model = self.env.try_model(&field_model_name).ok();
                let untranslatable = match field_model {
                    None => true,
                    Some(field_model) => {
                        !model_is_translatable(field_model.class())
                            || field_model.class().field(&field_name).is_none()
                    }
                };
                if untranslatable {
                    // the selection is linked to a model with
                    // _translate=False, remove it: `records -= selection`
                    return Ok(records.difference(&selection)?);
                }
            }
        } else if model == "ir.model.fields" {
            for field in records.iter() {
                let field_name = field.get("name").await?.to_string();
                let field_model_name = field.get("model").await?.to_string();
                let field_model = self.env.try_model(&field_model_name).ok();
                let untranslatable = match field_model {
                    None => true,
                    Some(field_model) => {
                        !model_is_translatable(field_model.class())
                            || field_model.class().field(&field_name).is_none()
                    }
                };
                if untranslatable {
                    // the field is linked to a model with _translate=False,
                    // remove it: `records -= field`
                    return Ok(records.difference(&field)?);
                }
            }
        }

        Ok(records)
    }
}

/// `self.env[model]._translate` (models.py:492): whether the model exports
/// translations. The composed `ModelClass` of the port has no `_translate`
/// slot, so every model keeps the Python default `True` — no ported model
/// declares `_translate = False` (deviation, see the status file).
/// NOTE(integrator): replace the body by the real attribute read once
/// odoo-orm carries the flag.
fn model_is_translatable(_class: &ModelClass) -> bool {
    true
}

/// `field.translate` truthiness.
fn translate_callable(field: &odoo_orm::fields::FieldDef) -> bool {
    match &field.args {
        FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => {
            matches!(translate, Some(TranslateSpec::Callable(_)))
        }
        _ => false,
    }
}

/// `value or ''`.
fn falsy_to_empty(value: Value) -> String {
    if value.is_truthy() {
        value.as_str().map(str::to_string).unwrap_or_default()
    } else {
        String::new()
    }
}

/// `TranslationRecordReader` (translate.py:1912): retrieve translations for
/// specified records; the reader
/// 1. creates external ids for records without external ids
/// 2. exports translations for stored translated and inherited translated
///    fields
///
/// :param cr: cursor to database to export
/// :param model_name: model_name for the records to export
/// :param ids: ids of the records to export
/// :param field_names: field names to export, if not set, export all
///                     translatable fields
/// :param lang: language code to retrieve the translations; retrieve source
///              terms only if not set
pub struct TranslationRecordReader {
    reader: TranslationReader,
}

impl TranslationRecordReader {
    /// `TranslationRecordReader(cr, model_name, ids, field_names=None, lang=None)`.
    pub async fn new(
        cr: Cursor,
        model_name: &str,
        ids: &[i64],
        field_names: Option<&[String]>,
        lang: Option<&str>,
    ) -> OdooResult<TranslationRecordReader> {
        let mut reader = TranslationReader::new(cr, lang)?;
        let records = reader.env.model(model_name).browse(ids);
        let field_names = match field_names {
            Some(field_names) => field_names.to_vec(),
            // list(self._records._fields.keys())
            None => records.class().fields.keys().cloned().collect(),
        };

        Self::export_translatable_records(&mut reader, &records, &field_names).await?;
        Ok(TranslationRecordReader { reader })
    }

    /// `__bool__`.
    pub fn is_truthy(&self) -> bool {
        self.reader.is_truthy()
    }

    /// `__iter__`.
    pub fn rows(&self) -> Vec<ExportRow> {
        self.reader.rows()
    }

    /// `_export_translatable_records` (translate.py:1929): export translations
    /// of all stored/inherited translated fields. Create external id if needed.
    #[allow(unreachable_code, unused_mut, unused_variables)] // __ensure_xml_id belongs to unit orm-records
    async fn export_translatable_records(
        reader: &mut TranslationReader,
        records: &Records,
        field_names: &[String],
    ) -> OdooResult<()> {
        if records.is_empty() {
            return Ok(());
        }

        let class = records.class();
        // let fields = records._fields

        if !class.inherits().is_empty() {
            let mut inherited_fields: IndexMap<String, Vec<String>> = IndexMap::new();
            for field_name in field_names {
                let Some(field) = class.field(field_name) else {
                    // Python `records._fields[field_name]` raises KeyError
                    return Err(OdooError::internal(format!(
                        "KeyError: field {field_name:?} of {}",
                        records.model_name()
                    )));
                };
                if field.is_translated() && field.store != Some(true) {
                    // field.inherited_field.model_name — the inherited field's
                    // related path is `<parent_fname>.<name>` and the parent
                    // model is the `_inherits` entry carried by that
                    // `parent_fname` field (the same chain Python resolves
                    // through `related_field`)
                    let parent_fname = field
                        .related
                        .as_deref()
                        .and_then(|related| related.split('.').next())
                        .unwrap_or_default()
                        .to_string();
                    let inherited_field_model = class
                        .inherits()
                        .iter()
                        .find(|(_model, fname)| **fname == parent_fname)
                        .map(|(model, _fname)| model.clone())
                        .ok_or_else(|| {
                            OdooError::internal(format!(
                                "field {} of {} is inherited but has no parent in _inherits",
                                field.name,
                                records.model_name()
                            ))
                        })?;
                    inherited_fields
                        .entry(inherited_field_model)
                        .or_default()
                        .push(field_name.clone());
                }
            }
            for (parent_mname, parent_fname) in class.inherits() {
                if let Some(parent_field_names) = inherited_fields.get(parent_mname) {
                    // records[parent_fname]: the delegation field recordset
                    let parent_records = records.recs(parent_fname).await?;
                    Box::pin(Self::export_translatable_records(
                        reader,
                        &parent_records,
                        parent_field_names,
                    ))
                    .await?;
                }
            }
        }

        if !field_names.iter().any(|field_name| {
            class
                .field(field_name)
                .map(|field| field.is_translated() && field.store == Some(true))
                .unwrap_or(false)
        }) {
            return Ok(());
        }

        // records._BaseModel__ensure_xml_id()
        records.ensure_xml_id(false).await?;

        let model_name = records.model_name();
        let query = r#"SELECT min(concat(module, '.', name)), res_id
                             FROM ir_model_data
                            WHERE model = %s
                              AND res_id = ANY(%s)
                         GROUP BY model, res_id"#;

        reader
            .cr
            .execute(
                query,
                &[
                    Value::from(model_name),
                    Value::Array(records.int_ids()?.into_iter().map(Value::Int).collect()),
                ],
            )
            .await?;

        let mut imd_per_id: IndexMap<i64, ImdInfo> = IndexMap::new();
        for row in reader.cr.fetchall().await? {
            let mut row = row.into_iter();
            let module_xml_name = row.next().and_then(|v| v.as_str().map(str::to_string));
            let res_id = row.next().and_then(|v| v.to_i64());
            let (Some(module_xml_name), Some(res_id)) = (module_xml_name, res_id) else {
                return Err(OdooError::internal("bad ir_model_data row in the export query"));
            };
            // ImdInfo((tmp := module_xml_name.split('.', 1))[1], model_name, res_id, tmp[0])
            let (module, imd_name) = match module_xml_name.split_once('.') {
                Some((module, imd_name)) => (module.to_string(), imd_name.to_string()),
                None => (String::new(), module_xml_name.clone()),
            };
            imd_per_id.insert(
                res_id,
                ImdInfo { name: imd_name, model: model_name.to_string(), res_id, module },
            );
        }

        reader.export_imdinfo(model_name, &imd_per_id).await
    }
}

/// `TranslationModuleReader` (translate.py:1968): retrieve translated records
/// per module.
///
/// :param cr: cursor to database to export
/// :param modules: list of modules to filter the exported terms, can be
///                 ['all']; records with no external id are always ignored
/// :param lang: language code to retrieve the translations; retrieve source
///              terms only if not set
pub struct TranslationModuleReader {
    reader: TranslationReader,
}

impl TranslationModuleReader {
    /// `TranslationModuleReader(cr, modules=None, lang=None)`.
    pub async fn new(
        cr: Cursor,
        modules: Option<&[String]>,
        lang: Option<&str>,
    ) -> OdooResult<TranslationModuleReader> {
        let mut reader = TranslationReader::new(cr, lang)?;
        // self._modules = modules or ['all']
        let modules = modules
            .map(|modules| modules.to_vec())
            .unwrap_or_else(|| vec!["all".to_string()]);

        // self._path_list = [(path, True) for path in odoo.addons.__path__]
        let path_list: Vec<(String, bool)> = crate::module::odoo_addons_path()
            .iter()
            .map(|path| (path.clone(), true))
            .collect();
        // self._installed_modules = [m['name'] for m in
        //     self.env['ir.module.module'].search_read([('state', '=', 'installed')],
        //                                              fields=['name'])]
        let installed = reader
            .env
            .model("ir.module.module")
            .search_read(
                Some(&v!([v!(["state", "=", "installed"])])),
                Some(vec!["name".to_string()]),
                0,
                None,
                None,
                Object::new(),
            )
            .await?;
        let installed_modules: Vec<String> = installed
            .as_array()
            .map(|records| {
                records
                    .iter()
                    .filter_map(|record| record.get("name").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();

        Self::export_translatable_records(&mut reader, &modules, &installed_modules, &path_list)
            .await?;
        Self::export_translatable_resources(&mut reader, &modules, &installed_modules, &path_list).await?;
        Ok(TranslationModuleReader { reader })
    }

    /// `__bool__`.
    pub fn is_truthy(&self) -> bool {
        self.reader.is_truthy()
    }

    /// `__iter__`.
    pub fn rows(&self) -> Vec<ExportRow> {
        self.reader.rows()
    }

    /// `_export_translatable_records` (translate.py:1991): export translations
    /// of all translated records having an external id.
    #[allow(unreachable_code)] // the 'all' expansion uses _installed_modules (unit orm-search)
    async fn export_translatable_records(
        reader: &mut TranslationReader,
        modules: &[String],
        installed_modules: &[String],
        path_list: &[(String, bool)],
    ) -> OdooResult<()> {
        let _ = path_list;
        // modules = self._installed_modules if 'all' in self._modules else
        // list(self._modules)
        let modules: Vec<String> =
            if modules.iter().any(|m| m == "all") { installed_modules.to_vec() } else { modules.to_vec() };
        let mut xml_defined: HashSet<(String, String, String)> = HashSet::new();
        for module in &modules {
            for filepath in super::get_datafile_translation_path(module)? {
                let fileformat = std::path::Path::new(&filepath)
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .unwrap_or_default()
                    .to_lowercase();
                let mut source_file = misc::file_open(&filepath, "rb", &[], &[])?;
                let mut content = Vec::new();
                source_file.read_to_end(&mut content)?;
                let source = TranslationSource::named(filepath.clone(), content);
                for entry in translation_file_reader(source, &fileformat, Some(module))? {
                    let entry = entry?;
                    let imd_model = entry.imd_model.clone().unwrap_or_default();
                    let imd_name = entry.imd_name.clone().unwrap_or_default();
                    xml_defined.insert((imd_model, module.clone(), imd_name));
                }
            }
        }

        let manifest_xmlids: Vec<String> =
            modules.iter().map(|module| format!("module_{module}")).collect();
        let imd_sql = SQL::format(
            r#"
            SELECT min(name), model, res_id, module
              FROM (
                    SELECT name, model, res_id, module
                      FROM ir_model_data
                     WHERE module = ANY(%(modules)s)
                       AND model != 'ir.module.module'

                    UNION ALL

                    SELECT name, model, res_id, module
                      FROM ir_model_data
                     WHERE model = 'ir.module.module'
                       AND module = 'base'
                       AND name = ANY(%(manifest_xmlids)s)
                   ) AS imd
          GROUP BY model, res_id, module
        "#,
            [
                SqlArg::Value(Value::Array(modules.iter().map(Value::from).collect())),
                SqlArg::Value(Value::Array(manifest_xmlids.iter().map(Value::from).collect())),
            ],
        )?;
        let imd_data = reader.env.execute_query_dict(&imd_sql).await?;

        let mut records_per_model: IndexMap<String, IndexMap<i64, ImdInfo>> = IndexMap::new();
        for row in &imd_data {
            let imd_name = row.str("min")?.to_string();
            let model = row.str("model")?.to_string();
            let res_id = row.int("res_id")?;
            let module = row.str("module")?.to_string();
            if model != "ir.module.module"
                && xml_defined.contains(&(model.clone(), module.clone(), imd_name.clone()))
            {
                continue;
            }
            records_per_model
                .entry(model.clone())
                .or_default()
                .insert(res_id, ImdInfo { name: imd_name, model, res_id, module });
        }

        for (model, imd_per_id) in &records_per_model {
            reader.export_imdinfo(model, imd_per_id).await?;
        }
        Ok(())
    }

    /// `_get_module_from_path` (translate.py:2031). The port compares paths
    /// with forward slashes (like the display paths of the PO files).
    fn get_module_from_path(path_list: &[(String, bool)], path: &str) -> String {
        let path = path.replace(std::path::MAIN_SEPARATOR, "/");
        let dirname = format!(
            "{}/",
            match path.rsplit_once('/') {
                Some((dir, _)) => dir,
                None => "",
            }
        );
        let mut best_mp = String::new();
        for (mp, rec) in path_list {
            if !rec {
                continue;
            }
            let mpf = format!("{}/", mp.trim_end_matches('/'));
            if path.starts_with(&mpf) && dirname != mpf && mpf.len() > best_mp.len() {
                best_mp = mpf;
            }
        }

        if !best_mp.is_empty() {
            let relative = &path[best_mp.len()..];
            return relative.split('/').next().unwrap_or("base").to_string();
        }
        // files that are not in a module are considered as being in 'base'
        // module
        "base".to_string()
    }

    /// `_verified_module_filepaths` (translate.py:2043).
    fn verified_module_filepaths(
        path_list: &[(String, bool)],
        modules: &[String],
        installed_modules: &[String],
        fname: &str,
        path: &str,
        root: &str,
    ) -> Option<(String, String, String, String)> {
        let fabsolutepath = format!("{}/{}", root.trim_end_matches('/'), fname);
        let frelativepath =
            fabsolutepath.strip_prefix(path).map_or(fabsolutepath.clone(), str::to_string);
        let mut display_path = format!("addons{frelativepath}");
        let module = Self::get_module_from_path(path_list, &fabsolutepath);
        if (modules.iter().any(|m| m == "all") || modules.iter().any(|m| *m == module))
            && installed_modules.iter().any(|m| *m == module)
        {
            display_path = display_path.replace(std::path::MAIN_SEPARATOR, "/");
            return Some((module, fabsolutepath, frelativepath, display_path));
        }
        None
    }

    /// `_babel_extract_terms` (translate.py:2054).
    #[allow(unreachable_code)] // the Babel python/js extractors have no Rust equivalent
    fn babel_extract_terms(
        reader: &mut TranslationReader,
        path_list: &[(String, bool)],
        modules: &[String],
        installed_modules: &[String],
        fname: &str,
        path: &str,
        root: &str,
        extract_method: &str,
        trans_type: &str,
        extra_comments: &[&str],
        extract_keywords: &[&str],
    ) -> OdooResult<()> {
        let Some((module, fabsolutepath, _frelativepath, display_path)) =
            Self::verified_module_filepaths(path_list, modules, installed_modules, fname, path, root)
        else {
            return Ok(());
        };
        let mut src_file = misc::file_open(&fabsolutepath, "rb", &[], &[])?;
        let mut content = Vec::new();
        src_file.read_to_end(&mut content)?;
        let mut options = Object::new();
        let translations: IndexMap<String, String> = if extract_method.contains("python") {
            options.insert("encoding".to_string(), Value::from("UTF-8"));
            code_translations()
                .get_python_translations(&module, &reader.lang)?
                .into_iter()
                .collect()
        } else {
            let translations = code_translations().get_web_translations(&module, &reader.lang)?;
            // {tran['id']: tran['string'] for tran in translations['messages']}
            let mut map = IndexMap::new();
            if let Some(messages) = translations.get("messages").and_then(Value::as_array) {
                for tran in messages {
                    let id = tran.get("id").and_then(Value::as_str).unwrap_or_default();
                    let string = tran.get("string").and_then(Value::as_str).unwrap_or_default();
                    map.insert(id.to_string(), string.to_string());
                }
            }
            map
        };
        // extract.extract(extract_method, src_file, keywords=extract_keywords,
        //     options=options) — the try/except of the Python wraps the whole
        // loop: on an extraction failure the terms collected so far stay and
        // the remaining ones are dropped
        let source_text = String::from_utf8_lossy(&content).into_owned();
        let extracted: Vec<BabelExtracted> = if extract_method.ends_with("babel_extract_qweb") {
            babel_extract_qweb(
                &TranslationSource::named(fabsolutepath.clone(), content),
                &[],
                &[],
                &options,
            )?
        } else if extract_method.ends_with("extract_spreadsheet_terms") {
            extract_spreadsheet_terms(
                &TranslationSource::named(fabsolutepath.clone(), content),
                &[],
                &[],
                &options,
            )?
        } else if extract_method.ends_with("extract_python") {
            match super::babel::extract_python(&source_text, extract_keywords) {
                Ok(extracted) => extracted,
                Err(err) => {
                    log::error!("Failed to extract terms from {fabsolutepath}: {err}");
                    return Ok(());
                }
            }
        } else if extract_method.ends_with("extract_javascript") {
            match super::babel::extract_javascript(&source_text, extract_keywords) {
                Ok(extracted) => extracted,
                Err(err) => {
                    log::error!("Failed to extract terms from {fabsolutepath}: {err}");
                    return Ok(());
                }
            }
        } else {
            // extract() would raise ValueError("Unknown extraction method ...")
            log::error!("Failed to extract terms from {fabsolutepath}: unknown extraction method {extract_method:?}");
            return Ok(());
        };
        for (lineno, _funcname, message, comments) in extracted {
            // Babel 0.9.6 yields lineno, message, comments; Babel 1.3 adds
            // a context
            let value = translations.get(&message).cloned().unwrap_or_default();
            let mut all_comments: Vec<String> = comments;
            all_comments.extend(extra_comments.iter().map(|c| c.to_string()));
            reader.push_translation(
                &module,
                trans_type,
                &display_path,
                Value::Int(lineno.unwrap_or(0) as i64),
                &message,
                Some(all_comments),
                None,
                Some(value),
            );
        }
        Ok(())
    }

    /// `_export_translatable_resources` (translate.py:2082): export
    /// translations for static terms.
    ///
    /// This will include:
    /// - the python strings marked with _() or _lt()
    /// - the javascript strings marked with _t() inside static/src/js/
    /// - the strings inside Qweb files inside static/src/xml/
    /// - the spreadsheet data files
    #[allow(unused_variables)] // the `installed_modules` filter of verified_module_filepaths
    async fn export_translatable_resources(
        reader: &mut TranslationReader,
        modules: &[String],
        installed_modules: &[String],
        path_list: &[(String, bool)],
    ) -> OdooResult<()> {
        let mut path_list = path_list.to_vec();
        // Also scan these non-addon paths
        for bin_path in ["orm", "osv", "report", "modules", "service", "tools"] {
            path_list.push((
                config::config().root_path().join(bin_path).to_string_lossy().into_owned(),
                true,
            ));
        }
        // non-recursive scan for individual files in root directory but
        // without scanning subdirectories that may contain addons
        path_list.push((config::config().root_path().to_string_lossy().into_owned(), false));
        log::debug!("Scanning modules at paths: {path_list:?}");

        static SPREADSHEET_FILES_REGEX: Lazy<Regex> =
            Lazy::new(|| Regex::new(r".*_dashboard(\.osheet)?\.json$").unwrap());

        for (path, recursive) in &path_list {
            log::debug!("Scanning files of modules at {path}");
            for entry in walkdir::WalkDir::new(path).follow_links(true) {
                let entry = match entry {
                    Ok(entry) => entry,
                    Err(err) => {
                        log::debug!("walkdir error: {err}");
                        continue;
                    }
                };
                if !entry.file_type().is_file() {
                    continue;
                }
                if !recursive && entry.depth() > 1 {
                    // due to topdown, first iteration is in first level
                    continue;
                }
                let root = entry
                    .path()
                    .parent()
                    .map(|root| root.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"))
                    .unwrap_or_default();
                let fname = entry.file_name().to_string_lossy().into_owned();
                if fname.ends_with(".py") {
                    Self::babel_extract_terms(
                        reader,
                        &path_list,
                        modules,
                        installed_modules,
                        &fname,
                        path,
                        &root,
                        "odoo.tools.babel:extract_python",
                        "code",
                        &[PYTHON_TRANSLATION_COMMENT],
                        &["_", "_lt"],
                    )?;
                }
                if fnmatch(&root, "*/static/src*") {
                    // Javascript source files
                    if fname.ends_with(".js") {
                        Self::babel_extract_terms(
                            reader,
                            &path_list,
                            modules,
                            installed_modules,
                            &fname,
                            path,
                            &root,
                            "odoo.tools.babel:extract_javascript",
                            "code",
                            &[JAVASCRIPT_TRANSLATION_COMMENT],
                            &["_t"],
                        )?;
                    }
                    // QWeb template files
                    if fname.ends_with(".xml") {
                        Self::babel_extract_terms(
                            reader,
                            &path_list,
                            modules,
                            installed_modules,
                            &fname,
                            path,
                            &root,
                            "odoo.tools.translate:babel_extract_qweb",
                            "code",
                            &[JAVASCRIPT_TRANSLATION_COMMENT],
                            &[],
                        )?;
                    }
                }
                if fnmatch(&root, "*/data/*") && SPREADSHEET_FILES_REGEX.is_match(&fname) {
                    Self::babel_extract_terms(
                        reader,
                        &path_list,
                        modules,
                        installed_modules,
                        &fname,
                        path,
                        &root,
                        "odoo.tools.translate:extract_spreadsheet_terms",
                        "code",
                        &[JAVASCRIPT_TRANSLATION_COMMENT],
                        &[],
                    )?;
                }
            }
        }

        // IrModuleModule = self.env['ir.module.module']
        for module in modules {
            // for translation in IrModuleModule
            //     ._extract_resource_attachment_translations(module, self._lang):
            //     self._push_translation(*translation)
            // — the model method resolves once the base addon registers it
            // (called by name, like every model-to-model call)
            let rows = match reader
                .env
                .model("ir.module.module")
                .call(
                    "_extract_resource_attachment_translations",
                    &[Value::from(module.clone()), Value::from(reader.lang.clone())],
                    &Object::new(),
                )
                .await?
            {
                odoo_orm::method::Ret::Value(value) => value,
                _ => {
                    return Err(OdooError::internal(
                        "_extract_resource_attachment_translations did not return a list",
                    ))
                }
            };
            let Some(rows) = rows.as_array() else {
                return Err(OdooError::internal(
                    "_extract_resource_attachment_translations did not return a list",
                ));
            };
            for row in rows {
                let Some(parts) = row.as_slice() else {
                    return Err(OdooError::internal(
                        "_extract_resource_attachment_translations returned a row that is not a tuple",
                    ));
                };
                let parse = |part: Option<&Value>, what: &str| -> OdooResult<String> {
                    part.and_then(Value::as_str)
                        .map(str::to_string)
                        .ok_or_else(|| OdooError::internal(format!("bad {what} in the translation row")))
                };
                let module = parse(parts.first(), "module")?;
                let ttype = parse(parts.get(1), "ttype")?;
                let name = parse(parts.get(2), "name")?;
                let res_id = parts.get(3).cloned().unwrap_or(null);
                let source = parse(parts.get(4), "source")?;
                let comments = parts
                    .get(5)
                    .and_then(Value::as_array)
                    .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect());
                let record_id = parts.get(6).cloned().filter(|v| !v.is_null());
                let value = parts.get(7).and_then(Value::as_str).map(str::to_string);
                reader.push_translation(&module, &ttype, &name, res_id, &source, comments, record_id, value);
            }
        }
        Ok(())
    }
}

/// `fnmatch.fnmatch(root, pattern)` for the two patterns used here
/// (`'*/static/src*'`, `'*/data/*'` — a leading and a trailing `*` around a
/// literal middle), on forward-slash paths.
fn fnmatch(root: &str, pattern: &str) -> bool {
    let Some((middle, "")) = pattern.strip_prefix('*').and_then(|rest| rest.split_once('*')) else {
        // not one of the `*middle*` shapes the reader uses
        return root == pattern;
    };
    root.contains(middle)
}

// ---------------------------------------------------------------------------
// trans_export / trans_export_records
// ---------------------------------------------------------------------------

/// `trans_export` (translate.py:1618): methods to export the translation file.
pub async fn trans_export(
    lang: &str,
    modules: &[String],
    buffer: &mut dyn Write,
    format: &str,
    env: &Environment,
) -> OdooResult<bool> {
    let reader = TranslationModuleReader::new(env.cr().clone(), Some(modules), Some(lang)).await?;
    if !reader.is_truthy() {
        return Ok(false);
    }
    let mut writer = TranslationFileWriter::new(buffer, format, Some(lang))?;
    writer.write_rows(&reader.rows())?;
    Ok(true)
}

/// `trans_export_records` (translate.py:1627).
pub async fn trans_export_records(
    lang: &str,
    model_name: &str,
    ids: &[i64],
    buffer: &mut dyn Write,
    format: &str,
    env: &Environment,
) -> OdooResult<bool> {
    let reader =
        TranslationRecordReader::new(env.cr().clone(), model_name, ids, None, Some(lang)).await?;
    if !reader.is_truthy() {
        return Ok(false);
    }
    let mut writer = TranslationFileWriter::new(buffer, format, Some(lang))?;
    writer.write_rows(&reader.rows())?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::model_class::ModelMeta;

    /// A registry with the models the tests mention, built like the shim's
    /// own tests do (`Registry::get_or_new` is unit orm-registry).
    pub(crate) fn test_registry() -> std::sync::Arc<Registry> {
        let mut registry = Registry::init("translate_io_test", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), odoo_orm::fields::FieldDef::id());
        class.fields.insert("name".into(), odoo_orm::fields::FieldDef::char("name"));
        registry.models.insert("res.partner".into(), std::sync::Arc::new(class));
        std::sync::Arc::new(registry)
    }

    #[test]
    fn test_get_module_from_path() {
        let path_list = vec![("/home/odoo/addons".to_string(), true)];
        // a file inside a module
        assert_eq!(
            TranslationModuleReader::get_module_from_path(
                &path_list,
                "/home/odoo/addons/base/models/res_users.py"
            ),
            "base"
        );
        // the addons root itself is not a module ('base' fallback)
        assert_eq!(
            TranslationModuleReader::get_module_from_path(&path_list, "/home/odoo/addons/base"),
            "base"
        );
        // a file outside any module
        assert_eq!(
            TranslationModuleReader::get_module_from_path(
                &path_list,
                "/home/odoo/odoo/tools/translate.py"
            ),
            "base"
        );
        // the longest matching path wins; the module is the first path
        // segment after it
        let path_list = vec![
            ("/home/odoo/addons".to_string(), true),
            ("/home/odoo/addons/enterprise".to_string(), true),
        ];
        assert_eq!(
            TranslationModuleReader::get_module_from_path(
                &path_list,
                "/home/odoo/addons/enterprise/l10n_ke/models/account.py"
            ),
            "l10n_ke"
        );
        // paths flagged rec=False are ignored
        let path_list = vec![("/home/odoo".to_string(), false)];
        assert_eq!(
            TranslationModuleReader::get_module_from_path(
                &path_list,
                "/home/odoo/odoo/tools/translate.py"
            ),
            "base"
        );
    }

    #[test]
    fn test_verified_module_filepaths() {
        let path_list = vec![("/home/odoo/addons".to_string(), true)];
        let installed = vec!["base".to_string(), "web".to_string()];
        // an installed module is kept, with its display path
        assert_eq!(
            TranslationModuleReader::verified_module_filepaths(
                &path_list,
                &["all".to_string()],
                &installed,
                "res_users.py",
                "/home/odoo/addons",
                "/home/odoo/addons/base/models",
            ),
            Some((
                "base".to_string(),
                "/home/odoo/addons/base/models/res_users.py".to_string(),
                "/base/models/res_users.py".to_string(),
                "addons/base/models/res_users.py".to_string(),
            ))
        );
        // a module not in the filter is dropped
        assert_eq!(
            TranslationModuleReader::verified_module_filepaths(
                &path_list,
                &["web".to_string()],
                &installed,
                "res_users.py",
                "/home/odoo/addons",
                "/home/odoo/addons/base/models",
            ),
            None
        );
        // an uninstalled module is dropped
        assert_eq!(
            TranslationModuleReader::verified_module_filepaths(
                &path_list,
                &["all".to_string()],
                &installed,
                "script.py",
                "/home/odoo/addons",
                "/home/odoo/addons/l10n_ke/models",
            ),
            None
        );
    }

    #[test]
    fn test_fnmatch_helpers() {
        assert!(fnmatch("/home/o/addons/web/static/src", "*/static/src*"));
        assert!(fnmatch("/home/o/addons/web/static/src/js", "*/static/src*"));
        assert!(!fnmatch("/home/o/addons/web/static/lib", "*/static/src*"));
        // like `fnmatch.fnmatch` in Python: the pattern needs the trailing
        // slash, and an os.walk root never carries one — this is what the
        // Python `*/data/*` check does on the walked roots
        assert!(!fnmatch("/home/o/addons/base/data", "*/data/*"));
        assert!(fnmatch("/home/o/addons/base/data/x", "*/data/*"));
        assert!(!fnmatch("/home/o/addons/base/i18n", "*/data/*"));
    }

    #[test]
    fn test_translation_reader_push_and_rows() {
        // push_translation filters meaningless terms (is_meaningful_term)
        let cr = odoo::sql_db::Cursor::detached("test");
        let mut reader = TranslationReader::with_registry(cr, None, test_registry()).unwrap();
        assert!(!reader.is_truthy(), "__bool__ on an empty reader");
        reader.push_translation(
            "base",
            "model",
            "res.partner,name",
            Value::from("base.main"),
            "123",
            None,
            None,
            Some("123".to_string()),
        );
        assert!(!reader.is_truthy(), "purely numeric terms are dropped");
        reader.push_translation(
            "base",
            "model",
            "res.partner,name",
            Value::from("base.main"),
            "Partner",
            Some(vec!["c1".to_string()]),
            Some(Value::Int(7)),
            Some("Partenaire".to_string()),
        );
        assert!(reader.is_truthy());
        let rows = reader.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].module, "base");
        assert_eq!(rows[0].type_, "model");
        assert_eq!(rows[0].name, "res.partner,name");
        assert_eq!(rows[0].res_id, Value::from("base.main"));
        assert_eq!(rows[0].src, "Partner");
        assert_eq!(rows[0].trad, "Partenaire");
        assert_eq!(rows[0].comments, vec!["c1".to_string()]);
    }
}
