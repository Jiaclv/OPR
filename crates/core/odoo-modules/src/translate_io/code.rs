//! Port of the code-translations side of `odoo/tools/translate.py` (unit:
//! modules-translate-io): `get_translations_for_references`
//! (translate.py:2469), `CodeTranslations` (translate.py:2603) and
//! `_get_translation_upgrade_queries` (translate.py:2671).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read as _;
use std::sync::Mutex;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::bytes::Regex;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::fields::{FieldArgs, FieldDef, TranslateSpec};
use odoo_orm::registry::Registry;
use odoo_tools::misc;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

use super::{
    get_po_paths, translation_file_reader, TranslationEntry, TranslationSource,
    PYTHON_TRANSLATION_COMMENT, JAVASCRIPT_TRANSLATION_COMMENT,
};

/// `CHARSET_REGEX` (translate.py:2466).
static CHARSET_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"Content-Type:[^\n]+charset=([\w_\-:\.]+)").unwrap());

/// `get_translations_for_references` (translate.py:2469): a faster extractor
/// of translations for the given references from a PO file.
///
/// The references should be location strings to look for in PO entries
/// (comments starting with `#:`).
///
/// We use a single-pass approach to read the file in binary mode, locate the
/// relevant entries, and parse only these entries in one go (with the port's
/// PO reader standing in for `polib`).
///
/// Since we parse the file manually, we have two requirements:
/// 1. The PO file should be well-formed (valid after `msgcat file.po`).
/// 2. Each entry must be separated by at least two consecutive newlines.
///
/// :param po_path: path to the PO file.
/// :param references: list of reference strings to look for.
/// :return: dictionary mapping references to a dictionary mapping msgid to
///          msgstr.
pub fn get_translations_for_references(
    po_path: &str,
    references: &[String],
) -> OdooResult<IndexMap<String, IndexMap<String, String>>> {
    let normalized_references: BTreeSet<&str> = references
        .iter()
        .map(|reference| reference.trim())
        .filter(|reference| !reference.is_empty())
        .collect();
    if normalized_references.is_empty() {
        return Ok(IndexMap::new());
    }

    // with file_open(po_path, 'rb') as po_file: data = po_file.read()
    // except FileNotFoundError: return {}
    let data = match misc::file_open(po_path, "rb", &[], &[]) {
        Ok(mut po_file) => {
            let mut data = Vec::new();
            po_file.read_to_end(&mut data)?;
            data
        }
        Err(err) if super::is_file_not_found(&err) => return Ok(IndexMap::new()),
        Err(err) => return Err(err),
    };

    if data.is_empty() {
        return Ok(IndexMap::new());
    }

    // Normalize line endings to LF for consistent processing
    // (`data.replace(b'\r\n', b'\n')`).
    let data: Vec<u8> = replace_bytes(&data, b"\r\n", b"\n");

    // Find the header entry and extract the encoding if present (see the
    // layout sketch in the Python source).
    let Some(header_start_pos) = find(&data, b"msgid \"\"\nmsgstr \"\"", 0) else {
        return Ok(IndexMap::new());
    };
    let Some(header_end_pos) = find(&data, b"\n\n", header_start_pos) else {
        return Ok(IndexMap::new());
    };

    let header_bytes = &data[0..header_end_pos];
    let encoding = CHARSET_REGEX
        .captures_at(&header_bytes, 0)
        .and_then(|captures| captures.get(1))
        .map(|charset| String::from_utf8_lossy(charset.as_bytes()).into_owned())
        .unwrap_or_else(|| "utf-8".to_string());

    // Store the entries to concatenate later. The first entry is the header.
    let mut entries: Vec<&[u8]> = vec![header_bytes];

    let encoded_references: BTreeSet<&[u8]> = normalized_references
        .iter()
        .map(|reference| reference.as_bytes())
        .collect();
    let mut matched_entry_positions: HashSet<usize> = HashSet::new();
    let nl_hash_colon = b"\n#:";
    let nl_hash_colon_len = 3;
    let mut search_start_pos = header_end_pos;

    loop {
        let Some(position) = find(&data, nl_hash_colon, search_start_pos) else { break };

        let line_end_pos = find(&data, b"\n", position + nl_hash_colon_len).unwrap_or(data.len());
        let line_bytes = &data[position + nl_hash_colon_len..line_end_pos];
        let refs_on_line: BTreeSet<&[u8]> = line_bytes.split(|c| *c == b' ' || *c == b'\t').collect();

        if encoded_references.intersection(&refs_on_line).next().is_some() {
            // We found a line with at least one reference we need. Find the
            // entry boundaries (see the layout sketch in the Python source).
            let entry_start_pos = rfind(&data, b"\n\n", header_end_pos, position);
            let entry_start_pos = match entry_start_pos {
                Some(pos) => pos + 2,
                None => header_end_pos,
            };

            if !matched_entry_positions.contains(&entry_start_pos) {
                // This entry has not been added to `entries` yet
                matched_entry_positions.insert(entry_start_pos);

                let entry_end_pos = find(&data, b"\n\n", position).unwrap_or(data.len());

                entries.push(&data[entry_start_pos..entry_end_pos]);

                search_start_pos = entry_end_pos;
                continue;
            }
        }

        search_start_pos = line_end_pos;
    }

    if entries.len() == 1 {
        return Ok(IndexMap::new());
    }

    // Parse all entries in a single polib call.
    let mut joined = entries.join(&b"\n\n"[..]);
    let text = if matches!(encoding.to_ascii_lowercase().as_str(), "utf-8" | "utf8" | "ascii") {
        String::from_utf8_lossy(&joined).into_owned()
    } else {
        // the tree only ships UTF-8 PO files; other charsets (the encoding
        // was detected from the header) would need the matching codec
        let encoding = encoding.clone();
        let _ = &mut joined;
        return Err(OdooError::internal(format!(
            "unsupported PO charset {encoding:?} in get_translations_for_references"
        )));
    };
    let filtered_po = super::po::PoFile::parse(&text)?;

    let mut translations: IndexMap<String, IndexMap<String, String>> = IndexMap::new();

    for entry in &filtered_po.entries {
        for (occ_path, occ_line) in &entry.occurrences {
            let occ_str = if occ_line.is_empty() { occ_path.clone() } else { format!("{occ_path}:{occ_line}") };
            if normalized_references.contains(occ_str.as_str())
                && !entry.msgstr.is_empty()
                && !entry.msgid.is_empty()
            {
                translations.entry(occ_str).or_default().insert(entry.msgid.clone(), entry.msgstr.clone());
            }
        }
    }

    Ok(translations)
}

/// `bytes.replace(data, old, new)`.
fn replace_bytes(data: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
    if old.is_empty() {
        return data.to_vec();
    }
    let mut out = Vec::with_capacity(data.len());
    let mut rest = data;
    while let Some(position) = find(rest, old, 0) {
        out.extend_from_slice(&rest[..position]);
        out.extend_from_slice(new);
        rest = &rest[position + old.len()..];
    }
    out.extend_from_slice(rest);
    out
}

/// `bytes.find(haystack, needle, start)`.
fn find(data: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    if start > data.len() {
        return None;
    }
    data[start..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|position| position + start)
}

/// `bytes.rfind(needle, start, end)`.
fn rfind(data: &[u8], needle: &[u8], start: usize, end: usize) -> Option<usize> {
    let end = end.min(data.len());
    if start > end || needle.len() > end.saturating_sub(start) {
        return None;
    }
    data[start..end]
        .windows(needle.len())
        .rposition(|window| window == needle)
        .map(|position| position + start)
}

/// `CodeTranslations` (translate.py:2603): the code translations of the
/// modules, read from the `.po` files and cached.
///
/// The Python class caches per instance and `code_translations` is a module
/// global; the port keeps one global instance with mutex-protected caches
/// (Python's dict updates are equally unprotected against threads).
#[derive(Default)]
pub struct CodeTranslations {
    /// `{(module_name, lang): {src: value}}` â€” `self.python_translations`.
    python_translations:
        Mutex<HashMap<(String, String), IndexMap<String, String>>>,
    /// `{(module_name, lang): {'messages': tuple({'id': src, 'string':
    /// value})}}` â€” `self.web_translations`.
    web_translations: Mutex<HashMap<(String, String), Value>>,
}

impl CodeTranslations {
    /// `_read_code_translations_file(fileobj, filter_func)` (translate.py:2611):
    /// read and return code translations from fileobj with filter filter_func.
    ///
    /// :param filter_func: a filter function to drop unnecessary code
    ///                     translations
    ///
    /// current, we assume the fileobj is from the source code, which only
    /// contains the translation for the current module; don't use it in the
    /// import logic
    pub fn read_code_translations_file(
        fileobj: TranslationSource<'_>,
        filter_func: &dyn Fn(&TranslationEntry) -> bool,
    ) -> OdooResult<IndexMap<String, String>> {
        let mut translations = IndexMap::new();
        // fileobj.seek(0): the port holds the content already
        let reader = translation_file_reader(fileobj, "po", None)?;
        for row in reader {
            let row = row?;
            if row.get("type") == Some("code")
                && row.get("src").map_or(false, |src| !src.is_empty())
                && filter_func(&row)
            {
                translations
                    .insert(row.src.clone().unwrap_or_default(), row.value.clone().unwrap_or_default());
            }
        }
        Ok(translations)
    }

    /// `_get_code_translations(module_name, lang, filter_func)`
    /// (translate.py:2627).
    pub fn get_code_translations(
        module_name: &str,
        lang: &str,
        filter_func: &dyn Fn(&TranslationEntry) -> bool,
    ) -> IndexMap<String, String> {
        let po_paths = get_po_paths(module_name, lang);
        let mut translations = IndexMap::new();
        for po_path in po_paths {
            match misc::file_open(&po_path, "rb", &[], &[]) {
                Ok(mut fileobj) => {
                    let mut content = Vec::new();
                    if fileobj.read_to_end(&mut content).is_err() {
                        continue;
                    }
                    let Ok(p) = Self::read_code_translations_file(
                        TranslationSource::named(po_path.clone(), content),
                        filter_func,
                    ) else {
                        continue;
                    };
                    translations.extend(p);
                }
                // except IOError
                Err(err) => {
                    // iso_lang = get_iso_codes(lang)
                    let iso_lang = crate::translate::get_iso_codes(lang);
                    let filename = format!(
                        "[lang: {}][format: {}]",
                        if iso_lang.is_empty() { "new" } else { &iso_lang },
                        "po"
                    );
                    log::error!("couldn't read translation file {filename}: {err}");
                }
            }
        }
        translations
    }

    /// `_load_python_translations(module_name, lang)` (translate.py:2641).
    pub fn load_python_translations(&self, module_name: &str, lang: &str) {
        let filter_func = |row: &TranslationEntry| {
            row.get("value").map_or(false, |value| !value.is_empty())
                && row.get("comments").map_or(false, |comments| {
                    comments.contains(PYTHON_TRANSLATION_COMMENT)
                })
        };
        let translations =
            Self::get_code_translations(module_name, lang, &filter_func);
        self.python_translations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert((module_name.to_string(), lang.to_string()), translations);
    }

    /// `_load_web_translations(module_name, lang)` (translate.py:2647).
    pub fn load_web_translations(&self, module_name: &str, lang: &str) {
        let filter_func = |row: &TranslationEntry| {
            row.get("value").map_or(false, |value| !value.is_empty())
                && row.get("comments").map_or(false, |comments| {
                    comments.contains(JAVASCRIPT_TRANSLATION_COMMENT)
                })
        };
        let translations =
            Self::get_code_translations(module_name, lang, &filter_func);
        // frozendict({'messages': tuple(frozendict({'id': src, 'string':
        // value})) for ...})
        let messages: Vec<Value> = translations
            .into_iter()
            .map(|(src, value)| {
                Value::Object(
                    [("id".to_string(), Value::from(src)), ("string".to_string(), Value::from(value))]
                        .into_iter()
                        .collect(),
                )
            })
            .collect();
        let web = Value::Object(
            [("messages".to_string(), Value::Array(messages))].into_iter().collect(),
        );
        self.web_translations
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert((module_name.to_string(), lang.to_string()), web);
    }

    /// `get_python_translations(module_name, lang)` (translate.py:2657):
    /// `{src: value}`.
    pub fn get_python_translations(
        &self,
        module_name: &str,
        lang: &str,
    ) -> OdooResult<IndexMap<String, String>> {
        {
            let guard = self.python_translations.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(translations) = guard.get(&(module_name.to_string(), lang.to_string())) {
                return Ok(translations.clone());
            }
        }
        self.load_python_translations(module_name, lang);
        Ok(self
            .python_translations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&(module_name.to_string(), lang.to_string()))
            .cloned()
            .unwrap_or_default())
    }

    /// `get_web_translations(module_name, lang)` (translate.py:2662):
    /// `{'messages': [{'id': src, 'string': value}, ...]}`.
    pub fn get_web_translations(&self, module_name: &str, lang: &str) -> OdooResult<Value> {
        {
            let guard = self.web_translations.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(translations) = guard.get(&(module_name.to_string(), lang.to_string())) {
                return Ok(translations.clone());
            }
        }
        self.load_web_translations(module_name, lang);
        Ok(self
            .web_translations
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&(module_name.to_string(), lang.to_string()))
            .cloned()
            .unwrap_or(Value::Object(Object::new())))
    }
}

/// `code_translations = CodeTranslations()` (translate.py:2668): the global
/// instance.
pub fn code_translations() -> &'static CodeTranslations {
    static CODE_TRANSLATIONS: Lazy<CodeTranslations> = Lazy::new(CodeTranslations::default);
    &CODE_TRANSLATIONS
}

/// `field.translate is True`.
fn translate_is_true(field: &FieldDef) -> bool {
    match &field.args {
        FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => {
            matches!(translate, Some(TranslateSpec::Bool(true)))
        }
        _ => false,
    }
}

/// `callable(field.translate)`.
fn translate_is_callable(field: &FieldDef) -> bool {
    match &field.args {
        FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => {
            matches!(translate, Some(TranslateSpec::Callable(_)))
        }
        _ => false,
    }
}

/// `_get_translation_upgrade_queries` (translate.py:2671): return a pair of
/// lists `migrate_queries, cleanup_queries` of SQL queries. The queries in
/// `migrate_queries` do migrate the data from table `_ir_translation` to the
/// corresponding field's column, while the queries in `cleanup_queries`
/// remove the corresponding data from table `_ir_translation`.
///
/// `Registry(cr.dbname)[field.model_name]` resolves the composed model of the
/// field; the query building itself is [`translation_upgrade_queries_for`].
pub async fn _get_translation_upgrade_queries(
    cr: &Cursor,
    field: &FieldDef,
) -> OdooResult<(Vec<String>, Vec<String>)> {
    // from odoo.modules.registry import Registry
    // Model = Registry(cr.dbname)[field.model_name]
    let registry = Registry::get_or_new(cr.dbname())?;
    let model = registry.get_model(&field.model_name)?;
    translation_upgrade_queries_for(cr, &model.name, &model.table(), field).await
}

    /// The body of [`_get_translation_upgrade_queries`], with the model name and
    /// table given explicitly (the unit tests inject them while
    /// `Registry::get_or_new` still belongs to unit orm-registry).
    async fn translation_upgrade_queries_for(
    cr: &Cursor,
    model_name: &str,
    model_table: &str,
    field: &FieldDef,
) -> OdooResult<(Vec<String>, Vec<String>)> {
    let translation_name = format!("{},{}", field.model_name, field.name);
    let mut migrate_queries: Vec<String> = Vec::new();
    let mut cleanup_queries: Vec<String> = Vec::new();

    // if field.translate is True
    if translate_is_true(field) {
        let emtpy_src = "'{\"en_US\": \"\"}'::jsonb";
        let query = format!(
            r#"
            WITH t AS (
                SELECT it.res_id as res_id, jsonb_object_agg(it.lang, it.value) AS value, bool_or(imd.noupdate) AS noupdate
                  FROM _ir_translation it
             LEFT JOIN ir_model_data imd
                    ON imd.model = %s AND imd.res_id = it.res_id AND imd.module != '__export__'
                 WHERE it.type = 'model' AND it.name = %s AND it.state = 'translated'
              GROUP BY it.res_id
            )
            UPDATE {model_table} m
               SET "{}" = CASE WHEN m."{}" IS NULL THEN {emtpy_src} || t.value
                                         WHEN t.noupdate IS FALSE THEN t.value || m."{}"
                                         ELSE m."{}" || t.value
                                     END
              FROM t
             WHERE t.res_id = m.id
        "#,
            field.name, field.name, field.name, field.name,
        );
        // cr.mogrify(query, [Model._name, translation_name])
        migrate_queries.push(cr.mogrify(
            &query,
            &[Value::from(model_name), Value::from(translation_name.as_str())],
        )?);

        let query =
            "DELETE FROM _ir_translation WHERE type = 'model' AND state = 'translated' AND name = %s";
        cleanup_queries.push(cr.mogrify(&query, &[Value::from(translation_name.as_str())])?);
    }

    // upgrade model_terms translation: one update per field per record
    if translate_is_callable(field) {
        cr.execute("SELECT code FROM res_lang WHERE active IS TRUE", &[]).await?;
        let languages: HashSet<String> = cr
            .fetchall()
            .await?
            .into_iter()
            .filter_map(|mut row| row.drain(..).next())
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect();
        let field_name_sql = SQL::identifier_sub("m", &field.name)?;
        let table_sql = SQL::identifier(model_table)?;
        let mut query = SQL::format(
            r#"
            SELECT t.res_id, %s, t.value, t.noupdate
              FROM t
              JOIN %s m ON t.res_id = m.id
        "#,
            [SqlArg::Sql(field_name_sql.clone()), SqlArg::Sql(table_sql.clone())],
        )?;
        if translation_name == "ir.ui.view,arch_db" {
            cr.execute(
                "SELECT id from ir_module_module WHERE name = 'website' AND state='installed'",
                &[],
            )
            .await?;
            if cr.fetchone().await?.is_some() {
                query = SQL::format(
                    r#"
                    SELECT t.res_id, %s, t.value, t.noupdate, l.code
                      FROM t
                      JOIN %s m ON t.res_id = m.id
                      JOIN website w ON m.website_id = w.id
                      JOIN res_lang l ON w.default_lang_id = l.id
                    UNION
                    SELECT t.res_id, %s, t.value, t.noupdate, 'en_US'
                      FROM t
                      JOIN %s m ON t.res_id = m.id
                     WHERE m.website_id IS NULL
                "#,
                    [
                        SqlArg::Sql(field_name_sql.clone()),
                        SqlArg::Sql(table_sql.clone()),
                        SqlArg::Sql(field_name_sql.clone()),
                        SqlArg::Sql(table_sql.clone()),
                    ],
                )?;
            }
        }
        let outer = SQL::format(
            r#"
            WITH t0 AS (
                -- aggregate translations by source term --
                SELECT res_id, lang, jsonb_object_agg(src, value) AS value
                  FROM _ir_translation
                 WHERE type = 'model_terms' AND name = %s AND state = 'translated'
              GROUP BY res_id, lang
            ),
            t AS (
                -- aggregate translations by lang --
                SELECT t0.res_id AS res_id, jsonb_object_agg(t0.lang, t0.value) AS value, bool_or(imd.noupdate) AS noupdate
                  FROM t0
             LEFT JOIN ir_model_data imd
                    ON imd.model = %s AND imd.res_id = t0.res_id
              GROUP BY t0.res_id
            ) %s"#,
            [
                SqlArg::Value(Value::from(translation_name.as_str())),
                SqlArg::Value(Value::from(model_name)),
                SqlArg::Sql(query),
            ],
        )?;
        cr.execute_sql(&outer).await?;
        // field.translate — resolved once for all rows (the same callable)
        let translate = super::field_translate_func(field);
        for row in cr.fetchall().await? {
            let mut row = row.into_iter();
            // for id_, new_translations, translations, noupdate, *extra in
            // cr.fetchall()
            let id_ = row.next().and_then(|value| value.to_i64());
            let new_translations = row.next();
            let translations = row.next();
            let noupdate = row.next().and_then(|value| value.as_bool());
            let extra: Vec<Value> = row.collect();
            let (Some(id_), Some(new_translations), Some(translations), Some(noupdate)) =
                (id_, new_translations, translations, noupdate)
            else {
                return Err(OdooError::internal("bad row in the translation upgrade query"));
            };
            if new_translations.is_null() || !new_translations.is_truthy() {
                continue;
            }
            // new_translations contains translations updated from the latest
            // po files
            let mut new_translations = new_translations
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("bad jsonb value in the upgrade query"))?;
            // src_value = new_translations.pop('en_US')
            let Some(src_value) = new_translations.shift_remove("en_US") else {
                return Err(OdooError::internal("KeyError: 'en_US' in the aggregated translations"));
            };
            let src_value_str = src_value.as_str().ok_or_else(|| {
                OdooError::internal("the en_US value of the upgrade query is not a string")
            })?;
            let src_terms =
                crate::translate::stored::ParsedTranslation::new(&translate, src_value_str)?.terms;
            let mut translations = translations
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("bad jsonb value in the upgrade query"))?;
            for (lang, dst_value) in &new_translations {
                // terms_mapping = translations.setdefault(lang, {})
                let dst_str = dst_value.as_str().ok_or_else(|| {
                    OdooError::internal("a translation value of the upgrade query is not a string")
                })?;
                let dst_terms =
                    crate::translate::stored::ParsedTranslation::new(&translate, dst_str)?.terms;
                let terms_mapping = translations
                    .entry(lang.clone())
                    .or_insert_with(|| Value::Object(Object::new()));
                let Value::Object(terms_mapping) = terms_mapping else {
                    return Err(OdooError::internal("bad jsonb value in the upgrade query"));
                };
                for (src_term, dst_term) in src_terms.iter().zip(dst_terms.iter()) {
                    if src_term == dst_term || noupdate {
                        terms_mapping
                            .entry(src_term.clone())
                            .or_insert_with(|| Value::from(dst_term.as_str()));
                    } else {
                        terms_mapping.insert(src_term.clone(), Value::from(dst_term.as_str()));
                    }
                }
            }
            // new_values = {
            //     lang: field.translate(terms_mapping.get, src_value)
            //     for lang, terms_mapping in translations.items()
            // }
            let none_callback = |term: &str| -> Option<String> {
                let _ = term;
                None
            };
            let mut new_values: IndexMap<String, Value> = IndexMap::new();
            for (lang, terms_mapping) in &translations {
                let Value::Object(mapping) = terms_mapping else {
                    return Err(OdooError::internal("bad jsonb value in the upgrade query"));
                };
                // field.translate(terms_mapping.get, src_value)
                let translated = (translate.func)(
                    &|term: &str| -> Option<String> {
                        mapping.get(term).and_then(Value::as_str).map(str::to_string)
                    },
                    &src_value,
                )?;
                new_values.insert(lang.clone(), translated);
            }
            if !new_values.contains_key("en_US") {
                let translated = (translate.func)(&none_callback, &src_value)?;
                new_values.insert("en_US".to_string(), translated);
            }
            if let Some(extra_lang) = extra.first() {
                let extra_lang = extra_lang.as_str().unwrap_or_default();
                if !extra_lang.is_empty() && !new_values.contains_key(extra_lang) {
                    let translated = (translate.func)(&none_callback, &src_value)?;
                    new_values.insert(extra_lang.to_string(), translated);
                }
            } else {
                // missing_languages = languages - set(translations)
                let missing_languages: Vec<&String> = languages
                    .iter()
                    .filter(|lang| !translations.contains_key(*lang))
                    .collect();
                if !missing_languages.is_empty() {
                    let stripped = (translate.func)(&none_callback, &src_value)?;
                    let mut sorted = missing_languages;
                    sorted.sort();
                    for lang in sorted {
                        new_values.insert(lang.clone(), stripped.clone());
                    }
                }
            }
            let query = format!(
                "UPDATE \"{}\" SET \"{}\" = %s WHERE id = %s",
                model_table, field.name
            );
            migrate_queries.push(cr.mogrify(&query, &[Value::Object(new_values), Value::Int(id_)])?);
        }

        let query =
            "DELETE FROM _ir_translation WHERE type = 'model_terms' AND state = 'translated' AND name = %s";
        cleanup_queries.push(cr.mogrify(&query, &[Value::from(translation_name.as_str())])?);
    }

    Ok((migrate_queries, cleanup_queries))
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A small PO file in the shape the tree ships (references, header with
    /// charset, separated entries).
    const PO_CONTENT: &str = "# Translation of Odoo Server.\n\
msgid \"\"\n\
msgstr \"\"\n\
\"Project-Id-Version: Odoo Server 20.0\\n\"\n\
\"Content-Type: text/plain; charset=UTF-8\\n\"\n\
\"Plural-Forms: \\n\"\n\
\n\
#. module: base\n\
#: model:res.partner,name:base.main_partner model:res.company,name:base.main_company\n\
msgid \"Partner\"\n\
msgstr \"Partenaire\"\n\
\n\
#. module: base\n\
#: model:res.partner,comment:base.main_partner\n\
msgid \"Comment\"\n\
msgstr \"\"\n";

    fn po_file(dir: &tempfile::TempDir) -> String {
        let path = dir.path().join("fr.po");
        std::fs::write(&path, PO_CONTENT).unwrap();
        path.to_string_lossy().replace('\\', "/")
    }

    /// A temp directory the `file_open` of the port accepts: the addon paths
    /// of the test run reduce to the crate directory (`config.root_path`),
    /// and absolute files must live under one of them.
    fn po_dir() -> tempfile::TempDir {
        tempfile::tempdir_in(std::env::current_dir().unwrap()).unwrap()
    }

    #[test]
    fn test_get_translations_for_references() {
        let dir = po_dir();
        let po_path = po_file(&dir);
        let translations = get_translations_for_references(
            &po_path,
            &["model:res.partner,name:base.main_partner".to_string()],
        )
        .unwrap();
        assert_eq!(translations.len(), 1);
        assert_eq!(
            translations["model:res.partner,name:base.main_partner"]["Partner"],
            "Partenaire"
        );
        // untranslated entries (empty msgstr) are not returned
        let translations = get_translations_for_references(
            &po_path,
            &["model:res.partner,comment:base.main_partner".to_string()],
        )
        .unwrap();
        assert!(translations.is_empty());
    }

    #[test]
    fn test_get_translations_for_references_edge_cases() {
        let dir = po_dir();
        let po_path = po_file(&dir);
        // no references: no work
        assert!(get_translations_for_references(&po_path, &[]).unwrap().is_empty());
        // unknown reference: empty
        assert!(get_translations_for_references(&po_path, &["nope".to_string()]).unwrap().is_empty());
        // missing file: empty (FileNotFoundError suppressed)
        assert!(
            get_translations_for_references("no/such/file.po", &["x".to_string()]).unwrap().is_empty()
        );
        // both references on the same `#:` line are matched
        let translations = get_translations_for_references(
            &po_path,
            &["model:res.company,name:base.main_company".to_string()],
        )
        .unwrap();
        assert_eq!(translations["model:res.company,name:base.main_company"]["Partner"], "Partenaire");
    }

    #[test]
    fn test_code_translations_cache() {
        // the caches fill on the first miss and are reused afterwards
        let code = CodeTranslations::default();
        let python = code.get_python_translations("myaddon", "fr_FR").unwrap();
        assert!(python.is_empty(), "no po files configured in the test run");
        let cached = code.get_python_translations("myaddon", "fr_FR").unwrap();
        assert_eq!(cached.len(), python.len());
        let web = code.get_web_translations("myaddon", "fr_FR").unwrap();
        assert!(web.get("messages").and_then(Value::as_array).is_some());
    }

    #[test]
    fn test_read_code_translations_file() {
        let source = TranslationSource::bytes(PO_CONTENT.as_bytes());
        let python_filter = |row: &TranslationEntry| {
            row.get("value").map_or(false, |value| !value.is_empty())
                && row.get("comments").map_or(false, |comments| {
                    comments.contains(PYTHON_TRANSLATION_COMMENT)
                })
        };
        let translations = CodeTranslations::read_code_translations_file(source, &python_filter).unwrap();
        // no odoo-python comment in this file: nothing passes the filter
        assert!(translations.is_empty());

        let content = "#. module: myaddon\n#. odoo-python\n#: code:addons/myaddon/models/x.py:0\nmsgid \"User\"\nmsgstr \"Utilisateur\"\n\n#. module: myaddon\n#: code:addons/myaddon/models/y.py:0\nmsgid \"Untranslated\"\nmsgstr \"\"\n";
        let translations = CodeTranslations::read_code_translations_file(
            TranslationSource::bytes(content.as_bytes()),
            &python_filter,
        )
        .unwrap();
        assert_eq!(translations.get("User").map(String::as_str), Some("Utilisateur"));
        assert!(!translations.contains_key("Untranslated"));
    }

    #[test]
    fn test_code_translations_web_shape() {
        let code = CodeTranslations::default();
        code.load_web_translations("myaddon", "fr_FR");
        // with no po files found, the messages tuple is empty but present
        let web = code.get_web_translations("myaddon", "fr_FR").unwrap();
        let messages = web.get("messages").and_then(Value::as_array).expect("messages key");
        assert!(messages.is_empty());
    }

    #[tokio::test]
    async fn test_get_translation_upgrade_queries_model_field() {
        // a whole-value translated field: the migration is a single UPDATE
        let cr = odoo::sql_db::Cursor::detached("upgrade");
        let mut field = odoo_orm::fields::FieldDef::char("name").translate(true);
        field.setup_attrs("res.test", "name");
        let (migrate, cleanup) =
            translation_upgrade_queries_for(&cr, "res.test", "res_test", &field).await.unwrap();
        assert_eq!(migrate.len(), 1);
        assert_eq!(cleanup.len(), 1);
        assert!(migrate[0].contains("WITH t AS ("));
        assert!(migrate[0].contains("UPDATE res_test m"));
        assert!(migrate[0].contains("'{\"en_US\": \"\"}'::jsonb || t.value"));
        assert!(migrate[0].contains("it.type = 'model' AND it.name = 'res.test,name'"));
        assert!(migrate[0].contains("imd.model = 'res.test'"));
        assert_eq!(
            cleanup[0],
            "DELETE FROM _ir_translation WHERE type = 'model' AND state = 'translated' AND name = 'res.test,name'"
        );
    }

    #[tokio::test]
    async fn test_get_translation_upgrade_queries_untranslated_field() {
        let cr = odoo::sql_db::Cursor::detached("upgrade");
        let mut field = odoo_orm::fields::FieldDef::char("ref");
        field.setup_attrs("res.test", "ref");
        let (migrate, cleanup) =
            translation_upgrade_queries_for(&cr, "res.test", "res_test", &field).await.unwrap();
        assert!(migrate.is_empty());
        assert!(cleanup.is_empty());
    }
}
