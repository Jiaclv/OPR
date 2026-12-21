//! Port of the CSV parts of `odoo/tools/translate.py` (unit:
//! modules-translate-io): `CSVFileReader` (translate.py:1295),
//! `CSVDataFileReader` (translate.py:1324) and `CSVFileWriter`
//! (translate.py:1495).

use std::io::Write;

use indexmap::IndexMap;

use odoo::prelude::*;

use super::{parse_xmlid, TranslationEntry, ExportRow, TranslationSource};

/// A parsed CSV row keyed by its header (`csv.DictReader` row). Missing cells
/// give `None`, exactly like `dict.get`.
type DictRow = IndexMap<String, Option<String>>;

/// Build the row dict of one CSV record from the file header.
fn dict_row(headers: &[String], record: &csv::StringRecord) -> OdooResult<DictRow> {
    let mut row = IndexMap::new();
    for (index, header) in headers.iter().enumerate() {
        let cell = record.get(index).map(str::to_string);
        row.insert(header.clone(), cell);
    }
    Ok(row)
}

/// `row[key]`: a required column (Python `dict.__getitem__`, `KeyError` on a
/// missing column).
fn req(row: &DictRow, key: &str) -> OdooResult<String> {
    match row.get(key) {
        Some(Some(value)) => Ok(value.clone()),
        Some(None) => Err(OdooError::internal(format!("missing value for column {key:?}"))),
        None => Err(OdooError::internal(format!("KeyError: {key:?}"))),
    }
}

/// `row.get(key)`: an optional column.
fn opt<'r>(row: &'r DictRow, key: &str) -> Option<&'r str> {
    row.get(key).and_then(|value| value.as_deref())
}

/// `CSVFileReader` (translate.py:1295): iterate over a CSV translation file
/// (`module,type,name,res_id,src,value,comments`) to return Odoo translation
/// entries.
///
/// The content is buffered (`TranslationSource` already holds the bytes), so
/// the records are parsed once up front — the Python reader streams them.
pub struct CSVFileReader {
    records: std::vec::IntoIter<csv::StringRecord>,
    headers: Vec<String>,
    /// `self.prev_code_src`: the previous `code` source, to skip duplicates
    /// (unicity constrain on code translations).
    prev_code_src: String,
}

impl CSVFileReader {
    /// `CSVFileReader(source)`.
    pub fn new(source: TranslationSource<'_>) -> OdooResult<CSVFileReader> {
        let content = source.utf8()?;
        let mut reader = csv::ReaderBuilder::new()
            .quote(b'"')
            .delimiter(b',')
            .from_reader(content.as_bytes());
        let headers: Vec<String> = reader
            .headers()
            .map_err(|err| OdooError::internal(format!("CSV error: {err}")))?
            .iter()
            .map(str::to_string)
            .collect();
        let records = reader
            .into_records()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| OdooError::internal(format!("CSV error: {err}")))?
            .into_iter();
        Ok(CSVFileReader { records, headers, prev_code_src: String::new() })
    }
}

impl Iterator for CSVFileReader {
    type Item = OdooResult<TranslationEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let Some(record) = self.records.next() else { return None };
            match self.entry(&record) {
                Ok(Some(entry)) => return Some(Ok(entry)),
                Ok(None) => continue,
                Err(err) => return Some(Err(err)),
            }
        }
    }
}

impl CSVFileReader {
    /// One iteration step of `CSVFileReader.__iter__`: build the entry, or
    /// `None` when the row must be skipped (duplicate code source).
    fn entry(&mut self, record: &csv::StringRecord) -> OdooResult<Option<TranslationEntry>> {
        let row = dict_row(&self.headers, record)?;

        // determine <module>.<imd_name> from res_id
        let mut entry = TranslationEntry {
            module: opt(&row, "module").map(str::to_string),
            type_: opt(&row, "type").map(str::to_string),
            name: opt(&row, "name").map(str::to_string),
            src: opt(&row, "src").map(str::to_string),
            value: opt(&row, "value").map(str::to_string),
            comments: opt(&row, "comments").map(str::to_string),
            imd_name: opt(&row, "imd_name").map(str::to_string),
            ..Default::default()
        };
        let res_id = opt(&row, "res_id").unwrap_or("");
        if !res_id.is_empty() && res_id.chars().all(|c| c.is_ascii_digit()) {
            // res_id is an id or line number
            entry.res_id = Some(Value::Int(res_id.parse::<i64>().map_err(|err| {
                OdooError::internal(format!("invalid res_id {res_id:?}: {err}"))
            })?));
        } else if entry.imd_name.is_none() {
            // res_id is an external id and must follow <module>.<name>
            let mut parts = res_id.splitn(3, '.');
            let module = parts.next().unwrap_or("");
            let imd_name = match (parts.next(), parts.next()) {
                (Some(imd_name), None) => imd_name,
                // Python `entry["res_id"].split(".")` unpacking raises ValueError
                _ => {
                    return Err(OdooError::internal(format!(
                        "ValueError: not enough values to unpack in res_id {res_id:?}"
                    )))
                }
            };
            entry.module = Some(module.to_string());
            entry.imd_name = Some(imd_name.to_string());
            entry.res_id = None;
        }
        if entry.type_.as_deref() == Some("model") || entry.type_.as_deref() == Some("model_terms") {
            // entry["imd_model"] = entry["name"].partition(',')[0]
            let name = req(&row, "name")?;
            entry.imd_model = Some(name.split(',').next().unwrap_or("").to_string());
        }

        if entry.type_.as_deref() == Some("code") {
            if entry.src.as_deref() == Some(self.prev_code_src.as_str()) {
                // skip entry due to unicity constrain on code translations
                return Ok(None);
            }
            self.prev_code_src = entry.src.clone().unwrap_or_default();
        }

        Ok(Some(entry))
    }
}

/// `CSVDataFileReader` (translate.py:1324): read the translations in a CSV
/// data file, where translatable columns carry an `@lang` suffix (the `@`
/// syntax of the data files).
pub struct CSVDataFileReader {
    records: std::vec::IntoIter<csv::StringRecord>,
    /// `self.module`: the module the file belongs to.
    module: String,
    /// `self.model`: the model translated by the file (the file base name
    /// without extension, before the first `'-'`).
    model: String,
    /// `(field name, lang)` pairs of the translatable columns, sorted by lang
    /// (fallback languages first).
    translated_fnames: Vec<(String, String)>,
    headers: Vec<String>,
    /// The entries of the current row not yielded yet (the Python generator
    /// yields one entry per translatable column of the row).
    pending: Vec<OdooResult<TranslationEntry>>,
}

impl CSVDataFileReader {
    /// `CSVDataFileReader(source, module)`.
    ///
    /// :param source: the input stream
    /// :param module: the CSV file is considered as a data file possibly
    ///                containing terms translated with the `@` syntax
    pub fn new(source: TranslationSource<'_>, module: &str) -> OdooResult<CSVDataFileReader> {
        let content = source.utf8()?;
        // self.model = os.path.splitext(os.path.basename(source.name))[0].split('-')[0]
        let basename = source
            .name
            .as_deref()
            .map(std::path::Path::new)
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = basename.rsplit_once('.').map_or(basename.as_str(), |(stem, _)| stem);
        let model = stem.split('-').next().unwrap_or(stem).to_string();

        let mut reader = csv::ReaderBuilder::new()
            .quote(b'"')
            .delimiter(b',')
            .from_reader(content.as_bytes());
        let headers: Vec<String> = reader
            .headers()
            .map_err(|err| OdooError::internal(format!("CSV error: {err}")))?
            .iter()
            .map(str::to_string)
            .collect();
        // translated_fnames = sorted([fname.split('@', maxsplit=1) for fname in
        //     self.source.fieldnames or [] if '@' in fname], key=lambda x: x[1])
        let mut translated_fnames: Vec<(String, String)> = headers
            .iter()
            .filter_map(|fname| fname.split_once('@'))
            .map(|(fname, lang)| (fname.to_string(), lang.to_string()))
            .collect();
        // Put fallback languages first
        translated_fnames.sort_by(|a, b| a.1.cmp(&b.1));
        let records = reader
            .into_records()
            .collect::<Result<Vec<_>, _>>()
            .map_err(|err| OdooError::internal(format!("CSV error: {err}")))?
            .into_iter();
        Ok(CSVDataFileReader {
            records,
            module: module.to_string(),
            model,
            translated_fnames,
            headers,
            pending: Vec::new(),
        })
    }

    /// The entries of one data row (one per translatable column).
    fn row_entries(&mut self, record: &csv::StringRecord) -> OdooResult<Vec<OdooResult<TranslationEntry>>> {
        let row = dict_row(&self.headers, record)?;
        let mut entries = Vec::with_capacity(self.translated_fnames.len());
        for (fname, lang) in &self.translated_fnames {
            let id = req(&row, "id")?;
            let (module, imd_name) = parse_xmlid(&id, &self.module);
            let value = req(&row, &format!("{fname}@{lang}"))?;
            let src = req(&row, fname)?;
            entries.push(Ok(TranslationEntry {
                type_: Some("model".to_string()),
                imd_model: Some(self.model.clone()),
                imd_name: Some(imd_name),
                lang: Some(lang.clone()),
                value: Some(value),
                src: Some(src),
                module: Some(module),
                name: Some(format!("{},{}", self.model, fname)),
                ..Default::default()
            }));
        }
        Ok(entries)
    }
}

impl Iterator for CSVDataFileReader {
    type Item = OdooResult<TranslationEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.pending.is_empty() {
            let Some(record) = self.records.next() else { return None };
            self.pending = match self.row_entries(&record) {
                Ok(entries) => entries,
                Err(err) => return Some(Err(err)),
            };
        }
        Some(self.pending.remove(0))
    }
}

/// `CSVFileWriter` (translate.py:1495): write translation rows as CSV with the
/// unix dialect (every field quoted, `\n` line terminator).
pub struct CSVFileWriter<'a> {
    writer: csv::Writer<&'a mut dyn Write>,
}

impl<'a> CSVFileWriter<'a> {
    /// `CSVFileWriter(target)`: write header first.
    pub fn new(target: &'a mut dyn Write) -> CSVFileWriter<'a> {
        let mut writer = csv::WriterBuilder::new()
            .quote(b'"')
            .delimiter(b',')
            .quote_style(csv::QuoteStyle::Always)
            // the csv writer's terminator defaults to '\n' (the unix dialect)
            .double_quote(true)
            .from_writer(target);
        // write header first
        let _ = writer.write_record(["module", "type", "name", "res_id", "src", "value", "comments"]);
        CSVFileWriter { writer }
    }

    /// `write_rows(self, rows)`.
    pub fn write_rows(&mut self, rows: &[ExportRow]) -> OdooResult<()> {
        for row in rows {
            let comments = row.comments.join("\n");
            self.writer
                .write_record([
                    row.module.as_str(),
                    row.type_.as_str(),
                    row.name.as_str(),
                    res_id_str(&row.res_id).as_str(),
                    row.src.as_str(),
                    row.trad.as_str(),
                    comments.as_str(),
                ])
                .map_err(|err| OdooError::internal(format!("CSV write error: {err}")))?;
        }
        self.writer
            .flush()
            .map_err(|err| OdooError::internal(format!("CSV flush error: {err}")))?;
        Ok(())
    }
}

/// `str(res_id)` as the csv module renders it (`None` becomes an empty cell).
fn res_id_str(res_id: &Value) -> String {
    if res_id.is_null() {
        String::new()
    } else {
        res_id.to_string()
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn csv_source(content: &'static str) -> TranslationSource<'static> {
        TranslationSource::named("res_country.csv", content.as_bytes())
    }

    const CSV_CONTENT: &str = "\
module,type,name,res_id,src,value,comments
base,model,res.partner.name,42,Partner,Partenaire,
base,model_terms,res.partner.comment,42,Hello,Bonjour,first
base,model_terms,res.partner.comment,42,Hello,Bonjour,second
base,code,addons/base/models/res_users.py,10,User,Utilisateur,
base,code,addons/base/models/res_users.py,10,User,Utilisateur2,
base,model,res.country,base.be,Belgium,Belgique,
";

    #[test]
    fn test_csv_file_reader_rows() {
        let reader = CSVFileReader::new(csv_source(CSV_CONTENT)).unwrap();
        let rows: Vec<TranslationEntry> = reader.map(|row| row.unwrap()).collect();
        // 6 data rows minus the duplicated `code` source (only code rows are
        // deduplicated; duplicated model_terms rows stay)
        assert_eq!(rows.len(), 5, "duplicate code sources are dropped: {rows:?}");

        assert_eq!(rows[0].type_.as_deref(), Some("model"));
        assert_eq!(rows[0].module.as_deref(), Some("base"));
        assert_eq!(rows[0].name.as_deref(), Some("res.partner.name"));
        assert_eq!(rows[0].res_id(), Some(Value::Int(42)));
        assert_eq!(rows[0].imd_model.as_deref(), Some("res.partner.name"));
        assert_eq!(rows[0].src.as_deref(), Some("Partner"));
        assert_eq!(rows[0].value.as_deref(), Some("Partenaire"));
        assert_eq!(rows[0].imd_name, None);

        assert_eq!(rows[1].type_.as_deref(), Some("model_terms"));
        assert_eq!(rows[1].imd_model.as_deref(), Some("res.partner.comment"));
        assert_eq!(rows[1].comments.as_deref(), Some("first"));

        // the code row keeps its res_id and drops the duplicate source
        assert_eq!(rows[3].type_.as_deref(), Some("code"));
        assert_eq!(rows[3].res_id(), Some(Value::Int(10)));

        // res_id "base.be": module/imd_name come from the split
        assert_eq!(rows[4].module.as_deref(), Some("base"));
        assert_eq!(rows[4].imd_name.as_deref(), Some("be"));
        assert_eq!(rows[4].res_id(), None);
        assert_eq!(rows[4].imd_model.as_deref(), Some("res.country"));
    }

    #[test]
    fn test_csv_file_reader_bad_res_id() {
        let content = "module,type,name,res_id,src,value,comments\nbase,model,x,y.z.w,a,b,\n";
        let reader = CSVFileReader::new(TranslationSource::bytes(content.as_bytes())).unwrap();
        let rows: Vec<OdooResult<TranslationEntry>> = reader.collect();
        match &rows[0] {
            Ok(_) => panic!("expected a ValueError-like error"),
            Err(err) => assert!(err.to_string().contains("not enough values to unpack")),
        }
    }

    #[test]
    fn test_csv_data_file_reader() {
        let content = "\
id,name,name@fr_BE,name@fr,name@es_419,name@es_ES
base.state_be,Brussels,Bruxelles,Bruxelles,Bruselas,Bruselas
state_li,Liège,Liège,Liège,Liège,Liège
";
        let reader = CSVDataFileReader::new(
            TranslationSource::named("res_country_state-fr.csv", content.as_bytes()),
            "base",
        )
        .unwrap();
        assert_eq!(reader.model, "res_country_state");
        assert_eq!(
            reader_lang_order(&reader),
            // `sorted(..., key=lambda x: x[1])`: plain 'fr' sorts before
            // 'fr_BE' — the fallback (plain) language first
            vec!["es_419", "es_ES", "fr", "fr_BE"],
            "fallback languages first"
        );
        let rows: Vec<TranslationEntry> = reader.map(|row| row.unwrap()).collect();
        // one entry per lang per row
        let langs: Vec<&str> = rows.iter().filter_map(|row| row.lang.as_deref()).collect();
        assert_eq!(
            langs,
            vec!["es_419", "es_ES", "fr", "fr_BE", "es_419", "es_ES", "fr", "fr_BE"]
        );

        assert_eq!(rows[0].type_.as_deref(), Some("model"));
        assert_eq!(rows[0].module.as_deref(), Some("base"));
        assert_eq!(rows[0].imd_name.as_deref(), Some("state_be"));
        assert_eq!(rows[0].imd_model.as_deref(), Some("res_country_state"));
        assert_eq!(rows[0].name.as_deref(), Some("res_country_state,name"));
        assert_eq!(rows[0].lang.as_deref(), Some("es_419"));
        assert_eq!(rows[0].src.as_deref(), Some("Brussels"));
        assert_eq!(rows[0].value.as_deref(), Some("Bruselas"));

        // no module in the xmlid: the file module is used
        assert_eq!(rows[4].module.as_deref(), Some("base"));
        assert_eq!(rows[4].imd_name.as_deref(), Some("state_li"));
    }

    fn reader_lang_order(reader: &CSVDataFileReader) -> Vec<&str> {
        reader
            .translated_fnames
            .iter()
            .map(|(_, lang)| lang.as_str())
            .collect()
    }

    #[test]
    fn test_csv_file_writer() {
        let mut buffer = Vec::new();
        {
            let mut writer = CSVFileWriter::new(&mut buffer);
            writer
                .write_rows(&[
                    ExportRow {
                        module: "base".into(),
                        type_: "model".into(),
                        name: "res.partner,name".into(),
                        res_id: Value::Int(42),
                        src: "Partner".into(),
                        trad: "Partenaire".into(),
                        comments: vec!["c1".into(), "c2".into()],
                    },
                    ExportRow {
                        module: "base".into(),
                        type_: "code".into(),
                        name: "addons/x.py".into(),
                        res_id: Value::Int(0),
                        src: "User".into(),
                        trad: "Utilisateur".into(),
                        comments: vec![],
                    },
                    ExportRow {
                        module: "web".into(),
                        type_: "model_terms".into(),
                        name: "ir.ui.view,arch_db".into(),
                        res_id: Value::Null,
                        src: "Hello".into(),
                        trad: "Bonjour".into(),
                        comments: vec![],
                    },
                ])
                .unwrap();
        }
        let text = String::from_utf8(buffer).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "\"module\",\"type\",\"name\",\"res_id\",\"src\",\"value\",\"comments\""
        );
        // the comments join and the record keeps the raw newline inside the
        // quoted field (what the csv module writes)
        assert_eq!(
            lines[1],
            "\"base\",\"model\",\"res.partner,name\",\"42\",\"Partner\",\"Partenaire\",\"c1"
        );
        assert_eq!(lines[2], "c2\"");
        assert_eq!(
            lines[3],
            "\"base\",\"code\",\"addons/x.py\",\"0\",\"User\",\"Utilisateur\",\"\""
        );
        assert_eq!(
            lines[4],
            "\"web\",\"model_terms\",\"ir.ui.view,arch_db\",\"\",\"Hello\",\"Bonjour\",\"\""
        );
        assert_eq!(lines.len(), 5);
        // the unix dialect terminates lines with \n only
        assert!(!text.contains('\r'));
    }
}
