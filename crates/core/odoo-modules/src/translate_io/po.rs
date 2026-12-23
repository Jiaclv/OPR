//! Port of the PO-file parts of `odoo/tools/translate.py` (unit:
//! modules-translate-io): `PoFileReader` (translate.py:1389), `PoFileWriter`
//! (translate.py:1508), `TarFileWriter` (translate.py:1584).
//!
//! The Python module reads and writes `.po` files through the third-party
//! `polib` library; the parser and printer stand in
//! [`odoo_tools::pofile`] (the `PoFile`/`PoEntry` data model, `parse`,
//! `to_po_string`, `merge` — all re-exported below), so this module keeps
//! only the translate.py-level code.

use std::io::Write;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;
use odoo::release;

use super::{ExportRow, TranslationEntry, TranslationSource};
pub use odoo_tools::pofile::{escape, unescape, PoEntry, PoFile};

// ---------------------------------------------------------------------------
// PoFileReader (translate.py:1389)
// ---------------------------------------------------------------------------

/// `re.match(r"(module[s]?): (\w+)", entry.comment)`.
static MODULE_COMMENT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(module[s]?): (\w+)").unwrap());

/// `re.match(r'(model|model_terms):([\w.]+),([\w]+):(\w+)\.([^ ]+)', occurrence)`.
static MODEL_OCCURRENCE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(model|model_terms):([\w.]+),([\w]+):(\w+)\.([^ ]+)").unwrap());

/// `re.match(r'(code):([\w/.]+)', occurrence)`.
static CODE_OCCURRENCE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^(code):([\w/.]+)").unwrap());

/// `re.match(r'(selection):([\w.]+),([\w]+)', occurrence)` — deprecated.
static SELECTION_OCCURRENCE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(selection):([\w.]+),([\w]+)").unwrap());

/// `re.match(r'(sql_constraint|constraint):([\w.]+)', occurrence)` — deprecated.
static CONSTRAINT_OCCURRENCE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(sql_constraint|constraint):([\w.]+)").unwrap());

/// `PoFileReader` (translate.py:1389): iterate over a po file to return Odoo
/// translation entries.
pub struct PoFileReader {
    pofile: PoFile,
    position: usize,
    /// The pending rows of the entry being iterated (the Python generator
    /// interleaves `yield` and its occurrence loop; the port materializes
    /// them per entry).
    pending: Vec<OdooResult<TranslationEntry>>,
}

impl PoFileReader {
    /// `PoFileReader(source)`: parse the PO content; when the source is a
    /// `.po` file of an addon (a path `.../i18n/<lang>.po`) and the matching
    /// `.../i18n/<addon>.pot` exists, the POT file is merged in (the POT
    /// comments are correct on GitHub while the PO comments tend to be
    /// outdated; see LP bug 933496).
    pub fn new(source: TranslationSource<'_>) -> OdooResult<PoFileReader> {
        let content = source.utf8()?;
        let mut pofile = PoFile::parse(content)?;
        if let Some(pot_path) = get_pot_path(source.name.as_deref()) {
            let pot_content = std::fs::read_to_string(&pot_path)?;
            let pot = PoFile::parse(&pot_content)?;
            pofile.merge(&pot);
        }
        Ok(PoFileReader { pofile, position: 0, pending: Vec::new() })
    }

    /// The pending rows of one entry (`PoFileReader.__iter__` body).
    fn fill_pending(&mut self) -> Option<()> {
        loop {
            let entry = self.pofile.entries.get(self.position)?.clone();
            self.position += 1;
            if entry.obsolete {
                continue;
            }

            // in case of moduleS keep only the first
            let Some(module_caps) = MODULE_COMMENT_RE.captures(&entry.comment) else {
                // Python: `match.groups()` on `None` raises AttributeError
                self.pending.push(Err(OdooError::internal(format!(
                    "AttributeError: po entry comment without a 'module:' line: {:?}",
                    entry.comment
                ))));
                return Some(());
            };
            let module = module_caps[2].to_string();
            let comments = entry
                .comment
                .split('\n')
                .filter(|c| !c.starts_with("module:"))
                .collect::<Vec<_>>()
                .join("\n");
            let source = entry.msgid.clone();
            let translation = entry.msgstr.clone();
            let mut found_code_occurrence = false;

            for (occurrence, line_number) in &entry.occurrences {
                if let Some(caps) = MODEL_OCCURRENCE_RE.captures(occurrence) {
                    let type_ = caps[1].to_string();
                    let model_name = caps[2].to_string();
                    let field_name = caps[3].to_string();
                    let module = caps[4].to_string();
                    let xmlid = caps[5].to_string();
                    self.pending.push(Ok(TranslationEntry {
                        type_: Some(type_),
                        imd_model: Some(model_name.clone()),
                        name: Some(format!("{model_name},{field_name}")),
                        imd_name: Some(xmlid),
                        res_id: None,
                        src: Some(source.clone()),
                        value: Some(translation.clone()),
                        comments: Some(comments.clone()),
                        module: Some(module),
                        lang: None,
                    }));
                    continue;
                }

                if let Some(caps) = CODE_OCCURRENCE_RE.captures(occurrence) {
                    let type_ = caps[1].to_string();
                    let name = caps[2].to_string();
                    if found_code_occurrence {
                        // unicity constrain on code translation
                        continue;
                    }
                    found_code_occurrence = true;
                    let res_id = match line_number.parse::<i64>() {
                        Ok(res_id) => res_id,
                        Err(err) => {
                            // Python `int(line_number)` raises ValueError
                            self.pending.push(Err(OdooError::internal(format!(
                                "ValueError: invalid literal for int() {line_number:?}: {err}"
                            ))));
                            continue;
                        }
                    };
                    self.pending.push(Ok(TranslationEntry {
                        type_: Some(type_),
                        name: Some(name),
                        src: Some(source.clone()),
                        value: Some(translation.clone()),
                        comments: Some(comments.clone()),
                        res_id: Some(Value::Int(res_id)),
                        module: Some(module.clone()),
                        ..Default::default()
                    }));
                    continue;
                }

                if SELECTION_OCCURRENCE_RE.is_match(occurrence)
                    || CONSTRAINT_OCCURRENCE_RE.is_match(occurrence)
                {
                    log::info!("Skipped deprecated occurrence {occurrence}");
                    continue;
                }
                log::error!("malformed po file: unknown occurrence: {occurrence}");
            }
            if !self.pending.is_empty() {
                return Some(());
            }
        }
    }
}

impl Iterator for PoFileReader {
    type Item = OdooResult<TranslationEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.pending.is_empty() {
            self.fill_pending()?;
        }
        Some(self.pending.remove(0))
    }
}

/// `PoFileReader.get_pot_path(source_name)` (translate.py:1393): the
/// `/path/to/xxx/i18n/<addon>.pot` file matching `/path/to/xxx/i18n/lang.po`,
/// when it exists (sometimes we have 'i18n_extra' instead of just 'i18n').
fn get_pot_path(source_name: Option<&str>) -> Option<std::path::PathBuf> {
    let Some(source_name) = source_name else {
        // when fileobj is a TemporaryFile, its name is an int in P3, a
        // string in P2
        return None;
    };
    if !source_name.ends_with(".po") {
        return None;
    }
    let path = std::path::Path::new(source_name);
    let parent = path.parent()?;
    let addon_name = parent.parent()?.file_name()?.to_string_lossy();
    let pot_path = parent.join(format!("{addon_name}.pot"));
    (pot_path.exists()).then_some(pot_path)
}

// ---------------------------------------------------------------------------
// PoFileWriter (translate.py:1508)
// ---------------------------------------------------------------------------

/// One grouped row of `PoFileWriter.write_rows`.
#[derive(Debug, Default)]
struct GroupedRow {
    modules: std::collections::BTreeSet<String>,
    translation: Option<String>,
    tnrs: Vec<(String, String, Value)>,
    comments: std::collections::BTreeSet<String>,
}

/// `PoFileWriter` (translate.py:1508): iterate over a po file to return Odoo
/// translation entries.
pub struct PoFileWriter<'a> {
    /// `self.buffer`: the target stream (it expects bytes in Python).
    buffer: &'a mut dyn Write,
    lang: Option<String>,
    po: PoFile,
}

impl<'a> PoFileWriter<'a> {
    /// `PoFileWriter(target, lang)`.
    pub fn new(target: &'a mut dyn Write, lang: Option<&str>) -> PoFileWriter<'a> {
        PoFileWriter { buffer: target, lang: lang.map(str::to_string), po: PoFile::default() }
    }

    /// `write_rows(self, rows)`: group the translations by source (one
    /// translation per source), add the entries and write the PO file to the
    /// buffer.
    pub fn write_rows(&mut self, rows: &[ExportRow]) -> OdooResult<()> {
        // we now group the translations by source. That means one translation
        // per source.
        let mut grouped_rows: IndexMap<String, GroupedRow> = IndexMap::new();
        let mut modules: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
        for row in rows {
            let grouped = grouped_rows.entry(row.src.clone()).or_default();
            grouped.modules.insert(row.module.clone());
            let no_translation_yet = grouped.translation.as_ref().map_or(true, |t| t.is_empty());
            if no_translation_yet && row.trad != row.src {
                grouped.translation = Some(row.trad.clone());
            }
            grouped.tnrs.push((row.type_.clone(), row.name.clone(), row.res_id.clone()));
            grouped.comments.extend(row.comments.iter().cloned());
            modules.insert(row.module.clone());
        }

        let mut sources: Vec<String> = grouped_rows.keys().cloned().collect();
        sources.sort();
        for src in &sources {
            let row = grouped_rows.get_mut(src).expect("src from the keys");
            if self.lang.is_none() {
                // translation template, so no translation value
                row.translation = Some(String::new());
            } else if row.translation.as_deref().map_or(true, str::is_empty) {
                row.translation = Some(String::new());
            }
            let modules_sorted: Vec<String> = row.modules.iter().cloned().collect();
            // Python `sorted(row['tnrs'])`: tuples compared element-wise
            let mut tnrs_sorted = row.tnrs.clone();
            tnrs_sorted.sort_by(|a, b| {
                a.0
                    .cmp(&b.0)
                    .then_with(|| a.1.cmp(&b.1))
                    .then_with(|| a.2.py_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
            });
            let comments_sorted: Vec<String> = row.comments.iter().cloned().collect();
            self.add_entry(
                &modules_sorted,
                &tnrs_sorted,
                src,
                row.translation.as_deref().unwrap_or(""),
                Some(&comments_sorted),
            );
        }

        // import odoo.release as release
        let module_lines: String = modules.iter().map(|m| format!("\t* {m}\n")).collect();
        self.po.header = format!(
            "Translation of {}.\nThis file contains the translation of the following modules:\n{}",
            release::DESCRIPTION, module_lines
        );
        let now = chrono::Utc::now().format("%Y-%m-%d %H:%M+0000");
        self.po.metadata = IndexMap::from([
            ("Project-Id-Version".to_string(), format!("{} {}", release::DESCRIPTION, release::VERSION)),
            ("Report-Msgid-Bugs-To".to_string(), String::new()),
            ("POT-Creation-Date".to_string(), now.to_string()),
            ("PO-Revision-Date".to_string(), now.to_string()),
            ("Last-Translator".to_string(), String::new()),
            ("Language-Team".to_string(), String::new()),
            ("MIME-Version".to_string(), "1.0".to_string()),
            ("Content-Type".to_string(), "text/plain; charset=UTF-8".to_string()),
            ("Content-Transfer-Encoding".to_string(), String::new()),
            ("Plural-Forms".to_string(), String::new()),
        ]);

        // buffer expects bytes
        self.buffer
            .write_all(self.po.to_po_string().as_bytes())
            .map_err(|err| OdooError::internal(format!("po buffer write error: {err}")))?;
        Ok(())
    }

    /// `add_entry(self, modules, tnrs, source, trad, comments=None)`.
    fn add_entry(
        &mut self,
        modules: &[String],
        tnrs: &[(String, String, Value)],
        source: &str,
        trad: &str,
        comments: Option<&[String]>,
    ) {
        let mut entry =
            PoEntry { msgid: source.to_string(), msgstr: trad.to_string(), ..Default::default() };
        let plural = if modules.len() > 1 { "s" } else { "" };
        entry.comment = format!("module{plural}: {}", modules.join(", "));
        if let Some(comments) = comments {
            if !comments.is_empty() {
                entry.comment.push('\n');
                entry.comment.push_str(&comments.join("\n"));
            }
        }
        let mut occurrences: Vec<(String, Option<String>)> = Vec::new(); // OrderedSet
        for (type_, name, res_id) in tnrs {
            let (name, lineno) = if type_ == "code" {
                // lineno is set to 0 to avoid creating diff in PO files every
                // time the code is moved around
                (format!("code:{name}"), Some("0".to_string()))
            } else {
                // no lineno for model/model_terms sources
                (format!("{type_}:{name}:{}", res_id), None)
            };
            if !occurrences.contains(&(name.clone(), lineno.clone())) {
                occurrences.push((name, lineno));
            }
        }
        entry.occurrences = occurrences
            .into_iter()
            .map(|(name, lineno)| (name, lineno.unwrap_or_default()))
            .collect();
        self.po.append(entry);
    }
}

// ---------------------------------------------------------------------------
// TarFileWriter (translate.py:1584)
// ---------------------------------------------------------------------------

/// `TarFileWriter` (translate.py:1584): write the translations of several
/// modules as a gzipped tar of `.po`/`.pot` files.
pub struct TarFileWriter<'a> {
    /// `self.tar`: `tarfile.open(fileobj=target, mode='w|gz')`.
    tar: Option<tar::Builder<flate2::write::GzEncoder<&'a mut dyn Write>>>,
    lang: Option<String>,
}

impl<'a> TarFileWriter<'a> {
    /// `TarFileWriter(target, lang)`.
    pub fn new(target: &'a mut dyn Write, lang: Option<&str>) -> TarFileWriter<'a> {
        let encoder = flate2::write::GzEncoder::new(target, flate2::Compression::default());
        TarFileWriter { tar: Some(tar::Builder::new(encoder)), lang: lang.map(str::to_string) }
    }

    /// `write_rows(self, rows)`: one PO file per module, then close the
    /// archive.
    pub fn write_rows(&mut self, rows: &[ExportRow]) -> OdooResult<()> {
        let mut rows_by_module: IndexMap<String, Vec<&ExportRow>> = IndexMap::new();
        for row in rows {
            rows_by_module.entry(row.module.clone()).or_default().push(row);
        }

        for (module, modrows) in &rows_by_module {
            let mut buf = std::io::Cursor::new(Vec::new());
            {
                let mut po = PoFileWriter::new(&mut buf, self.lang.as_deref());
                let modrows: Vec<ExportRow> = modrows.iter().map(|row| (*row).clone()).collect();
                po.write_rows(&modrows)?;
            }
            let content = buf.into_inner();
            let basename = self.lang.as_deref().unwrap_or(module);
            let ext = if self.lang.is_some() { "po" } else { "pot" };
            let mut info = tar::Header::new_gnu();
            info.set_mode(0o644);
            info.set_mtime(0);
            // addfile will read <size> bytes from the buffer so size *must*
            // be set first
            info.set_size(content.len() as u64);
            info.set_cksum();
            let path = format!("{module}/i18n/{basename}.{ext}");
            self.tar
                .as_mut()
                .expect("tar already closed")
                .append_data(&mut info, &path, content.as_slice())
                .map_err(|err| OdooError::internal(format!("tar append error: {err}")))?;
        }

        // self.tar.close()
        if let Some(mut tar) = self.tar.take() {
            tar.finish()
                .map_err(|err| OdooError::internal(format!("tar finish error: {err}")))?;
            tar.into_inner()
                .map_err(|err| OdooError::internal(format!("tar into_inner error: {err}")))?
                .finish()
                .map_err(|err| OdooError::internal(format!("gzip finish error: {err}")))?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;

    #[test]
    fn test_po_file_reader_entries() {
        let content = "\
#. module: base
#: model:ir.model.fields,field_description:base.field_res_users__name
msgid \"Name\"
msgstr \"Nom\"

#. module: base
#. odoo-python
#: code:addons/base/models/res_users.py:0
msgid \"User\"
msgstr \"Utilisateur\"

#. module: base
#: model_terms:ir.ui.view,arch_db:base.view_partner
msgid \"Hello\"
msgstr \"Bonjour\"
";
        let source = TranslationSource::named("base/i18n/fr.po", content.as_bytes());
        let reader = PoFileReader::new(source).unwrap();
        let rows: Vec<TranslationEntry> = reader.map(|row| row.unwrap()).collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].type_.as_deref(), Some("model"));
        assert_eq!(rows[0].imd_model.as_deref(), Some("ir.model.fields"));
        assert_eq!(rows[0].name.as_deref(), Some("ir.model.fields,field_description"));
        // the occurrence regex puts the module of the xml id in its own group:
        // `imd_name` is the name without it (the importer re-joins both)
        assert_eq!(rows[0].imd_name.as_deref(), Some("field_res_users__name"));
        assert_eq!(rows[0].module.as_deref(), Some("base"));
        assert_eq!(rows[0].src.as_deref(), Some("Name"));
        assert_eq!(rows[0].value.as_deref(), Some("Nom"));
        assert_eq!(rows[0].comments.as_deref(), Some(""));

        assert_eq!(rows[1].type_.as_deref(), Some("code"));
        assert_eq!(rows[1].name.as_deref(), Some("addons/base/models/res_users.py"));
        assert_eq!(rows[1].res_id(), Some(Value::Int(0)));
        // the odoo-python extracted comment is kept in `comments`
        assert_eq!(rows[1].comments.as_deref(), Some("odoo-python"));

        assert_eq!(rows[2].type_.as_deref(), Some("model_terms"));
        assert_eq!(rows[2].imd_name.as_deref(), Some("view_partner"));
    }

    #[test]
    fn test_po_file_reader_multi_occurrence_entry() {
        let content = "\
#. module: base
#: model:res.partner,name:base.main code:addons/x.py:0 model:res.country,name:base.be
msgid \"World\"
msgstr \"Monde\"
";
        let reader = PoFileReader::new(TranslationSource::bytes(content.as_bytes())).unwrap();
        let rows: Vec<TranslationEntry> = reader.map(|row| row.unwrap()).collect();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].imd_name.as_deref(), Some("main"));
        assert_eq!(rows[1].type_.as_deref(), Some("code"));
        assert_eq!(rows[2].imd_name.as_deref(), Some("be"));
    }

    #[test]
    fn test_po_file_reader_merge_pot() {
        // when the .po sits next to a .pot, the POT references win (polib
        // merge): simulate the repo layout in a temporary directory
        let dir = tempfile::tempdir().unwrap();
        let i18n = dir.path().join("myaddon").join("i18n");
        std::fs::create_dir_all(&i18n).unwrap();
        std::fs::write(
            i18n.join("myaddon.pot"),
            "#. module: myaddon\n#: model:x,name:myaddon.a model:x,name:myaddon.b\nmsgid \"A\"\nmsgstr \"\"\n\n#. module: myaddon\n#: model:x,name:myaddon.new\nmsgid \"New\"\nmsgstr \"\"\n",
        )
        .unwrap();
        let po_path = i18n.join("fr.po");
        std::fs::write(
            &po_path,
            "#. module: myaddon\n#: model:x,name:myaddon.a\nmsgid \"A\"\nmsgstr \"AAA\"\n\n#. module: myaddon\n#: model:x,name:myaddon.gone\nmsgid \"Gone\"\nmsgstr \"GGG\"\n",
        )
        .unwrap();
        let content = std::fs::read_to_string(&po_path).unwrap();
        let reader = PoFileReader::new(TranslationSource::named(
            po_path.to_string_lossy().into_owned(),
            content.into_bytes(),
        ))
        .unwrap();
        let rows: Vec<TranslationEntry> = reader.map(|row| row.unwrap()).collect();
        // "Gone" became obsolete (dropped by the iterator), "New" came from
        // the POT, and "A" kept its translation with both POT references
        // (one row per occurrence)
        assert_eq!(rows.len(), 3);
        let a_rows: Vec<&TranslationEntry> =
            rows.iter().filter(|r| r.src.as_deref() == Some("A")).collect();
        assert_eq!(a_rows.len(), 2);
        assert_eq!(a_rows[0].imd_name.as_deref(), Some("a"));
        assert_eq!(a_rows[1].imd_name.as_deref(), Some("b"));
        for a in &a_rows {
            assert_eq!(a.value.as_deref(), Some("AAA"), "translations are kept by the merge");
        }
        let new = rows.iter().find(|r| r.src.as_deref() == Some("New")).unwrap();
        assert_eq!(new.value.as_deref(), Some(""));
        assert!(!rows.iter().any(|r| r.src.as_deref() == Some("Gone")));
    }

    #[test]
    fn test_po_file_writer() {
        let rows = vec![
            ExportRow {
                module: "base".into(),
                type_: "model".into(),
                name: "res.partner,name".into(),
                res_id: Value::from("base.main_partner"),
                src: "Partner".into(),
                trad: "Partenaire".into(),
                comments: vec!["comment one".into(), "comment two".into()],
            },
            ExportRow {
                module: "web".into(),
                type_: "model".into(),
                name: "res.partner,name".into(),
                res_id: Value::from("web.b"),
                src: "Partner".into(),
                trad: String::new(),
                comments: vec![],
            },
            ExportRow {
                module: "base".into(),
                type_: "code".into(),
                name: "addons/base/models/res_users.py".into(),
                res_id: Value::Int(12),
                src: "User".into(),
                trad: "Utilisateur".into(),
                comments: vec![],
            },
        ];
        let mut buffer = Vec::new();
        {
            let mut writer = PoFileWriter::new(&mut buffer, Some("fr_FR"));
            writer.write_rows(&rows).unwrap();
        }
        let text = String::from_utf8(buffer).unwrap();
        // header (the module lines are `# \t* <module>`, like in the tree's
        // real .pot files)
        assert!(text.starts_with(
            "# Translation of Odoo Server.\n# This file contains the translation of the following modules:\n# \t* base\n# \t* web\n#\n"
        ));
        // metadata
        assert!(text.contains(
            "msgid \"\"\nmsgstr \"\"\n\"Project-Id-Version: Odoo Server 20.0+e-20261219\\n\""
        ));
        // first entry: grouped by source; polib writes the comments (`#.`
        // lines) first, then the references, then the fields. The comment
        // carries the plural `modules:` for entries spanning two modules
        // (the Python `plural = len(modules) > 1 and 's' or ''`)
        assert!(text.contains("#. modules: base, web\n#. comment one\n#. comment two\n#: model:res.partner,name:base.main_partner model:res.partner,name:web.b\nmsgid \"Partner\"\nmsgstr \"Partenaire\""));
        // second entry: code occurrence with lineno 0
        assert!(text.contains(
            "#: code:addons/base/models/res_users.py:0\nmsgid \"User\"\nmsgstr \"Utilisateur\""
        ));
        // the result parses back
        let po = PoFile::parse(&text).unwrap();
        assert_eq!(po.entries.len(), 2);
    }

    #[test]
    fn test_po_file_writer_template_has_no_translation() {
        let rows = vec![ExportRow {
            module: "base".into(),
            type_: "model".into(),
            name: "res.partner,name".into(),
            res_id: Value::from("base.main_partner"),
            src: "Partner".into(),
            trad: "Partenaire".into(),
            comments: vec![],
        }];
        let mut buffer = Vec::new();
        {
            // no lang: translation template, the msgstr is emptied
            let mut writer = PoFileWriter::new(&mut buffer, None);
            writer.write_rows(&rows).unwrap();
        }
        let text = String::from_utf8(buffer).unwrap();
        assert!(text.contains("msgid \"Partner\"\nmsgstr \"\""));
    }

    #[test]
    fn test_tar_file_writer() {
        let rows = vec![
            ExportRow {
                module: "base".into(),
                type_: "model".into(),
                name: "res.partner,name".into(),
                res_id: Value::from("base.main_partner"),
                src: "Partner".into(),
                trad: "Partenaire".into(),
                comments: vec![],
            },
            ExportRow {
                module: "web".into(),
                type_: "model".into(),
                name: "ir.ui.view,arch_db".into(),
                res_id: Value::from("web.view"),
                src: "View".into(),
                trad: "Vue".into(),
                comments: vec![],
            },
        ];
        let mut buffer = Vec::new();
        {
            let mut writer = TarFileWriter::new(&mut buffer, Some("fr_FR"));
            writer.write_rows(&rows).unwrap();
        }
        // read the archive back
        let gz = GzDecoder::new(std::io::Cursor::new(buffer));
        let mut archive = tar::Archive::new(gz);
        let mut entries = 0;
        for entry in archive.entries().unwrap() {
            let entry = entry.unwrap();
            let path = entry.path().unwrap().to_string_lossy().into_owned();
            match path.as_str() {
                "base/i18n/fr_FR.po" | "web/i18n/fr_FR.po" => {
                    let content = std::io::read_to_string(entry).unwrap();
                    assert!(content.contains("msgid \""));
                    entries += 1;
                }
                other => panic!("unexpected tar entry {other}"),
            }
        }
        assert_eq!(entries, 2);
    }
}
