//! Port of `odoo/tools/translate.py` lines 1253-2784 (unit: modules-translate-io):
//! the translation **file** side — reading/writing `.po` and `.csv` translation
//! files, exporting (`trans_export`, `TranslationModuleReader`), importing
//! (`TranslationImporter`), code translations (`CodeTranslations`) and the
//! language/locale helpers.
//!
//! The first half of the Python file (lines 1-1248: `xml_translate`,
//! `StoredTranslations`, `get_translation`, ...) is the `crate::translate`
//! module (unit modules-translate); the constants shared by both halves are
//! defined there and re-exported below.
//!
//! Submodules (the Python file is long, cut by topic):
//! - [`csv`]: `CSVFileReader`, `CSVDataFileReader`, `CSVFileWriter`
//! - [`xml`]: `XMLDataFileReader`, `_extract_translatable_qweb_terms`,
//!   `babel_extract_qweb`, `extract_formula_terms`, `extract_spreadsheet_terms`
//! - [`po`]: the PO reader/writer (Python uses the third-party `polib`, which
//!   has no Rust equivalent — this is a minimal but faithful PO parser/printer
//!   covering the syntax Odoo reads and writes), `PoFileReader`,
//!   `PoFileWriter`, `TarFileWriter`
//! - [`export`]: `ImdInfo`, `TranslationReader`, `TranslationRecordReader`,
//!   `TranslationModuleReader`, `trans_export`, `trans_export_records`
//! - [`importer`]: `TranslationImporter`
//! - [`code`]: `CodeTranslations`, `get_translations_for_references`,
//!   `_get_translation_upgrade_queries`

#[path = "translate_io/csv.rs"]
pub mod csv;
#[path = "translate_io/xml.rs"]
pub mod xml;
#[path = "translate_io/po.rs"]
pub mod po;
#[path = "translate_io/babel.rs"]
pub mod babel;
#[path = "translate_io/export.rs"]
pub mod export;
#[path = "translate_io/importer.rs"]
pub mod importer;
#[path = "translate_io/code.rs"]
pub mod code;

use std::io::Write;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldDef, FieldType};
use odoo_orm::registry::Registry;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_tools::misc;

use crate::convert::ret_records;

pub use csv::{CSVDataFileReader, CSVFileReader, CSVFileWriter};
pub use po::{PoFile, PoFileReader, PoFileWriter, TarFileWriter};
pub use xml::{XMLDataFileReader};

// ---------------------------------------------------------------------------
// constants — the first half of the Python file owns them: the single
// definitions live in `crate::translate` / `crate::translate::terms` and are
// re-exported here for the translation-file half
// ---------------------------------------------------------------------------

pub use crate::translate::terms::{
    is_translatable_attrib, NON_EXPORTED_TRANSLATED_ATTRS, OWL_TRANSLATED_ATTRS, SKIPPED_ELEMENTS,
    TRANSLATED_ATTRS,
};
pub use crate::translate::{
    is_exporting_terms, set_exporting_terms, JAVASCRIPT_TRANSLATION_COMMENT, PYTHON_TRANSLATION_COMMENT,
};

// ---------------------------------------------------------------------------
// quote / unquote / parse_xmlid
// ---------------------------------------------------------------------------

/// `quote` (translate.py:1255): returns quoted PO term string, with special PO
/// characters escaped.
pub fn quote(s: &str) -> String {
    assert!(
        !s.contains(r"\n"),
        "Translation terms may not include escaped newlines ('\\n'), please use only literal newlines! (in '{s}')"
    );
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n\"\n\"")
    )
}

/// `re_escaped_char` (translate.py:1262) and `_sub_replacement`
/// (translate.py:1265), folded into [`unquote`]: `\\n` and `\\t` are replaced
/// by their character, every other escaped character by itself.
pub fn unquote(s: &str) -> String {
    // str[1:-1]: drop the surrounding quotes
    let inner = &s[1..s.len().saturating_sub(1)];
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                // re_escaped_replacements = {'n': '\n', 't': '\t'}; any other
                // escaped char stands for itself (`.get(group, group)`)
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `parse_xmlid` (translate.py:1273): split `module.name` once, falling back
/// to `default_module`.
pub fn parse_xmlid(xmlid: &str, default_module: &str) -> (String, String) {
    let mut split_id = xmlid.splitn(2, '.');
    let first = split_id.next().unwrap_or("");
    match split_id.next() {
        Some(name) => (first.to_string(), name.to_string()),
        None => (default_module.to_string(), first.to_string()),
    }
}

// ---------------------------------------------------------------------------
// is_meaningful_term
// ---------------------------------------------------------------------------

/// `is_meaningful_term` (translate.py:1636): returns true if the given term is
/// a meaningful translation term that should be exported.
///
/// This is used to filter out terms that are unlikely to be translated, such
/// as purely numeric strings, punctuation, or empty strings.
pub fn is_meaningful_term(term: &str) -> bool {
    !term.is_empty() && term.trim().chars().any(|c| c.is_alphabetic())
}

// ---------------------------------------------------------------------------
// the translate callable of a field
// ---------------------------------------------------------------------------

/// The `TranslateFunc` of a field whose `translate` is callable: what Python
/// stores on `field.translate`. The port's `TranslateSpec::Callable` keeps an
/// opaque closure, so the concrete translate function is resolved from the
/// field type, the way the Python setup derives it: an `Html` field gets
/// `html_translate` (`fields_textual.py:644` turns a `translate=True` Html
/// field that sanitizes into `html_translate`), every other textual field the
/// `xml_translate` the declarations pass (`ir_ui_view.py:171` and the other
/// model_terms fields).
///
/// Fields whose `translate` is not callable must not call this (Python would
/// not either: the callers check `callable(field.translate)` first).
pub(crate) fn field_translate_func(field: &FieldDef) -> crate::translate::TranslateFunc {
    if matches!(field.ty, FieldType::Html) {
        crate::translate::TranslateFunc::html()
    } else {
        crate::translate::TranslateFunc::xml()
    }
}

// ---------------------------------------------------------------------------
// locales and languages
// ---------------------------------------------------------------------------
/// `locale._build_localename((lang, enc))` (pure data in Python): the
/// `language.encoding` form, or the bare language when the encoding is empty.
fn build_localename(lang: &str, enc: Option<&str>) -> String {
    match enc {
        Some(enc) if !enc.is_empty() => format!("{lang}.{enc}"),
        _ => lang.to_string(),
    }
}

/// `get_locales(lang)` (translate.py:2378): the locale names to try for
/// `lang`.
///
/// Deviations from the Python source (see the status file): the C `locale`
/// module has no Rust equivalent, so `locale.normalize` is dropped (the
/// built names are yielded unnormalized), `locale.getpreferredencoding()` is
/// replaced by the UTF-8 variant only, and the `lang=None` form (the current
/// C locale of the process, only used by `resetlocale`) is dropped — the Rust
/// server never sets the C locale, so `resetlocale` has nothing to restore.
pub fn get_locales(lang: &str) -> Vec<String> {
    let process = |enc: &str| -> Vec<String> {
        let ln = build_localename(lang, Some(enc));
        // locale.normalize(ln) would follow here when it differs
        vec![ln]
    };

    let mut locales = Vec::new();
    locales.extend(process("utf8"));
    // locale.getpreferredencoding() and its alias mapping ('latin1' ->
    // 'latin9', ...) have no Rust equivalent; see the deviation note above.
    locales.push(lang.to_string());
    locales
}

/// `load_language` (translate.py:2415): loads a translation terms for a
/// language.
///
/// Used mainly to automate language loading at db initialization.
///
/// # Arguments
///
/// * `cr`: the cursor
/// * `lang`: language ISO code with optional underscore (`_`) and l10n flavor
///   (ex: 'fr', 'fr_BE', but not 'fr-BE')
pub async fn load_language(cr: &Cursor, lang: &str) -> OdooResult<()> {
    let registry = Registry::get_or_new(cr.dbname())?;
    let env = Environment::new(cr.clone(), SUPERUSER_ID, Object::new(), true, registry)?;
    // lang_ids = env['res.lang'].with_context(active_test=False).search([('code', '=', lang)]).ids
    let mut active_test = Object::new();
    active_test.insert("active_test".into(), Value::from(false));
    let lang_records = ret_records(
        env.model("res.lang")
            .with_context(active_test)
            .call("search", &[v!([v!(["code", "=", lang])])], &Object::new())
            .await?,
    )?;
    let lang_ids = lang_records.int_ids()?;
    // installer = env['base.language.install'].create({'lang_ids': [(6, 0, lang_ids)]})
    let installer_vals = v!({
        "lang_ids": Value::Array(vec![Value::Tuple(vec![
            Value::Int(6),
            Value::Int(0),
            Value::Array(lang_ids.into_iter().map(Value::Int).collect()),
        ])]),
    });
    let installer = ret_records(
        env.model("base.language.install").call("create", &[installer_vals], &Object::new()).await?,
    )?;
    installer.call("lang_install", &[], &Object::new()).await?;
    Ok(())
}

/// `get_base_langs` (translate.py:2431): the base languages of `lang`.
pub fn get_base_langs(lang: &str) -> Vec<String> {
    let base_lang = lang.splitn(2, '_').next().unwrap_or(lang).to_string();
    let mut langs = vec![base_lang.clone()];
    // LAC (~non-peninsular) spanishes have a second base
    if base_lang == "es" && lang != "es_ES" && lang != "es_419" {
        langs.push("es_419".to_string());
    }
    // HK Chinese ~ Taiwan Chinese
    if lang == "zh_HK" {
        langs.push("zh_TW".to_string());
    }
    if lang != base_lang {
        langs.push(lang.to_string());
    }
    langs
}

/// `get_po_paths` (translate.py:2445): the `.po` paths of `module_name` for
/// `lang` that exist on disk (the Python generator suppresses the
/// `FileNotFoundError` of `file_path`).
pub fn get_po_paths(module_name: &str, lang: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for filename in get_base_langs(lang) {
        for dir_ in ["i18n", "i18n_extra"] {
            let path = format!("{module_name}/{dir_}/{filename}.po");
            match misc::file_path(&path, &[], &[], true) {
                Ok(found) => paths.push(found.to_string_lossy().into_owned()),
                // `with suppress(FileNotFoundError)`
                Err(err) if is_file_not_found(&err) => {}
                Err(_) => {}
            }
        }
    }
    paths
}

/// `except FileNotFoundError` on an `OdooError`: the ports of `file_path`
/// raise `"File not found: ..."`, the ones of `open()` carry the OS error in
/// the message (`os error 2`/`os error 3` on Windows, ENOENT `os error 2` on
/// Linux).
pub(crate) fn is_file_not_found(err: &OdooError) -> bool {
    let message = err.to_string();
    message.starts_with("File not found:")
        || message.contains("os error 2")
        || message.contains("os error 3")
}

/// `get_datafile_translation_path` (translate.py:2456): the `.xml`/`.csv`
/// data files of the module manifest.
pub fn get_datafile_translation_path(module_name: &str) -> OdooResult<Vec<String>> {
    // from odoo.modules import Manifest
    // manifest = Manifest.for_addon(module_name, display_warning=False) or {}
    let manifest = crate::module::manifest_for_addon(module_name, false)?;
    let mut paths = Vec::new();
    for data_type in ["data", "demo"] {
        let files: &[String] = match &manifest {
            Some(addon) => match data_type {
                "data" => &addon.manifest.data[..],
                _ => &addon.manifest.demo[..],
            },
            None => &[],
        };
        for path in files {
            if path.ends_with(".xml") || path.ends_with(".csv") {
                let found = misc::file_path(&format!("{module_name}/{path}"), &[], &[], true)?;
                paths.push(found.to_string_lossy().into_owned());
            }
        }
    }
    Ok(paths)
}

// ---------------------------------------------------------------------------
// translation entries
// ---------------------------------------------------------------------------

/// A translation file opened for reading: the full content (the Python readers
/// wrap the fileobj in a UTF-8 reader / `etree.parse` / `polib.pofile`; the
/// port buffers it) and the file name when known (`source.name`), used by
/// [`PoFileReader`] to find the `.pot` file and by [`CSVDataFileReader`] to
/// derive the model name.
#[derive(Debug, Clone)]
pub struct TranslationSource<'a> {
    /// The file path, when the source is a real file (`source.name`).
    pub name: Option<String>,
    /// The file content.
    pub content: std::borrow::Cow<'a, [u8]>,
}

impl<'a> TranslationSource<'a> {
    /// A source from bytes with no file name (an in-memory buffer).
    pub fn bytes(content: impl Into<std::borrow::Cow<'a, [u8]>>) -> TranslationSource<'a> {
        TranslationSource { name: None, content: content.into() }
    }

    /// A source from bytes and a file name.
    pub fn named(name: impl Into<String>, content: impl Into<std::borrow::Cow<'a, [u8]>>) -> TranslationSource<'a> {
        TranslationSource { name: Some(name.into()), content: content.into() }
    }

    /// The content decoded as UTF-8 (what `codecs.getreader('utf-8')` gives
    /// the CSV readers, and what `polib.pofile(source.read().decode())`
    /// decodes).
    pub fn utf8(&'a self) -> OdooResult<&'a str> {
        std::str::from_utf8(&self.content)
            .map_err(|err| OdooError::internal(format!("translation file {} is not valid UTF-8: {err}", self.display_name())))
    }

    /// `source.name` or `'<buffer>'` for messages.
    pub fn display_name(&self) -> &str {
        self.name.as_deref().unwrap_or("<buffer>")
    }
}

/// One row yielded by the translation file readers — a Python row dict with
/// the keys `type`, `imd_model`, `name`, `imd_name`, `res_id`, `lang`, `src`,
/// `value`, `comments` and `module` (`None` when the key is absent).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TranslationEntry {
    /// `row['type']`: `'model'`, `'model_terms'` or `'code'`.
    pub type_: Option<String>,
    /// `row['imd_model']`: the model of the translated record.
    pub imd_model: Option<String>,
    /// `row['name']`: `"model,field"` or the code file path.
    pub name: Option<String>,
    /// `row['imd_name']`: the xml id name (without module).
    pub imd_name: Option<String>,
    /// `row['res_id']`: a record id/line number for code translations.
    pub res_id: Option<Value>,
    /// `row['lang']`: the language code (data files).
    pub lang: Option<String>,
    /// `row['src']`: the source term.
    pub src: Option<String>,
    /// `row['value']`: the translated term.
    pub value: Option<String>,
    /// `row['comments']`: the entry comments (PO files).
    pub comments: Option<String>,
    /// `row['module']`: the module owning the term.
    pub module: Option<String>,
}

impl TranslationEntry {
    /// `row.get(key)`: the value of a column as a string, `None` when absent.
    pub fn get(&self, key: &str) -> Option<&str> {
        match key {
            "type" => self.type_.as_deref(),
            "imd_model" => self.imd_model.as_deref(),
            "name" => self.name.as_deref(),
            "imd_name" => self.imd_name.as_deref(),
            "res_id" => None, // a Value; use res_id()
            "lang" => self.lang.as_deref(),
            "src" => self.src.as_deref(),
            "value" => self.value.as_deref(),
            "comments" => self.comments.as_deref(),
            "module" => self.module.as_deref(),
            _ => None,
        }
    }

    /// `row['res_id']` when the CSV reader found a numeric id (or the PO line
    /// number of a code translation); `None` when the column is absent.
    pub fn res_id(&self) -> Option<Value> {
        self.res_id.clone()
    }
}

/// One row fed to the translation file writers — the 7-tuples
/// `(module, type, name, res_id, src, trad, comments)` of
/// `TranslationReader.__iter__` (the Python writer unpacks them positionally).
#[derive(Debug, Clone, PartialEq)]
pub struct ExportRow {
    pub module: String,
    pub type_: String,
    pub name: String,
    /// A record id/line number (code translations) or the xml name; `null`
    /// for the model/model_terms rows (`res_id: None`).
    pub res_id: Value,
    pub src: String,
    pub trad: String,
    /// The comments joined by the writers (`'\n'.join(comments)`).
    pub comments: Vec<String>,
}

// ---------------------------------------------------------------------------
// translation_file_reader
// ---------------------------------------------------------------------------

/// The readers of [`translation_file_reader`], iterating
/// `OdooResult<TranslationEntry>` rows (the Python iterators yield dicts and
/// raise mid-iteration on malformed rows).
pub enum TranslationFileReader {
    Csv(CSVFileReader),
    CsvData(CSVDataFileReader),
    Xml(XMLDataFileReader),
    Po(PoFileReader),
}

impl std::fmt::Debug for TranslationFileReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // the csv readers hold non-Debug writers; only the variant matters
        let name = match self {
            TranslationFileReader::Csv(_) => "Csv",
            TranslationFileReader::CsvData(_) => "CsvData",
            TranslationFileReader::Xml(_) => "Xml",
            TranslationFileReader::Po(_) => "Po",
        };
        write!(f, "TranslationFileReader::{name}")
    }
}

impl Iterator for TranslationFileReader {
    type Item = OdooResult<TranslationEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            TranslationFileReader::Csv(reader) => reader.next(),
            TranslationFileReader::CsvData(reader) => reader.next(),
            TranslationFileReader::Xml(reader) => reader.next(),
            TranslationFileReader::Po(reader) => reader.next(),
        }
    }
}

/// `translation_file_reader` (translate.py:1280): iterate over translation
/// file to return Odoo translation entries.
///
/// `source` is the (buffered) file content; `name` its path when known.
pub fn translation_file_reader<'a>(
    source: TranslationSource<'a>,
    fileformat: &str,
    module: Option<&str>,
) -> OdooResult<TranslationFileReader> {
    match fileformat {
        "csv" => {
            if let Some(module) = module {
                // if `module` is provided, we are reading a data file located
                // in that module
                return Ok(TranslationFileReader::CsvData(CSVDataFileReader::new(source, module)?));
            }
            Ok(TranslationFileReader::Csv(CSVFileReader::new(source)?))
        }
        "po" => Ok(TranslationFileReader::Po(PoFileReader::new(source)?)),
        "xml" => {
            let Some(module) = module else {
                // Python: `assert module` — AssertionError
                panic!("xml data file reader requires a module");
            };
            Ok(TranslationFileReader::Xml(XMLDataFileReader::new(source, module)?))
        }
        _ => {
            log::info!("Bad file format: {fileformat}");
            Err(OdooError::internal(format!("Bad file format: {fileformat}")))
        }
    }
}

// ---------------------------------------------------------------------------
// TranslationFileWriter
// ---------------------------------------------------------------------------

/// `TranslationFileWriter` (translate.py:1479): iterate over translation file
/// to return Odoo translation entries.
///
/// The target buffer is held by the writer (`self.buffer` / `self.writer` in
/// Python) and written by [`TranslationFileWriter::write_rows`].
pub enum TranslationFileWriter<'a> {
    Csv(CSVFileWriter<'a>),
    Po(PoFileWriter<'a>),
    Tar(TarFileWriter<'a>),
}

impl std::fmt::Debug for TranslationFileWriter<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // the writers hold non-Debug streams; only the variant matters
        let name = match self {
            TranslationFileWriter::Csv(_) => "Csv",
            TranslationFileWriter::Po(_) => "Po",
            TranslationFileWriter::Tar(_) => "Tar",
        };
        write!(f, "TranslationFileWriter::{name}")
    }
}

impl<'a> TranslationFileWriter<'a> {
    /// `TranslationFileWriter(target, fileformat, lang)`: build the writer
    /// for `fileformat` (`'csv'`, `'po'` or `'tgz'`).
    pub fn new(
        target: &'a mut dyn Write,
        fileformat: &str,
        lang: Option<&str>,
    ) -> OdooResult<TranslationFileWriter<'a>> {
        match fileformat {
            "csv" => Ok(TranslationFileWriter::Csv(CSVFileWriter::new(target))),
            "po" => Ok(TranslationFileWriter::Po(PoFileWriter::new(target, lang))),
            "tgz" => Ok(TranslationFileWriter::Tar(TarFileWriter::new(target, lang))),
            _ => Err(OdooError::user(format!(
                "Unrecognized extension: must be one of .csv, .po, or .tgz (received .{fileformat})."
            ))),
        }
    }

    /// `writer.write_rows(rows)`.
    pub fn write_rows(&mut self, rows: &[ExportRow]) -> OdooResult<()> {
        match self {
            TranslationFileWriter::Csv(writer) => writer.write_rows(rows),
            TranslationFileWriter::Po(writer) => writer.write_rows(rows),
            TranslationFileWriter::Tar(writer) => writer.write_rows(rows),
        }
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_quote() {
        assert_eq!(quote("Hello"), "\"Hello\"");
        assert_eq!(quote("Say \"hi\""), "\"Say \\\"hi\\\"\"");
        assert_eq!(quote("a\nb"), "\"a\\n\"\n\"b\"");
        assert_eq!(quote("back\\slash"), "\"back\\\\slash\"");
    }

    #[test]
    fn test_unquote() {
        assert_eq!(unquote("\"Hello\""), "Hello");
        assert_eq!(unquote("\"Say \\\"hi\\\"\""), "Say \"hi\"");
        // a wrapped term keeps the wrap seam (`"\n"` + newline): the Python
        // unquote is meant for the already-joined single string, where the PO
        // parser stripped the seams before (like polib does)
        assert_eq!(unquote("\"a\\n\"\n\"b\""), "a\n\"\n\"b");
        assert_eq!(unquote("\"a\\nb\""), "a\nb");
        assert_eq!(unquote("\"tab\\there\""), "tab\there");
        // unknown escapes stand for themselves
        assert_eq!(unquote("\"\\d\""), "d");
        assert_eq!(unquote("\"\\\\\""), "\\");
    }

    #[test]
    fn test_quote_unquote_round_trip() {
        // terms without newlines round-trip through quote/unquote (the
        // wrapped form needs the PO parser to strip the seams first)
        for term in ["Hello", "quo\"te", "back\\slash"] {
            assert_eq!(unquote(&quote(term)), term);
        }
    }

    #[test]
    fn test_parse_xmlid() {
        assert_eq!(parse_xmlid("base.view_partner", "m"), ("base".into(), "view_partner".into()));
        assert_eq!(parse_xmlid("view_partner_form", "my_module"), ("my_module".into(), "view_partner_form".into()));
        // only the first dot splits (maxsplit=1)
        assert_eq!(parse_xmlid("base.a.b", "m"), ("base".into(), "a.b".into()));
    }

    #[test]
    fn test_is_meaningful_term() {
        assert!(is_meaningful_term("Hello"));
        assert!(is_meaningful_term("  x "));
        assert!(is_meaningful_term("123 abc"));
        assert!(!is_meaningful_term(""));
        assert!(!is_meaningful_term("123"));
        assert!(!is_meaningful_term("   "));
        assert!(!is_meaningful_term("..."));
        assert!(!is_meaningful_term("12,5 %"));
    }

    #[test]
    fn test_get_base_langs() {
        assert_eq!(get_base_langs("en_US"), vec!["en", "en_US"]);
        assert_eq!(get_base_langs("en"), vec!["en"]);
        assert_eq!(get_base_langs("fr_BE"), vec!["fr", "fr_BE"]);
        // LAC spanishes have a second base
        assert_eq!(get_base_langs("es_MX"), vec!["es", "es_419", "es_MX"]);
        assert_eq!(get_base_langs("es_ES"), vec!["es", "es_ES"]);
        assert_eq!(get_base_langs("es_419"), vec!["es", "es_419"]);
        // HK Chinese ~ Taiwan Chinese
        assert_eq!(get_base_langs("zh_HK"), vec!["zh", "zh_TW", "zh_HK"]);
        assert_eq!(get_base_langs("zh_CN"), vec!["zh", "zh_CN"]);
    }

    #[test]
    fn test_get_locales_with_lang() {
        let locales = get_locales("fr_FR");
        assert_eq!(locales, vec!["fr_FR.utf8", "fr_FR"]);
        assert_eq!(get_locales("en_US"), vec!["en_US.utf8", "en_US"]);
    }

    #[test]
    fn test_translation_file_reader_bad_format() {
        let source = TranslationSource::bytes(b"");
        let err = translation_file_reader(source, "xls", None).unwrap_err();
        assert!(err.to_string().contains("Bad file format"));
    }

    #[test]
    fn test_translation_file_writer_bad_format() {
        let mut buffer = Vec::new();
        let err = TranslationFileWriter::new(&mut buffer, "xls", None).unwrap_err();
        assert!(err.to_string().contains("Unrecognized extension"));
    }

    /// `is_translatable_attrib` is re-exported from `crate::translate::terms`
    /// (the single definition, translate.py:136); the tree-walking behaviour
    /// itself is covered by the tests of `crate::translate::terms`. This
    /// check pins the re-export shape: the node argument carries the
    /// `t-call` check and the exporting flag is the shared one.
    #[test]
    fn test_is_translatable_attrib() {
        let tree =
            odoo_tools::xml_utils::tree::XmlTree::parse_str(r#"<attribute string="X" src.translate="y"/>"#)
                .unwrap();
        let node = tree.root_element().unwrap();
        assert!(is_translatable_attrib("string", &node));
        assert!(is_translatable_attrib("src.translate", &node));
        // excluded while exporting terms (the flag shared with the export)
        set_exporting_terms(true);
        assert!(!is_translatable_attrib("src.translate", &node));
        set_exporting_terms(false);
        // a t-call node: TRANSLATED_ATTRS is skipped
        let tree = odoo_tools::xml_utils::tree::XmlTree::parse_str(r#"<t t-call="other" string="X"/>"#)
            .unwrap();
        let tcall = tree.root_element().unwrap();
        assert!(!is_translatable_attrib("string", &tcall));
    }

    /// `get_datafile_translation_path` (translate.py:2456) against a temporary
    /// module manifest: only the `.xml`/`.csv` files of `data`/`demo` are
    /// yielded, resolved through the addons paths.
    #[test]
    fn test_get_datafile_translation_path() {
        use crate::module::tests::{AddonsPathGuard, FS_TESTS_LOCK};
        let _lock = FS_TESTS_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let addons_dir = tempfile::tempdir().unwrap();
        let _guard = AddonsPathGuard::push(addons_dir.path());
        let module_dir = addons_dir.path().join("zz_datafile_fs_test");
        std::fs::create_dir_all(&module_dir).unwrap();
        std::fs::write(module_dir.join("__manifest__.py"), r"{'name': 'D', 'license': 'LGPL-3', 'data': ['a.xml', 'b.csv', 'c.txt'], 'demo': ['d.xml']}").unwrap();
        std::fs::write(module_dir.join("a.xml"), b"<odoo/>").unwrap();
        std::fs::write(module_dir.join("b.csv"), b"id,name\n").unwrap();
        std::fs::write(module_dir.join("d.xml"), b"<odoo/>").unwrap();

        let paths = get_datafile_translation_path("zz_datafile_fs_test").unwrap();
        // c.txt is not a data file; the paths are absolute
        let names: Vec<String> = paths
            .iter()
            .map(|path| {
                std::path::Path::new(path)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec!["a.xml".to_string(), "b.csv".to_string(), "d.xml".to_string()]);
        for path in &paths {
            assert!(std::path::Path::new(path).is_absolute(), "{path}");
        }
    }
}
