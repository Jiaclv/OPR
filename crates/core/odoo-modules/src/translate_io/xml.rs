//! Port of the XML/QWeb/spreadsheet extraction parts of
//! `odoo/tools/translate.py` (unit: modules-translate-io):
//! `XMLDataFileReader` (translate.py:1358), `_extract_translatable_qweb_terms`
//! (translate.py:1645), `babel_extract_qweb` (translate.py:1680),
//! `extract_formula_terms` (translate.py:1705) and
//! `extract_spreadsheet_terms` (translate.py:1724).

use std::collections::BTreeSet;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;
use odoo_tools::xml_utils::xpath::xpath_elements;
use odoo_tools::xml_utils::{XmlTree, XmlNode};

use super::{
    is_meaningful_term, is_translatable_attrib, parse_xmlid, OWL_TRANSLATED_ATTRS,
    SKIPPED_ELEMENTS, TranslationEntry, TranslationSource,
};

/// One result of the Babel extractors (`babel.messages.extract.extract`
/// yields `(lineno, funcname, message, comments)` tuples).
pub type BabelExtracted = (Option<u64>, Option<String>, String, Vec<String>);

// ---------------------------------------------------------------------------
// XMLDataFileReader
// ---------------------------------------------------------------------------

/// One data record of an XML data file carrying translated fields, flattened
/// by [`XMLDataFileReader::new`] (the Python reader walks the tree lazily in
/// `__iter__`; the port extracts the records once — same rows, same order).
#[derive(Debug, Clone)]
struct XmlRecord {
    id: String,
    model: String,
    /// `{field name: field text}` of the record's `<field>` children.
    vals: IndexMap<String, Option<String>>,
}

/// `XMLDataFileReader` (translate.py:1358): read the translations in an XML
/// data file, where translatable fields carry an `@lang` suffix (the `@`
/// syntax of the data files).
pub struct XMLDataFileReader {
    module: String,
    records: Vec<XmlRecord>,
    position: usize,
    /// The entries of the current record not yielded yet.
    pending: Vec<OdooResult<TranslationEntry>>,
}

impl XMLDataFileReader {
    /// `XMLDataFileReader(source, module)`.
    pub fn new(source: TranslationSource<'_>, module: &str) -> OdooResult<XMLDataFileReader> {
        let tree = match XmlTree::parse_bytes(&source.content) {
            Ok(tree) => tree,
            // except etree.LxmlSyntaxError
            Err(_err) => {
                log::warn!("Error parsing XML file {}", source.display_name());
                // tree = etree.fromstring('<data/>')
                XmlTree::parse_str("<data/>")?
            }
        };
        let mut records = Vec::new();
        if let Some(root) = tree.root_element() {
            // self.source.xpath("//field[contains(@name, '@')]/.."): the
            // parents of translated fields
            for record in xpath_elements(root, "//field[contains(@name, '@')]/..", &[])? {
                let mut vals: IndexMap<String, Option<String>> = IndexMap::new();
                // record.xpath("field"): the direct <field> children
                for field in record.element_children() {
                    if field.local_name() != "field" {
                        continue;
                    }
                    let Some(name) = field.get("name") else {
                        // Python `field.attrib['name']` raises KeyError
                        return Err(OdooError::internal(
                            "KeyError: 'name' (XML data field without a name)",
                        ));
                    };
                    vals.insert(name.to_string(), field.text());
                }
                records.push(XmlRecord {
                    id: record.get("id").unwrap_or_default().to_string(),
                    model: record.get("model").unwrap_or_default().to_string(),
                    vals,
                });
            }
        }
        Ok(XMLDataFileReader {
            module: module.to_string(),
            records,
            position: 0,
            pending: Vec::new(),
        })
    }

    /// The entries of one record (one per translatable field/lang).
    fn record_entries(
        &mut self,
        record: &XmlRecord,
    ) -> OdooResult<Vec<OdooResult<TranslationEntry>>> {
        let mut entries = Vec::new();
        // translated_fnames = sorted([fname.split('@', maxsplit=1) for fname
        //     in vals if '@' in fname], key=lambda x: x[1])
        let mut translated_fnames: Vec<(String, String)> = record
            .vals
            .keys()
            .filter_map(|fname| fname.split_once('@'))
            .map(|(fname, lang)| (fname.to_string(), lang.to_string()))
            .collect();
        // Put fallback languages first
        translated_fnames.sort_by(|a, b| a.1.cmp(&b.1));

        for (fname, lang) in &translated_fnames {
            let (module, imd_name) = parse_xmlid(&record.id, &self.module);
            let missing = |key: &str| OdooError::internal(format!("KeyError: {key:?} (XML data field)"));
            let Some(value) = record.vals.get(&format!("{fname}@{lang}")) else {
                return Err(missing(&format!("{fname}@{lang}")));
            };
            let Some(src) = record.vals.get(fname) else {
                return Err(missing(fname));
            };
            entries.push(Ok(TranslationEntry {
                type_: Some("model".to_string()),
                imd_model: Some(record.model.clone()),
                imd_name: Some(imd_name),
                lang: Some(lang.clone()),
                value: value.clone(),
                src: src.clone(),
                module: Some(module),
                name: Some(format!("{},{}", record.model, fname)),
                ..Default::default()
            }));
        }
        Ok(entries)
    }
}

impl Iterator for XMLDataFileReader {
    type Item = OdooResult<TranslationEntry>;

    fn next(&mut self) -> Option<Self::Item> {
        while self.pending.is_empty() {
            let record = self.records.get(self.position)?.clone();
            self.position += 1;
            self.pending = match self.record_entries(&record) {
                Ok(entries) => entries,
                Err(err) => return Some(Err(err)),
            };
        }
        Some(self.pending.remove(0))
    }
}

// ---------------------------------------------------------------------------
// _extract_translatable_qweb_terms and babel_extract_qweb
// ---------------------------------------------------------------------------

/// `_extract_translatable_qweb_terms` (translate.py:1645): helper method to
/// walk an etree document representing a QWeb template, and call
/// `callback(term, source_line)` for each translatable term that is found in
/// the document.
///
/// The XML library of the port (sxd-document) keeps no source lines, so the
/// callback always receives `None` as the line (deviation, see the status
/// file).
///
/// :param element: root of the document to extract terms from
/// :param callback: a callable in the form `f(term, source_line)`
pub fn _extract_translatable_qweb_terms(
    element: XmlNode<'_>,
    callback: &mut dyn FnMut(Option<&str>, Option<u64>),
) {
    // not using elementTree.iterparse because we need to skip sub-trees in
    // case the ancestor element had a reason to be skipped
    for el in element.raw_children() {
        if el.is_skipped_element_type() {
            continue;
        }
        let tag = el.tag().unwrap_or_default();
        let has_t_call = el.get("t-call").is_some();
        if !SKIPPED_ELEMENTS.contains(&tag.to_lowercase().as_str())
            && el.get("t-js").is_none()
            && !(tag == "attribute"
                && !is_translatable_attrib(el.get("name").unwrap_or(""), has_t_call))
            && el.get("t-translation").unwrap_or("").trim() != "off"
        {
            callback(el.text().as_deref(), None);
            // heuristic: tags with names starting with an uppercase letter
            // are component nodes
            let is_component = tag.chars().next().is_some_and(|c| c.is_uppercase())
                || el.get("t-call").is_some()
                || el.get("t-call-slot").is_some()
                || el.get("t-component").is_some()
                || el.get("t-set-slot").is_some();
            for (attr, value) in el.attrib() {
                if (!is_component && OWL_TRANSLATED_ATTRS.contains(&attr.as_str()))
                    || (is_component && attr.ends_with(".translate"))
                {
                    callback(Some(&value), None);
                }
            }
            _extract_translatable_qweb_terms(el, callback);
        }
        callback(el.tail().as_deref(), None);
    }
}

/// `babel_extract_qweb` (translate.py:1680): Babel message extractor for qweb
/// template files.
///
/// :param fileobj: the (buffered) file content the messages should be
///                 extracted from
/// :param keywords: a list of keywords (i.e. function names) that should be
///                  recognized as translation functions
/// :param comment_tags: a list of translator tags to search for and include
///                      in the results
/// :param options: a dictionary of additional options (optional)
/// :return: an iterator over `(lineno, funcname, message, comments)` tuples
pub fn babel_extract_qweb(
    fileobj: &TranslationSource<'_>,
    keywords: &[&str],
    comment_tags: &[&str],
    options: &Object,
) -> OdooResult<Vec<BabelExtracted>> {
    let _ = (keywords, comment_tags, options);
    let mut result = Vec::new();
    let mut handle_text = |text: Option<&str>, lineno: Option<u64>| {
        let text = text.unwrap_or_default().trim().to_string();
        if is_meaningful_term(&text) {
            result.push((lineno, None, text, Vec::new()));
        }
    };
    let tree = XmlTree::parse_bytes(&fileobj.content)?;
    if let Some(root) = tree.root_element() {
        _extract_translatable_qweb_terms(root, &mut handle_text);
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// extract_formula_terms
// ---------------------------------------------------------------------------

/// `extract_formula_terms` (translate.py:1705): extract strings in a
/// spreadsheet formula which are arguments to '_t' functions.
///
/// The Python version runs the formula through the `tokenize` module; the
/// port scans for the same token sequence (`_t` `(` STRING `)`) directly —
/// an equivalent implementation for this narrow use, noted in the status
/// file.
///
/// >>> extract_formula_terms('=_t("Hello") + _t("Raoul")')
/// ["Hello", "Raoul"]
pub fn extract_formula_terms(formula: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let chars: Vec<char> = formula.chars().collect();
    let len = chars.len();
    let mut i = 0usize;

    while i < len {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if is_name_start(c) {
            // a NAME token
            let start = i;
            while i < len && is_name_char(chars[i]) {
                i += 1;
            }
            let name: String = chars[start..i].iter().collect();
            if name != "_t" {
                continue;
            }
            // t2 = next(tokens, None): '('
            let Some(paren) = next_token(&chars, &mut i) else { break };
            if paren != '(' {
                continue;
            }
            // t3 = next(tokens, None): the STRING token
            let Some(string_token) = next_string_token(&chars, &mut i) else { break };
            // t4 = next(tokens, None): ')'
            let Some(close) = next_token(&chars, &mut i) else { break };
            if close == ')' {
                // t3.string[1:][:-1]: strip leading and trailing quotes
                let inner = string_token.chars().count();
                if inner >= 2 {
                    let stripped: String = string_token.chars().skip(1).take(inner - 2).collect();
                    terms.push(stripped);
                }
            }
            continue;
        }
        // any other token (OP, NUMBER, ...) is skipped
        i += 1;
    }
    terms
}

/// The start of a Python NAME token.
fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_'
}

/// A NAME/NUMBER continuation character.
fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The next non-whitespace character token (an OP).
fn next_token(chars: &[char], i: &mut usize) -> Option<char> {
    while *i < chars.len() && chars[*i].is_whitespace() {
        *i += 1;
    }
    if *i >= chars.len() {
        return None;
    }
    let c = chars[*i];
    *i += 1;
    Some(c)
}

/// The next Python string literal token (raw, quotes included, escapes kept
/// like in the `tokenize` STRING token); `None` when the rest of the input
/// holds no complete string (the Python tokenizer would raise).
fn next_string_token(chars: &[char], i: &mut usize) -> Option<String> {
    while *i < chars.len() && chars[*i].is_whitespace() {
        *i += 1;
    }
    if *i >= chars.len() {
        return None;
    }
    let quote = chars[*i];
    if quote != '\'' && quote != '"' {
        return None;
    }
    let mut token = String::new();
    token.push(quote);
    *i += 1;
    while *i < chars.len() {
        let c = chars[*i];
        token.push(c);
        *i += 1;
        if c == '\\' {
            // an escape sequence: keep the next character raw in the token
            if *i < chars.len() {
                token.push(chars[*i]);
                *i += 1;
            }
            continue;
        }
        if c == quote {
            return Some(token);
        }
    }
    None // unterminated string
}

// ---------------------------------------------------------------------------
// extract_spreadsheet_terms
// ---------------------------------------------------------------------------

/// `re.fullmatch(r'\[(.+)\]\(.+\)', content)`.
static MARKDOWN_LINK_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\[(.+)\]\(.+\)$").unwrap());

/// `extract_spreadsheet_terms` (translate.py:1724): Babel message extractor
/// for spreadsheet data files.
///
/// :param fileobj: the (buffered) file content the messages should be
///                 extracted from
/// :param keywords: a list of keywords (i.e. function names) that should be
///                  recognized as translation functions
/// :param comment_tags: a list of translator tags to search for and include
///                      in the results
/// :param options: a dictionary of additional options (optional)
/// :return: an iterator over `(lineno, funcname, message, comments)` tuples
pub fn extract_spreadsheet_terms(
    fileobj: &TranslationSource<'_>,
    keywords: &[&str],
    comment_tags: &[&str],
    options: &Object,
) -> OdooResult<Vec<BabelExtracted>> {
    let _ = (keywords, comment_tags, options);
    let data: serde_json::Value = serde_json::from_slice(&fileobj.content)
        .map_err(|err| OdooError::internal(format!("invalid spreadsheet JSON: {err}")))?;
    // terms is a `set` in Python (unordered); the port collects in a
    // BTreeSet for a deterministic output (deviation, see the status file)
    let mut terms = BTreeSet::new();

    for sheet in data
        .get("sheets")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        // sheet['cells'].values(): 'cell' was an object in versions
        // <saas-18.1
        let cells = sheet
            .get("cells")
            .and_then(serde_json::Value::as_object)
            .ok_or_else(|| OdooError::internal("KeyError: 'cells' (spreadsheet sheet)"))?;
        for cell in cells.values() {
            let content = cell
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| {
                    cell.get("content")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default()
                        .to_string()
                });
            if let Some(formula) = content.strip_prefix('=') {
                terms.extend(extract_formula_terms(formula));
            } else if let Some(captures) = MARKDOWN_LINK_RE.captures(&content) {
                terms.insert(captures[1].to_string());
            }
        }
        // sheet['figures']
        let figures = sheet
            .get("figures")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| OdooError::internal("KeyError: 'figures' (spreadsheet sheet)"))?;
        for figure in figures {
            let tag = figure
                .get("tag")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| OdooError::internal("KeyError: 'tag' (spreadsheet figure)"))?;
            let figure_data = figure
                .get("data")
                .ok_or_else(|| OdooError::internal("KeyError: 'data' (spreadsheet figure)"))?;
            if tag == "chart" {
                let title = figure_data
                    .get("title")
                    .ok_or_else(|| OdooError::internal("KeyError: 'title' (chart)"))?;
                if let Some(text) = title.as_str() {
                    terms.insert(text.to_string());
                } else if let Some(text) = title.get("text").and_then(serde_json::Value::as_str) {
                    terms.insert(text.to_string());
                }
                if let Some(axes_design) =
                    figure_data.get("axesDesign").and_then(serde_json::Value::as_object)
                {
                    for axes in axes_design.values() {
                        let text = axes
                            .get("title")
                            .and_then(|title| title.get("text"))
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default();
                        terms.insert(text.to_string());
                    }
                }
                for key in ["baselineDescr", "keyDescr"] {
                    let descr = figure_data.get(key).unwrap_or(&serde_json::Value::Null);
                    if let Some(text) = descr.get("text").and_then(serde_json::Value::as_str) {
                        terms.insert(text.to_string());
                    }
                }
            }
            if tag == "carousel" {
                let title = figure_data.get("title").unwrap_or(&serde_json::Value::Null);
                if let Some(text) = title.get("text").and_then(serde_json::Value::as_str) {
                    terms.insert(text.to_string());
                }
                let items = figure_data.get("items").and_then(serde_json::Value::as_array);
                for item in items.into_iter().flatten() {
                    if let Some(title) = item.get("title").and_then(serde_json::Value::as_str) {
                        terms.insert(title.to_string());
                    }
                }
                let chart_definitions =
                    figure_data.get("chartDefinitions").and_then(serde_json::Value::as_object);
                for chart_definition in chart_definitions.into_iter().flat_map(|c| c.values()) {
                    let title_is_dict_with_text = chart_definition.get("title").is_some()
                        && chart_definition.get("title").is_some_and(serde_json::Value::is_object)
                        && chart_definition
                            .get("title")
                            .is_some_and(|title| title.get("text").is_some());
                    if title_is_dict_with_text {
                        if let Some(text) = chart_definition
                            .get("title")
                            .and_then(|title| title.get("text"))
                            .and_then(serde_json::Value::as_str)
                        {
                            terms.insert(text.to_string());
                        }
                    }
                }
            }
        }
    }

    // terms.update(global_filter['label'] for global_filter in globalFilters)
    for global_filter in data
        .get("globalFilters")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
    {
        let label = global_filter
            .get("label")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| OdooError::internal("KeyError: 'label' (global filter)"))?;
        terms.insert(label.to_string());
    }

    // lists with translateHeaders: the string of their columns
    for odoo_list in data
        .get("lists")
        .and_then(serde_json::Value::as_object)
        .into_iter()
        .flat_map(|lists| lists.values())
    {
        if !odoo_list.get("translateHeaders").map_or(false, JsonTruthy::is_truthy_json) {
            continue;
        }
        let columns = odoo_list.get("columns").and_then(serde_json::Value::as_array);
        for column in columns.into_iter().flatten() {
            if column.is_object() {
                if let Some(string) = column.get("string").and_then(serde_json::Value::as_str) {
                    terms.insert(string.to_string());
                }
            }
        }
    }

    Ok(terms
        .into_iter()
        .filter(|term| term.chars().any(|c| c.is_alphabetic()))
        .map(|term| (Some(0), None, term, Vec::new()))
        .collect())
}

/// Python truthiness for the JSON values used here (false, null, 0, '' are
/// falsy).
trait JsonTruthy {
    fn is_truthy_json(&self) -> bool;
}

impl JsonTruthy for serde_json::Value {
    fn is_truthy_json(&self) -> bool {
        match self {
            serde_json::Value::Null => false,
            serde_json::Value::Bool(b) => *b,
            serde_json::Value::Number(n) => n.as_f64().map_or(true, |f| f != 0.0),
            serde_json::Value::String(s) => !s.is_empty(),
            serde_json::Value::Array(a) => !a.is_empty(),
            serde_json::Value::Object(o) => !o.is_empty(),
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
    fn test_extract_formula_terms() {
        assert_eq!(extract_formula_terms("=_t(\"Hello\") + _t(\"Raoul\")"), vec!["Hello", "Raoul"]);
        assert_eq!(extract_formula_terms("=1 + 2"), Vec::<String>::new());
        assert_eq!(extract_formula_terms("=_t('Bonjour')"), vec!["Bonjour"]);
        // only a full `_t(STRING)` sequence counts
        assert_eq!(extract_formula_terms("=_t(\"no close"), Vec::<String>::new());
        assert_eq!(extract_formula_terms("=_tx(\"no\")"), Vec::<String>::new());
        // the quotes are stripped but escapes are kept raw (tokenize.STRING)
        assert_eq!(extract_formula_terms("=_t(\"a\\\"b\")"), vec!["a\\\"b"]);
    }

    #[test]
    fn test_babel_extract_qweb() {
        let content = br#"<?xml version="1.0"?>
<templates>
    <t t-name="template">
        <div class="alert" title="My title">Hello world</div>
        <span>   </span>
        <button string="Click here"/>
        <script>var a = 1;</script>
        <div t-translation="off">skip me</div>
    </t>
</templates>
"#;
        let source = TranslationSource::bytes(content.as_slice());
        let messages = babel_extract_qweb(&source, &[], &[], &Object::new()).unwrap();
        let texts: Vec<&str> = messages.iter().map(|(_, _, message, _)| message.as_str()).collect();
        assert!(texts.contains(&"Hello world"));
        // `title` is one of the OWL translated attributes; `string` is
        // translated elsewhere (a plain node only exports OWL attrs here)
        assert!(texts.contains(&"My title"));
        assert!(!texts.contains(&"Click here"), "string is not an OWL translated attribute");
        assert!(!texts.contains(&"skip me"), "t-translation=off is skipped");
        assert!(!texts.contains(&"var a = 1;"), "script elements are skipped");
        assert!(!texts.contains(&"template"), "t-name attributes are not translated");
        // line numbers are None: the XML library keeps no source lines
        assert!(messages.iter().all(|(lineno, _, _, _)| lineno.is_none()));
    }

    #[test]
    fn test_extract_translatable_qweb_terms_component_attrs() {
        let content = br#"<templates>
    <MyComponent label="Label one" other="no" class.translate="Class"/>
    <div data-tooltip="Tip" t-attf-class="dyn"/>
</templates>
"#;
        let tree = XmlTree::parse_bytes(content).unwrap();
        let mut terms = Vec::new();
        _extract_translatable_qweb_terms(tree.root_element().unwrap(), &mut |text, _| {
            if let Some(text) = text {
                terms.push(text.to_string());
            }
        });
        // the component node only exports `*.translate` attributes; the
        // plain div exports the OWL translated attributes
        assert!(terms.contains(&"Class".to_string()));
        assert!(terms.contains(&"Tip".to_string()));
        assert!(!terms.contains(&"Label one".to_string()), "components export .translate attrs only");
        assert!(!terms.contains(&"no".to_string()));
        assert!(!terms.contains(&"dyn".to_string()));
    }

    #[test]
    fn test_xml_data_file_reader() {
        let content = r#"<?xml version="1.0"?>
<odoo>
    <data>
        <record id="state_be" model="res.country.state">
            <field name="name">Brussels</field>
            <field name="name@fr">Bruxelles</field>
            <field name="name@es_419">Bruselas</field>
            <field name="code">BE</field>
        </record>
        <record id="state_nl" model="res.country.state">
            <field name="name">Liège</field>
            <field name="name@fr_BE">Liège</field>
        </record>
    </data>
</odoo>
"#;
        let source = TranslationSource::named("base/data/res_country.xml", content.as_bytes());
        let reader = XMLDataFileReader::new(source, "base").unwrap();
        let rows: Vec<TranslationEntry> = reader.map(|row| row.unwrap()).collect();
        // langs sorted: es_419 < fr (ASCII)
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].lang.as_deref(), Some("es_419"));
        assert_eq!(rows[0].src.as_deref(), Some("Brussels"));
        assert_eq!(rows[0].value.as_deref(), Some("Bruselas"));
        assert_eq!(rows[1].lang.as_deref(), Some("fr"));
        assert_eq!(rows[1].value.as_deref(), Some("Bruxelles"));
        assert_eq!(rows[1].module.as_deref(), Some("base"));
        assert_eq!(rows[1].imd_name.as_deref(), Some("state_be"));
        assert_eq!(rows[1].imd_model.as_deref(), Some("res.country.state"));
        assert_eq!(rows[1].name.as_deref(), Some("res.country.state,name"));
        // the second record has no module in its id
        assert_eq!(rows[2].module.as_deref(), Some("base"));
        assert_eq!(rows[2].imd_name.as_deref(), Some("state_nl"));
    }

    #[test]
    fn test_xml_data_file_reader_invalid_xml() {
        // a broken file logs a warning and behaves like an empty <data/>
        let source = TranslationSource::named("x.xml", b"<not-closed".as_slice());
        let reader = XMLDataFileReader::new(source, "base").unwrap();
        assert_eq!(reader.count(), 0);
    }

    #[test]
    fn test_extract_spreadsheet_terms() {
        let content = r#"{
        "sheets": [
            {
                "cells": {
                    "A1": "=SUM(_t(\"Total\") )",
                    "A2": {"content": "=_t(\"Amount\")"},
                    "A3": "[My site](https://example.com)",
                    "A4": "plain text"
                },
                "figures": [
                    {"tag": "chart", "data": {"title": "My chart", "axesDesign": {"x": {"title": {"text": "Axis"}}, "y": {}}, "baselineDescr": {"text": "Baseline"}, "keyDescr": {"text": "Key"}}},
                    {"tag": "carousel", "data": {"title": {"text": "Carousel title"}, "items": [{"title": "Item one"}, {"other": 1}], "chartDefinitions": {"c1": {"title": {"text": "Chart def"}}}}}
                ]
            }
        ],
        "globalFilters": [{"label": "Filter label"}],
        "lists": {"l1": {"translateHeaders": true, "columns": [{"string": "Column"}, "notadict"]}, "l2": {"translateHeaders": false, "columns": [{"string": "Hidden"}]}}
    }"#;
        let source = TranslationSource::bytes(content.as_bytes());
        let messages = extract_spreadsheet_terms(&source, &[], &[], &Object::new()).unwrap();
        let texts: Vec<&str> = messages.iter().map(|(_, _, message, _)| message.as_str()).collect();
        for expected in [
            "Total",
            "Amount",
            "My site",
            "My chart",
            "Axis",
            "Baseline",
            "Key",
            "Carousel title",
            "Item one",
            "Chart def",
            "Filter label",
            "Column",
        ] {
            assert!(texts.contains(&expected), "missing {expected} in {texts:?}");
        }
        assert!(!texts.contains(&"plain text"));
        assert!(!texts.contains(&"Hidden"), "translateHeaders=false is skipped");
        // the lineno is 0 and funcname None, like the Python generator
        assert!(
            messages.iter().all(|(lineno, funcname, _, _)| *lineno == Some(0) && funcname.is_none())
        );
    }

    #[test]
    fn test_extract_spreadsheet_terms_missing_cells() {
        // Python raises KeyError on a sheet without 'cells'
        let source = TranslationSource::bytes(br#"{"sheets": [{}]}"#.as_slice());
        let err = extract_spreadsheet_terms(&source, &[], &[], &Object::new()).unwrap_err();
        assert!(err.to_string().contains("'cells'"));
    }
}
