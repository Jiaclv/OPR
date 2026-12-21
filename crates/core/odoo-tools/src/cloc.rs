//! Port of `odoo/tools/cloc.py` (unit: tools-g).
//!
//! `Cloc` counts the lines of code of a module directory (or of the modules
//! installed in a database), per language, with the exclusions Odoo applies
//! (tests, static libs, migrations, ...).
//!
//! Deviations from the Python source (also listed in the status file):
//! - `parse_py` counts the lines containing code outside comments and string
//!   literals instead of the start lines of the `ast` nodes: Python's `ast`
//!   module has no Rust equivalent. The results differ on lines that only
//!   close a bracket and continuation lines of docstrings.
//! - the js/scss/css comment regexes are matched with positions instead of a
//!   negative lookbehind (`(?<!\\)` is not supported by the `regex` crate).
//! - the manifest is read with a small Python-literal parser
//!   ([`py_literal_eval`]) standing in for `ast.literal_eval`.

use std::collections::HashSet;
use std::path::Path;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use serde_json::{Map, Value as Json};

use odoo::prelude::*;

/// `MANIFEST_NAMES` of `odoo.modules.module` (data, defined there).
const MANIFEST_NAMES: [&str; 2] = ["__manifest__.py", "__openerp__.py"];

pub const VERSION: i64 = 1;
pub const DEFAULT_EXCLUDE: [&str; 7] = [
    "__manifest__.py",
    "__openerp__.py",
    "tests/**/*",
    "static/lib/**/*",
    "static/tests/**/*",
    "migrations/**/*",
    "upgrades/**/*",
];
pub const STANDARD_MODULES: [&str; 4] = ["web", "web_enterprise", "test_themes", "base"];
pub const MAX_FILE_SIZE: i64 = 25 * 2_i64.pow(20); // 25 MB
pub const MAX_LINE_SIZE: usize = 100000;
pub const VALID_EXTENSION: [&str; 5] = [".py", ".js", ".xml", ".css", ".scss"];

/// The parse result of one file: `(code lines, total lines)`, or the failure
/// reason (the Python `(-1, message)` tuple).
#[derive(Debug, Clone, PartialEq)]
pub enum ClocCount {
    Counted(i64, i64),
    Failed(String),
}

/// An item counted inside a module: a file path, or a database record
/// (`("ir.actions.server", id, name)` tuples in Python).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ClocItem {
    Path(String),
    Record { model: String, id: i64, name: String },
}

impl ClocItem {
    /// The `display_name` used by `report_as_dict`.
    fn display_name(&self) -> String {
        match self {
            ClocItem::Path(path) => path.clone(),
            ClocItem::Record { name, .. } => name.clone(),
        }
    }
}

/// Count lines of code per module (`class Cloc`).
#[derive(Debug)]
pub struct Cloc {
    pub modules: IndexMap<String, IndexMap<ClocItem, (i64, i64)>>,
    pub code: IndexMap<String, i64>,
    pub total: IndexMap<String, i64>,
    pub errors: IndexMap<String, IndexMap<ClocItem, String>>,
    pub excluded: IndexMap<String, IndexMap<ClocItem, (i64, i64)>>,
    pub max_width: usize,
}

impl Default for Cloc {
    fn default() -> Self {
        Cloc {
            modules: IndexMap::new(),
            code: IndexMap::new(),
            total: IndexMap::new(),
            errors: IndexMap::new(),
            excluded: IndexMap::new(),
            max_width: 70,
        }
    }
}

impl Cloc {
    pub fn new() -> Self {
        Self::default()
    }

    // ----------------------------------------------------------------------
    // Parse
    // ----------------------------------------------------------------------

    /// `parse_xml(s)`.
    pub fn parse_xml(&self, s: &str) -> ClocCount {
        let s = format!("{}\n", s.trim());
        // Unbalanced xml comments inside a CDATA are not supported, and xml
        // comments inside a CDATA will (wrongly) be considered as comment
        let total = s.matches('\n').count() as i64;
        static XML_COMMENT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
        static BLANK_LINE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s*\n\s*").unwrap());
        let s = XML_COMMENT_RE.replace_all(&s, "");
        let s = BLANK_LINE_RE.replace_all(&s, "\n").trim_start().to_string();
        ClocCount::Counted(s.matches('\n').count() as i64, total)
    }

    /// `parse_py(s)`.
    ///
    /// The Python version counts the start lines of the `ast` nodes; there is
    /// no Python parser here, so the lines that carry code outside comments
    /// and string literals are counted instead.
    pub fn parse_py(&self, s: &str) -> ClocCount {
        let s = format!("{}\n", s.trim());
        let mut counted: i64 = 0;
        let mut line_has_code = false;
        // quote char of the triple-quoted string we are inside, if any
        let mut triple: Option<char> = None;
        let bytes: Vec<char> = s.chars().collect();
        let n = bytes.len();
        let mut i = 0;
        while i < n {
            let c = bytes[i];
            if let Some(quote) = triple {
                if c == '\n' {
                    i += 1;
                    continue;
                }
                if c == quote && i + 2 < n && bytes[i + 1] == quote && bytes[i + 2] == quote {
                    triple = None;
                    i += 3;
                    continue;
                }
                if c == '\\' {
                    i += 2; // skip the escaped character
                } else {
                    i += 1;
                }
                continue;
            }
            match c {
                '\n' => {
                    if line_has_code {
                        counted += 1;
                        line_has_code = false;
                    }
                    i += 1;
                }
                '#' => {
                    // comment: skip to the end of the line
                    while i < n && bytes[i] != '\n' {
                        i += 1;
                    }
                }
                '\'' | '"' => {
                    line_has_code = true;
                    if i + 2 < n && bytes[i + 1] == c && bytes[i + 2] == c {
                        triple = Some(c);
                        i += 3;
                    } else {
                        // single-line string: skip to the closing quote
                        i += 1;
                        while i < n && bytes[i] != c && bytes[i] != '\n' {
                            i += if bytes[i] == '\\' { 2 } else { 1 };
                        }
                        i += 1; // the closing quote
                    }
                }
                c if c.is_whitespace() => i += 1,
                _ => {
                    line_has_code = true;
                    i += 1;
                }
            }
        }
        if triple.is_some() {
            // an unterminated triple-quoted string is a SyntaxError in Python
            return ClocCount::Failed("Syntax Error".to_string());
        }
        ClocCount::Counted(counted, s.matches('\n').count() as i64)
    }

    /// `parse_c_like(s, regex)`.
    ///
    /// Based on https://stackoverflow.com/questions/241327. The strings are
    /// matched first and kept; the comments are replaced by a space. The
    /// Python `(?<!\\)` lookbehind of the js block-comment alternative is
    /// emulated by checking the character before the match.
    fn parse_c_like(&self, s: &str, pattern: &Regex, block_comment_lookbehind: bool) -> ClocCount {
        let s = format!("{}\n", s.trim());
        let total = s.matches('\n').count() as i64;
        // To avoid to use too much memory we don't try to count file with
        // very large line, usually minified file
        if s.lines().any(|l| l.chars().count() > MAX_LINE_SIZE) {
            return ClocCount::Failed("Max line size exceeded".to_string());
        }
        let mut out = String::with_capacity(s.len());
        let mut last = 0usize;
        for m in pattern.find_iter(&s) {
            let (start, end) = (m.start(), m.end());
            let text = &s[start..end];
            if text.starts_with('/') {
                // a comment, replaced by a space — unless it is a block
                // comment opening right after a backslash (the Python
                // negative lookbehind): keep the text then
                if !(block_comment_lookbehind && text.starts_with("/*") && start > 0 && s.as_bytes()[start - 1] == b'\\') {
                    out.push_str(&s[last..start]);
                    out.push(' ');
                    last = end;
                    continue;
                }
            }
            // a string literal: kept as is
            out.push_str(&s[last..end]);
            last = end;
        }
        out.push_str(&s[last..]);
        static BLANK_LINE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\s*\n\s*").unwrap());
        let out = BLANK_LINE_RE.replace_all(&out, "\n").trim_start().to_string();
        ClocCount::Counted(out.matches('\n').count() as i64, total)
    }

    /// `parse_js(s)`.
    pub fn parse_js(&self, s: &str) -> ClocCount {
        static JS_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r#"(?sm)//.*?$|/\*.*?\*/|'(\\.|[^\\'])*'|"(\\.|[^\\"])*""#).unwrap());
        self.parse_c_like(s, &JS_RE, true)
    }

    /// `parse_scss(s)`.
    pub fn parse_scss(&self, s: &str) -> ClocCount {
        static SCSS_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r#"(?sm)//.*?$|/\*.*?\*/|'(?:\\.|[^\\'])*'|"(?:\\.|[^\\"])*""#).unwrap());
        self.parse_c_like(s, &SCSS_RE, false)
    }

    /// `parse_css(s)`.
    pub fn parse_css(&self, s: &str) -> ClocCount {
        static CSS_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r#"(?sm)/\*.*?\*/|'(?:\\.|[^\\'])*'|"(?:\\.|[^\\"])*""#).unwrap());
        self.parse_c_like(s, &CSS_RE, false)
    }

    /// `parse(s, ext)`.
    pub fn parse(&self, s: &str, ext: &str) -> Option<ClocCount> {
        match ext {
            ".py" => Some(self.parse_py(s)),
            ".js" => Some(self.parse_js(s)),
            ".xml" => Some(self.parse_xml(s)),
            ".css" => Some(self.parse_css(s)),
            ".scss" => Some(self.parse_scss(s)),
            _ => None,
        }
    }

    // ----------------------------------------------------------------------
    // Enumeration
    // ----------------------------------------------------------------------

    /// `book(module, item='', count=(0, 0), exclude=False)`.
    pub fn book(&mut self, module: &str, item: Option<ClocItem>, count: ClocCount, exclude: bool) {
        match &count {
            ClocCount::Failed(message) => {
                self.errors
                    .entry(module.to_string())
                    .or_default()
                    .insert(item.unwrap_or(ClocItem::Path(String::new())), message.clone());
            }
            ClocCount::Counted(code_lines, total_lines) if exclude && item.is_some() => {
                let item = item.unwrap();
                self.excluded
                    .entry(module.to_string())
                    .or_default()
                    .insert(item, (*code_lines, *total_lines));
            }
            ClocCount::Counted(code_lines, total_lines) => {
                self.modules.entry(module.to_string()).or_default();
                if let Some(item) = &item {
                    self.modules
                        .get_mut(module)
                        .unwrap()
                        .insert(item.clone(), (*code_lines, *total_lines));
                }
                *self.code.entry(module.to_string()).or_insert(0) += code_lines;
                *self.total.entry(module.to_string()).or_insert(0) += total_lines;
                self.max_width = self
                    .max_width
                    .max(module.chars().count())
                    .max(item.map(|i| i.display_name().chars().count()).unwrap_or(0) + 4);
            }
        }
    }

    /// `count_path(path, exclude=None)`.
    pub fn count_path(&mut self, path: &str, exclude: Option<HashSet<String>>) -> OdooResult<()> {
        let path = path.trim_end_matches('/');
        let mut exclude_list: Vec<String> = Vec::new();
        for manifest_name in MANIFEST_NAMES {
            let manifest_path = Path::new(path).join(manifest_name);
            let Ok(content) = std::fs::read(&manifest_path) else {
                continue;
            };
            // Decode using latin1: the chars not correctly decoded have no
            // impact on how many lines will be counted
            let manifest: String = content.iter().map(|&b| b as char).collect();
            exclude_list.extend(DEFAULT_EXCLUDE.iter().map(|s| s.to_string()));
            match py_literal_eval(&manifest) {
                Ok(literal) => {
                    for key in ["cloc_exclude", "demo", "demo_xml"] {
                        if let Some(PyLiteral::List(items)) = literal.get(key) {
                            exclude_list.extend(items.iter().filter_map(PyLiteral::as_str).map(str::to_string));
                        }
                    }
                    break;
                }
                Err(_) => continue,
            }
        }
        let mut exclude = exclude.unwrap_or_default();
        for i in exclude_list.iter().filter(|s| !s.is_empty()) {
            if i.contains("..") {
                return Err(OdooError::internal(format!(
                    "Invalid exclusion path '{i}': '..' is not allowed. Use a normalized path."
                )));
            }
            // exclude.update(str(p) for p in pathlib.Path(path).glob(i))
            let re = Regex::new(&format!("^{}$", glob_to_regex(i))).unwrap();
            for entry in walkdir::WalkDir::new(path).into_iter().filter_map(Result::ok) {
                let relative = entry
                    .path()
                    .strip_prefix(path)
                    .unwrap_or(entry.path())
                    .to_string_lossy()
                    .replace('\\', "/");
                if re.is_match(&relative) {
                    exclude.insert(format!("{path}/{relative}"));
                }
            }
        }

        let module_name = Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or("");
        self.book(module_name, None, ClocCount::Counted(0, 0), false);
        for entry in walkdir::WalkDir::new(path).into_iter().filter_map(Result::ok) {
            if !entry.file_type().is_file() {
                continue;
            }
            let file_path = entry.path().to_string_lossy().replace('\\', "/");
            if exclude.contains(&file_path) {
                continue;
            }
            let ext = Path::new(&file_path)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| format!(".{}", e.to_lowercase()))
                .unwrap_or_default();
            if !VALID_EXTENSION.contains(&ext.as_str()) {
                continue;
            }
            let Ok(metadata) = std::fs::metadata(entry.path()) else {
                continue;
            };
            if metadata.len() as i64 > MAX_FILE_SIZE {
                self.book(module_name, Some(ClocItem::Path(file_path)), ClocCount::Failed("Max file size exceeded".to_string()), false);
                continue;
            }
            let Ok(content) = std::fs::read(entry.path()) else {
                continue;
            };
            let content: String = content.iter().map(|&b| b as char).collect();
            let count = self.parse(&content, &ext).unwrap_or(ClocCount::Counted(0, 0));
            self.book(module_name, Some(ClocItem::Path(file_path)), count, false);
        }
        Ok(())
    }

    /// `count_modules(env)`.
    pub fn count_modules(&mut self, _env: &Value) {
        todo!("TODO(port): cloc.py:165 uses odoo.modules.Manifest.for_addon and env['ir.module.module'] (units modules-db / orm-*)")
    }

    /// `count_customization(env)`.
    pub fn count_customization(&mut self, _env: &Value) {
        todo!("TODO(port): cloc.py:183 uses odoo.tools.sql.SQL and the ORM environment for ir.actions.server / ir.model.fields / ir.ui.view / ir.attachment (units tools-sql / orm-*)")
    }

    /// `count_env(env)`.
    pub fn count_env(&mut self, _env: &Value) {
        todo!("TODO(port): cloc.py:289 calls count_modules and count_customization, which both need the ORM environment (units modules-db / orm-*)")
    }

    /// `count_database(database)`.
    pub fn count_database(&mut self, _database: &str) {
        todo!("TODO(port): cloc.py:293 uses odoo.modules.registry.Registry and api.Environment (units modules-db / orm-*)")
    }

    // ----------------------------------------------------------------------
    // Report
    // ----------------------------------------------------------------------

    /// `report(verbose=False, width=None)`: render the report as text.
    ///
    /// (The Python version `print()`s the result; here it is returned.)
    pub fn report(&self, verbose: bool, width: Option<usize>) -> String {
        let format_item = |item: &ClocItem, module: &str| -> String {
            match item {
                ClocItem::Path(path) => path.clone(),
                ClocItem::Record { model, id, name } => match model.as_str() {
                    "ir.ui.view" => format!("{module}/views/{name}.xml"),
                    "ir.attachment" => name.clone(),
                    _ => format!("{model}/{id}: {name}"),
                },
            }
        };
        // Prepare format
        let width = match width {
            Some(0) | None => self.max_width.min(terminal_columns() - 24),
            Some(w) => w,
        };
        let hr = format!("{}\n", "-".repeat(width + 24));
        let fmt = |k: &str, lines: &str, other: &str, code: &str| -> String {
            format!("{k:<width$}{lines:>8}{other:>8}{code:>8}\n")
        };

        // Render
        let mut s = fmt("Odoo cloc", "Line", "Other", "Code");
        s.push_str(&hr);
        let mut modules: Vec<&String> = self.modules.keys().collect();
        modules.sort();
        for m in modules {
            let counts = &self.modules[m];
            let code = self.code[m];
            let total = self.total[m];
            s.push_str(&fmt(m, &total.to_string(), &(total - code).to_string(), &code.to_string()));
            if verbose {
                let mut items: Vec<(&ClocItem, &(i64, i64))> = counts.iter().collect();
                items.sort_by_key(|(_, (code, _))| std::cmp::Reverse(*code));
                for (i, (code, total)) in items {
                    s.push_str(&fmt(&format!("    {}", format_item(i, m)), &total.to_string(), &(total - code).to_string(), &code.to_string()));
                }
            }
        }
        s.push_str(&hr);
        let total: i64 = self.total.values().sum();
        let code: i64 = self.code.values().sum();
        s.push_str(&fmt("", &total.to_string(), &(total - code).to_string(), &code.to_string()));

        if !self.excluded.is_empty() && verbose {
            let mut ex = fmt("Excluded", "Line", "Other", "Code");
            ex.push_str(&hr);
            let mut modules: Vec<&String> = self.excluded.keys().collect();
            modules.sort();
            for m in modules {
                let mut items: Vec<(&ClocItem, &(i64, i64))> = self.excluded[m].iter().collect();
                items.sort_by_key(|(_, (code, _))| std::cmp::Reverse(*code));
                for (i, (code, total)) in items {
                    ex.push_str(&fmt(&format!("    {}", format_item(i, m)), &total.to_string(), &(total - code).to_string(), &code.to_string()));
                }
            }
            ex.push_str(&hr);
            s.push_str(&ex);
        }

        if !self.errors.is_empty() {
            let mut e = "\nErrors\n\n".to_string();
            let mut modules: Vec<&String> = self.errors.keys().collect();
            modules.sort();
            for m in modules {
                e.push_str(&format!("{m}\n"));
                let mut items: Vec<&ClocItem> = self.errors[m].keys().collect();
                items.sort();
                for i in items {
                    e.push_str(&fmt(&format!("    {}", format_item(i, m)), &self.errors[m][i], "", ""));
                }
            }
            s.push_str(&e);
        }
        s
    }

    /// `report_as_dict()`: the report as JSON.
    pub fn report_as_dict(&self) -> Json {
        let mut records: Vec<Json> = Vec::new();
        for (billable, modules) in [(true, &self.modules), (false, &self.excluded)] {
            for (module, pseudo_records) in modules {
                for (pseudo_record, counts) in pseudo_records {
                    let mut record = Map::new();
                    record.insert("module".to_string(), Json::from(module.clone()));
                    record.insert("display_name".to_string(), Json::from(pseudo_record.display_name()));
                    record.insert("code_lines".to_string(), Json::from(counts.0));
                    record.insert("all_lines".to_string(), Json::from(counts.1));
                    record.insert("billable".to_string(), Json::from(billable));
                    if let ClocItem::Record { model, id, name } = pseudo_record {
                        record.insert("model".to_string(), Json::from(model.clone()));
                        record.insert("id".to_string(), Json::from(*id));
                        record.insert("display_name".to_string(), Json::from(name.clone()));
                    }
                    records.push(Json::from(record));
                }
            }
        }
        Json::Object({
            let mut out = Map::new();
            out.insert("records".to_string(), Json::from(records));
            out.insert("total_billable".to_string(), Json::from(self.code.values().sum::<i64>()));
            out.insert("total_lines".to_string(), Json::from(self.total.values().sum::<i64>()));
            out
        })
    }
}

/// `shutil.get_terminal_size()[0]`: the `COLUMNS` environment variable, or
/// the 80-column fallback.
fn terminal_columns() -> usize {
    std::env::var("COLUMNS").ok().and_then(|c| c.parse().ok()).unwrap_or(80)
}

/// Translate a `pathlib.Path.glob` pattern into a regex source. `*` does not
/// cross directory separators, `**` matches any number of directories
/// (including none, for a leading `**/`).
fn glob_to_regex(pattern: &str) -> String {
    let mut out = String::new();
    let mut chars = pattern.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' => {
                if chars.peek() == Some(&'*') {
                    chars.next();
                    if chars.peek() == Some(&'/') {
                        chars.next();
                        out.push_str("(?:.*/)?");
                    } else {
                        out.push_str(".*");
                    }
                } else {
                    out.push_str("[^/]*");
                }
            }
            '?' => out.push_str("[^/]"),
            _ => out.push_str(&regex::escape(&c.to_string())),
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Minimal Python literal parser (a stand-in for ast.literal_eval)
// ---------------------------------------------------------------------------

/// A Python literal value, the subset of `ast.literal_eval` needed to read
/// the manifest files.
#[derive(Debug, Clone, PartialEq)]
pub enum PyLiteral {
    Str(String),
    Bytes(Vec<u8>),
    Int(i64),
    Float(f64),
    Bool(bool),
    None,
    List(Vec<PyLiteral>),
    Tuple(Vec<PyLiteral>),
    Set(Vec<PyLiteral>),
    Dict(Vec<(PyLiteral, PyLiteral)>),
}

impl PyLiteral {
    /// `d.get(key)` on a dict literal.
    pub fn get(&self, key: &str) -> Option<&PyLiteral> {
        match self {
            PyLiteral::Dict(pairs) => pairs.iter().find_map(|(k, v)| match k {
                PyLiteral::Str(s) if s == key => Some(v),
                _ => None,
            }),
            _ => None,
        }
    }

    /// The value, if it is a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            PyLiteral::Str(s) => Some(s),
            _ => None,
        }
    }
}

/// `ast.literal_eval(source)`: evaluate a Python literal (numbers, strings,
/// bytes, containers) or fail with an error like the Python `ValueError`.
/// Size-limited like the patched `ast.literal_eval`
/// (`odoo/_monkeypatches/ast.py`) — see
/// [`crate::_monkeypatches::ast::check_size`].
pub fn py_literal_eval(source: &str) -> OdooResult<PyLiteral> {
    crate::_monkeypatches::ast::check_size(source)?;
    let mut parser = PyLiteralParser { chars: source.chars().collect(), pos: 0 };
    parser.skip_spaces_and_newlines();
    let value = parser.parse_value()?;
    parser.skip_spaces_and_newlines();
    if parser.pos != parser.chars.len() {
        return Err(PyLiteralParser::bad_literal());
    }
    Ok(value)
}

struct PyLiteralParser {
    chars: Vec<char>,
    pos: usize,
}

impl PyLiteralParser {
    fn bad_literal() -> OdooError {
        OdooError::internal("malformed node or string (ast.literal_eval)")
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn skip_spaces_and_newlines(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, c: char) -> OdooResult<()> {
        if self.peek() == Some(c) {
            self.pos += 1;
            Ok(())
        } else {
            Err(Self::bad_literal())
        }
    }

    fn parse_value(&mut self) -> OdooResult<PyLiteral> {
        self.skip_spaces_and_newlines();
        match self.peek() {
            Some('[') => self.parse_list(),
            Some('(') => self.parse_tuple(),
            Some('{') => self.parse_dict_or_set(),
            Some(c) if c == '\'' || c == '"' => Ok(PyLiteral::Str(self.parse_string(None)?)),
            Some(c) if c.is_ascii_digit() => self.parse_number(None),
            Some(c @ ('+' | '-')) => {
                self.pos += 1;
                let sign = if c == '-' { -1i64 } else { 1i64 };
                self.parse_number(Some(sign))
            }
            Some(_) => self.parse_name(),
            None => Err(Self::bad_literal()),
        }
    }

    fn parse_name(&mut self) -> OdooResult<PyLiteral> {
        let start = self.pos;
        while matches!(self.peek(), Some(c) if c.is_ascii_alphabetic() || c == '_') {
            self.pos += 1;
        }
        match &self.chars[start..self.pos].iter().collect::<String>()[..] {
            "True" => Ok(PyLiteral::Bool(true)),
            "False" => Ok(PyLiteral::Bool(false)),
            "None" => Ok(PyLiteral::None),
            "b" | "B" | "u" | "U" | "r" | "R" | "rb" | "Rb" | "bR" | "br" | "BR" | "Br" | "rB" | "RB" => {
                // a bytes or prefixed string literal
                let raw = start != self.pos && matches!(self.chars[start..self.pos].iter().next_back(), Some('r') | Some('R'));
                let bytes = self.chars[start..self.pos].iter().any(|c| *c == 'b' || *c == 'B');
                let value = self.parse_string(Some(raw))?;
                Ok(if bytes { PyLiteral::Bytes(value.into_bytes()) } else { PyLiteral::Str(value) })
            }
            _ => Err(Self::bad_literal()),
        }
    }

    /// Parse a (possibly triple-quoted) string; `raw` selects the `r'...'`
    /// escape handling.
    fn parse_string(&mut self, raw: Option<bool>) -> OdooResult<String> {
        let raw = raw.unwrap_or(false);
        let quote = self.peek().ok_or_else(Self::bad_literal)?;
        if quote != '\'' && quote != '"' {
            return Err(Self::bad_literal());
        }
        let triple = self.chars.get(self.pos + 1) == Some(&quote) && self.chars.get(self.pos + 2) == Some(&quote);
        self.pos += if triple { 3 } else { 1 };
        let mut out = String::new();
        loop {
            let Some(c) = self.peek() else { return Err(Self::bad_literal()) };
            if c == quote {
                if triple {
                    if self.chars.get(self.pos + 1) == Some(&quote) && self.chars.get(self.pos + 2) == Some(&quote) {
                        self.pos += 3;
                        return Ok(out);
                    }
                } else {
                    self.pos += 1;
                    return Ok(out);
                }
                out.push(c);
                self.pos += 1;
            } else if c == '\\' && !raw {
                self.pos += 1;
                let Some(escaped) = self.peek() else { return Err(Self::bad_literal()) };
                self.pos += 1;
                match escaped {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'a' => out.push('\u{7}'),
                    'b' => out.push('\u{8}'),
                    'f' => out.push('\u{c}'),
                    'v' => out.push('\u{b}'),
                    '0'..='7' => {
                        // octal escape, up to 3 digits (the first consumed)
                        let mut value: u32 = escaped.to_digit(8).unwrap();
                        for _ in 0..2 {
                            match self.peek().and_then(|d| d.to_digit(8)) {
                                Some(d) => {
                                    value = value * 8 + d;
                                    self.pos += 1;
                                }
                                None => break,
                            }
                        }
                        out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                    }
                    'x' => {
                        let mut value = 0u32;
                        for _ in 0..2 {
                            match self.peek().and_then(|d| d.to_digit(16)) {
                                Some(d) => {
                                    value = value * 16 + d;
                                    self.pos += 1;
                                }
                                None => return Err(Self::bad_literal()),
                            }
                        }
                        out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                    }
                    'u' | 'U' => {
                        let digits = if escaped == 'u' { 4 } else { 8 };
                        let mut value = 0u32;
                        for _ in 0..digits {
                            match self.peek().and_then(|d| d.to_digit(16)) {
                                Some(d) => {
                                    value = value * 16 + d;
                                    self.pos += 1;
                                }
                                None => return Err(Self::bad_literal()),
                            }
                        }
                        out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
                    }
                    other => {
                        // unknown escape: Python keeps the backslash
                        out.push('\\');
                        out.push(other);
                    }
                }
            } else if c == '\\' && raw {
                // a raw string keeps the backslash but it escapes the next
                // character for the string termination
                out.push('\\');
                self.pos += 1;
                if let Some(next) = self.peek() {
                    out.push(next);
                    self.pos += 1;
                }
            } else if c == '\n' && !triple {
                return Err(Self::bad_literal());
            } else {
                out.push(c);
                self.pos += 1;
            }
        }
    }

    fn parse_number(&mut self, sign: Option<i64>) -> OdooResult<PyLiteral> {
        let start = self.pos;
        // 0x / 0o / 0b prefixes
        if self.peek() == Some('0')
            && matches!(self.chars.get(self.pos + 1), Some('x') | Some('X') | Some('o') | Some('O') | Some('b') | Some('B'))
        {
            let base = match self.chars[self.pos + 1] {
                'x' | 'X' => 16,
                'o' | 'O' => 8,
                _ => 2,
            };
            self.pos += 2;
            let digits_start = self.pos;
            while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_') {
                self.pos += 1;
            }
            let digits: String = self.chars[digits_start..self.pos].iter().filter(|c| **c != '_').collect();
            let value = i64::from_str_radix(&digits, base).map_err(|_| Self::bad_literal())?;
            return Ok(PyLiteral::Int(sign.unwrap_or(1) * value));
        }
        while matches!(self.peek(), Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == '.') {
            self.pos += 1;
        }
        let text: String = self.chars[start..self.pos].iter().filter(|c| **c != '_').collect();
        if text.contains('.') || text.contains('e') || text.contains('E') {
            let value: f64 = text.parse().map_err(|_| Self::bad_literal())?;
            Ok(PyLiteral::Float(sign.map(|s| s as f64 * value).unwrap_or(value)))
        } else {
            let value: i64 = text.parse().map_err(|_| Self::bad_literal())?;
            Ok(PyLiteral::Int(sign.unwrap_or(1) * value))
        }
    }

    fn parse_list(&mut self) -> OdooResult<PyLiteral> {
        self.expect('[')?;
        let mut items = Vec::new();
        loop {
            self.skip_spaces_and_newlines();
            if self.peek() == Some(']') {
                self.pos += 1;
                return Ok(PyLiteral::List(items));
            }
            items.push(self.parse_value()?);
            self.skip_spaces_and_newlines();
            match self.peek() {
                Some(',') => self.pos += 1,
                Some(']') => {}
                _ => return Err(Self::bad_literal()),
            }
        }
    }

    fn parse_tuple(&mut self) -> OdooResult<PyLiteral> {
        self.expect('(')?;
        let mut items = Vec::new();
        loop {
            self.skip_spaces_and_newlines();
            if self.peek() == Some(')') {
                self.pos += 1;
                return Ok(PyLiteral::Tuple(items));
            }
            items.push(self.parse_value()?);
            self.skip_spaces_and_newlines();
            match self.peek() {
                Some(',') => self.pos += 1,
                Some(')') => {}
                _ => return Err(Self::bad_literal()),
            }
        }
    }

    fn parse_dict_or_set(&mut self) -> OdooResult<PyLiteral> {
        self.expect('{')?;
        let mut pairs: Vec<(PyLiteral, PyLiteral)> = Vec::new();
        let mut items: Vec<PyLiteral> = Vec::new();
        let mut is_dict = false;
        loop {
            self.skip_spaces_and_newlines();
            if self.peek() == Some('}') {
                self.pos += 1;
                return Ok(if is_dict { PyLiteral::Dict(pairs) } else { PyLiteral::Set(items) });
            }
            let key = self.parse_value()?;
            self.skip_spaces_and_newlines();
            if self.peek() == Some(':') {
                is_dict = true;
                self.pos += 1;
                let value = self.parse_value()?;
                pairs.push((key, value));
            } else {
                items.push(key);
            }
            self.skip_spaces_and_newlines();
            match self.peek() {
                Some(',') => self.pos += 1,
                Some('}') => {}
                _ => return Err(Self::bad_literal()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Expectations generated with the Python implementation.
    #[test]
    fn parse_xml_matches_python() {
        let cloc = Cloc::new();
        for (input, want) in [
            ("<a>\n  <b>text</b>\n</a>\n", ClocCount::Counted(3, 3)),
            ("<a>\n<!-- comment\nline2 -->\n<b/>\n</a>\n", ClocCount::Counted(3, 5)),
            ("  <a/>\n\n\n  <b/>\n", ClocCount::Counted(2, 4)),
        ] {
            assert_eq!(cloc.parse_xml(input), want, "input {input:?}");
        }
    }

    /// Expectations generated with the Python implementation.
    #[test]
    fn parse_c_like_matches_python() {
        let cloc = Cloc::new();
        for (input, js, css) in [
            (
                "// a comment\nlet a = 1; // another\n/* multi\nline */let b = 2;\n",
                ClocCount::Counted(2, 4),
                ClocCount::Counted(3, 4),
            ),
            (
                "let url = 'http://x.com';\nlet re = /a\\/b/;\n",
                ClocCount::Counted(2, 2),
                ClocCount::Counted(2, 2),
            ),
            (
                "a { color: #fff; /* comment */ }\nb { background: url(\"img.png\"); }\n",
                ClocCount::Counted(2, 2),
                ClocCount::Counted(2, 2),
            ),
            ("str = 'a\\'b'; // comment\n", ClocCount::Counted(1, 1), ClocCount::Counted(1, 1)),
        ] {
            assert_eq!(cloc.parse_js(input), js, "js {input:?}");
            assert_eq!(cloc.parse_css(input), css, "css {input:?}");
        }
    }

    #[test]
    fn parse_py_skips_comments_and_docstrings() {
        let cloc = Cloc::new();
        let source = "#!/usr/bin/env python\n# a comment\n\nimport odoo\n\n\nclass A:\n    \"\"\"Doc\n    string\"\"\"\n\n    def f(self):\n        return '''x\ny'''\n";
        // code lines: import, class, the docstring start, def, return —
        // the same distinct lines the Python ast-based count yields here
        let counted = cloc.parse_py(source);
        assert_eq!(counted, ClocCount::Counted(5, 13), "{counted:?}");
        // unterminated triple quote: Syntax Error, like Python
        assert_eq!(cloc.parse_py("a = '''\n"), ClocCount::Failed("Syntax Error".to_string()));
    }

    #[test]
    fn py_literal_eval_basics() {
        let literal = py_literal_eval(
            r#"{'name': 'test module', 'version': '1.0', 'depends': ['base', 'web'], 'data': ['a.xml', 'b.xml'], 'installable': True, 'price': 12.5, 'demo': [], 'sequence': 3, 'description': """Multi\nline""", 'auto_install': False, 'license': 'LGPL-3'}"#,
        )
        .unwrap();
        assert_eq!(literal.get("name").and_then(PyLiteral::as_str), Some("test module"));
        assert_eq!(literal.get("version").and_then(PyLiteral::as_str), Some("1.0"));
        assert_eq!(literal.get("sequence"), Some(&PyLiteral::Int(3)));
        assert_eq!(literal.get("price"), Some(&PyLiteral::Float(12.5)));
        assert_eq!(literal.get("installable"), Some(&PyLiteral::Bool(true)));
        assert_eq!(literal.get("auto_install"), Some(&PyLiteral::Bool(false)));
        assert_eq!(literal.get("license").and_then(PyLiteral::as_str), Some("LGPL-3"));
        assert_eq!(
            literal.get("depends"),
            Some(&PyLiteral::List(vec![PyLiteral::Str("base".to_string()), PyLiteral::Str("web".to_string())]))
        );
        assert_eq!(literal.get("demo"), Some(&PyLiteral::List(vec![])));
        assert_eq!(literal.get("description").and_then(PyLiteral::as_str), Some("Multi\nline"));
        // raw strings, escapes, tuples
        assert_eq!(py_literal_eval(r"r'a\nb'").unwrap(), PyLiteral::Str("a\\nb".to_string()));
        assert_eq!(py_literal_eval(r"'a\tb'").unwrap(), PyLiteral::Str("a\tb".to_string()));
        assert_eq!(py_literal_eval("(1, 2)").unwrap(), PyLiteral::Tuple(vec![PyLiteral::Int(1), PyLiteral::Int(2)]));
        assert_eq!(py_literal_eval("{'x': None, 'y': b'ab'}").unwrap(), PyLiteral::Dict(vec![
            (PyLiteral::Str("x".to_string()), PyLiteral::None),
            (PyLiteral::Str("y".to_string()), PyLiteral::Bytes(vec![b'a', b'b'])),
        ]));
        // not a literal
        assert!(py_literal_eval("odoo.tools.function()").is_err());
    }

    #[test]
    fn count_path_counts_a_module() {
        let cloc = Cloc::new();
        assert_eq!(cloc.max_width, 70);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().replace('\\', "/");
        fs::create_dir_all(dir.path().join("models")).unwrap();
        fs::create_dir_all(dir.path().join("static/lib")).unwrap();
        fs::create_dir_all(dir.path().join("tests")).unwrap();
        fs::write(dir.path().join("__manifest__.py"), r"{'name': 'test', 'cloc_exclude': ['models/private.py']}").unwrap();
        fs::write(dir.path().join("models/a.py"), "import odoo\n\nclass A:\n    pass\n").unwrap();
        fs::write(dir.path().join("models/private.py"), "secret = 1\n").unwrap();
        fs::write(dir.path().join("static/lib/big.js"), "var x = 1;\n").unwrap();
        fs::write(dir.path().join("tests/test_a.py"), "def test():\n    pass\n").unwrap();
        fs::write(dir.path().join("data.xml"), "<a/>\n").unwrap();
        fs::write(dir.path().join("readme.txt"), "ignored\n").unwrap();

        let mut cloc = Cloc::new();
        cloc.count_path(&root, None).unwrap();
        let module = dir.path().file_name().unwrap().to_string_lossy().to_string();
        // modules: data.xml and models/a.py. The manifest itself, tests/ and
        // static/lib/ come from DEFAULT_EXCLUDE; models/private.py from the
        // manifest's cloc_exclude; readme.txt is not a valid extension.
        // (count_path silently skips excluded files, like the Python source:
        // the `excluded` bucket only gets records from count_customization.)
        let items = &cloc.modules[&module];
        assert_eq!(items.len(), 2, "{items:?}");
        assert_eq!(items[&ClocItem::Path(format!("{root}/models/a.py"))], (3, 4));
        assert_eq!(items[&ClocItem::Path(format!("{root}/data.xml"))], (1, 1));
        assert_eq!(cloc.code[&module], 4);
        assert_eq!(cloc.total[&module], 5);
        assert!(cloc.excluded.is_empty());
        assert_eq!(cloc.report_as_dict()["total_billable"], Json::from(4));
        assert_eq!(cloc.report_as_dict()["total_lines"], Json::from(5));
    }

    #[test]
    fn report_renders_the_table() {
        let mut cloc = Cloc::new();
        cloc.book("m1", None, ClocCount::Counted(3, 5), false);
        cloc.book("m1", Some(ClocItem::Path("m1/a.py".to_string())), ClocCount::Counted(3, 5), false);
        cloc.book("m1", Some(ClocItem::Path("m1/b.js".to_string())), ClocCount::Failed("Syntax Error".to_string()), false);
        cloc.book("m1", Some(ClocItem::Path("m1/lib.js".to_string())), ClocCount::Counted(1, 2), true);
        let report = cloc.report(false, Some(30));
        let lines: Vec<&str> = report.lines().collect();
        assert!(lines[0].contains("Odoo cloc") && lines[0].contains("Line"), "{report}");
        assert!(lines[2].contains("m1"), "{report}");
        // the totals line (after the last hr): 10 lines, 4 other, 6 code
        assert!(lines[4].ends_with("      10       4       6"), "{report}");
        let verbose = cloc.report(true, Some(30));
        assert!(verbose.contains("m1/a.py"), "{verbose}");
        assert!(verbose.contains("Excluded"), "{verbose}");
        let errors = cloc.report(false, Some(30));
        assert!(errors.contains("Errors"), "{errors}");
        assert!(errors.contains("Syntax Error"), "{errors}");
    }

    #[test]
    fn glob_patterns() {
        let to_set = |path: &str, patterns: &[&str]| -> HashSet<String> {
            let mut out = HashSet::new();
            for pattern in patterns {
                let re = Regex::new(&format!("^{}$", glob_to_regex(pattern))).unwrap();
                for entry in walkdir::WalkDir::new(path).into_iter().filter_map(Result::ok) {
                    let relative = entry.path().strip_prefix(path).unwrap_or(entry.path()).to_string_lossy().replace('\\', "/");
                    if re.is_match(&relative) {
                        out.insert(format!("{path}/{relative}"));
                    }
                }
            }
            out
        };
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("tests/sub")).unwrap();
        fs::create_dir_all(dir.path().join("static/lib/x")).unwrap();
        fs::write(dir.path().join("__manifest__.py"), "").unwrap();
        fs::write(dir.path().join("tests/a.py"), "").unwrap();
        fs::write(dir.path().join("tests/sub/b.py"), "").unwrap();
        fs::write(dir.path().join("static/lib/x/c.js"), "").unwrap();
        let root = dir.path().to_string_lossy().replace('\\', "/");
        let got = to_set(&root, &["tests/**/*", "static/lib/**/*", "__manifest__.py"]);
        assert!(got.contains(&format!("{root}/tests/a.py")), "{got:?}");
        assert!(got.contains(&format!("{root}/tests/sub/b.py")), "{got:?}");
        assert!(got.contains(&format!("{root}/static/lib/x/c.js")), "{got:?}");
        assert!(got.contains(&format!("{root}/__manifest__.py")), "{got:?}");
        // plus the intermediate directories (tests/sub, static/lib/x)
        assert_eq!(got.len(), 6);
        // the anchors are added by the call sites
        assert_eq!(glob_to_regex("a?.py"), r"a[^/]\.py");
    }
}
