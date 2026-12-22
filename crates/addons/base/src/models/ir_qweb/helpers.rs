//! Port of `odoo/addons/base/models/ir_qweb.py` lines 411-697 (unit
//! base-ir-qweb): the module-level constants, the module-level helper
//! functions and the `QWebError` / `QwebCallParameters` / `QwebStackFrame` /
//! `QwebContent` / `QwebJSON` helper classes.
//!
//! The unit boundary with `base-ir-qweb-render` (whose skeleton mentions lines
//! 499-693) follows the unit table of `porting/plans/ADDON_BRIEF.md`, which
//! assigns lines 1-1716 to `base-ir-qweb`: the helpers below are the ones the
//! `_render` / `_render_iterall` methods of this unit need.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;

use odoo::prelude::*;

// ---------------------------------------------------------------------------
// module constants (ir_qweb.py:416-496)
// ---------------------------------------------------------------------------

/// `VOID_ELEMENTS` (ir_qweb.py:471): HTML elements that never take a closing
/// tag.
pub const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "menuitem",
    "meta", "param", "source", "track", "wbr",
];

/// `el_tag in VOID_ELEMENTS`.
pub fn is_void_element(tag: &str) -> bool {
    VOID_ELEMENTS.contains(&tag)
}

/// The bare names of Python's `safe_eval._BUILTINS` (evaluation.py:336), the
/// tail of `ALLOWED_KEYWORD`. `_MONITORING_BUILTINS` only adds internal
/// markers of the unsafe-policy machinery: dropped (no Rust equivalent).
pub const _BUILTINS_NAMES: &[&str] = &[
    "__import__", "True", "False", "None", "bytes", "str", "unicode", "bool", "int", "float",
    "enumerate", "dict", "list", "tuple", "map", "abs", "min", "max", "sum", "reduce", "filter",
    "sorted", "round", "len", "repr", "set", "all", "any", "ord", "chr", "divmod", "isinstance",
    "range", "xrange", "zip", "Exception",
];

/// `ALLOWED_KEYWORD` (ir_qweb.py:475): terms allowed in addition to the
/// rendering values when compiling python expressions.
pub static ALLOWED_KEYWORD: LazyLock<std::collections::HashSet<&'static str>> = LazyLock::new(|| {
    const KEYWORDS: &[&str] = &[
        "False", "None", "True", "and", "as", "elif", "else", "for", "if", "in", "is", "not", "or",
    ];
    KEYWORDS.iter().chain(_BUILTINS_NAMES.iter()).copied().collect()
});

/// `RSTRIP_REGEXP` (ir_qweb.py:476).
pub static RSTRIP_REGEXP: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\n[ \t]*$").unwrap());
/// `LSTRIP_REGEXP` (ir_qweb.py:477).
pub static LSTRIP_REGEXP: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[ \t]*\n").unwrap());
/// `FIRST_RSTRIP_REGEXP` (ir_qweb.py:478).
pub static FIRST_RSTRIP_REGEXP: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^(\n[ \t]*)+(\n[ \t])").unwrap());
/// `VARNAME_REGEXP` (ir_qweb.py:479).
pub static VARNAME_REGEXP: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").unwrap());
/// `TO_VARNAME_REGEXP` (ir_qweb.py:480).
pub static TO_VARNAME_REGEXP: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"[^A-Za-z0-9_]+").unwrap());

/// `MOVABLE_BRANDING` of `ir_ui_view.py:33`, imported by `SPECIAL_DIRECTIVES`.
/// The list is duplicated here because the `ir.ui.view` module lives in
/// another porting unit; see "For the integrator" in the status file.
pub const MOVABLE_BRANDING: &[&str] = &[
    "data-oe-model",
    "data-oe-id",
    "data-oe-field",
    "data-oe-xpath",
    "data-oe-source-id",
];

/// `SPECIAL_DIRECTIVES` (ir_qweb.py:487): attribute names used outside the
/// context of the QWeb.
pub static SPECIAL_DIRECTIVES: LazyLock<std::collections::HashSet<&'static str>> = LazyLock::new(|| {
    const FIXED: &[&str] = &["t-translation", "t-ignore", "t-title", "id", "name"];
    FIXED.iter().chain(MOVABLE_BRANDING.iter()).copied().collect()
});

/// `T_CALL_SLOT` (ir_qweb.py:490): the variable name holding the content of
/// the `t-call` tag of the caller.
pub const T_CALL_SLOT: &str = "0";

/// `ETREE_TEMPLATE_REF = count()` (ir_qweb.py:492).
pub static ETREE_TEMPLATE_REF: AtomicUsize = AtomicUsize::new(0);

/// `next(ETREE_TEMPLATE_REF)`.
pub fn next_etree_template_ref() -> usize {
    ETREE_TEMPLATE_REF.fetch_add(1, Ordering::Relaxed)
}

/// `MALICIOUS_SCHEMES` (ir_qweb.py:495): only `javascript:` followed by
/// `history.back()` (optionally `window.`-qualified) is allowed; this is the
/// `findall` half. The `regex` crate has no look-ahead, so the scan is
/// spelled out: every case-insensitive `javascript:` whose remainder is not
/// exactly the allowed call is a match.
pub fn malicious_schemes(url: &str) -> Vec<String> {
    const SCHEME: &str = "javascript:";
    let mut out = Vec::new();
    let mut rest = url;
    while let Some(pos) = find_ignore_case(rest, SCHEME) {
        let after = &rest[pos + SCHEME.len()..];
        if after != "history.back()" && after != "window.history.back()" {
            out.push(rest[pos..pos + SCHEME.len()].to_string());
        }
        rest = after;
    }
    out
}

/// `re.finditer`-style case-insensitive search of `needle` in `haystack`.
fn find_ignore_case(haystack: &str, needle: &str) -> Option<usize> {
    haystack.to_lowercase().find(&needle.to_lowercase())
}

/// `WHITESPACE_REGEX` (ir_qweb.py:496).
pub static WHITESPACE_REGEX: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"[\s\x00-\x08\x0B\x0C\x0E-\x19]+").unwrap());

// ---------------------------------------------------------------------------
// module-level helper functions (ir_qweb.py:499-531)
// ---------------------------------------------------------------------------

/// `_id_or_xmlid(ref)` (ir_qweb.py:499): `int(ref)` when it looks like a
/// database id, the reference itself otherwise.
pub fn _id_or_xmlid(ref_: &Value) -> Value {
    match ref_.to_i64() {
        Some(id) => Value::from(id),
        None => ref_.clone(),
    }
}

/// `indent_code(code, level)` (ir_qweb.py:506): dedent, strip, then indent by
/// `4 * level` spaces to respect the python syntax.
pub fn indent_code(code: &str, level: usize) -> String {
    let prefix = " ".repeat(4 * level);
    textwrap_indent(&textwrap_dedent(code).trim(), &prefix)
}

/// `textwrap.dedent`: remove the common leading whitespace of every non-empty
/// line.
fn textwrap_dedent(code: &str) -> String {
    let margin = code
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0);
    let margin_bytes = margin;
    let mut out = String::with_capacity(code.len());
    for (i, line) in code.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let cut = line.len().min(margin_bytes);
        // only strip when the line is not blank (textwrap keeps blank lines
        // intact, including a possible trailing whitespace-only line)
        if line.trim().is_empty() {
            out.push_str(line);
        } else {
            out.push_str(&line[cut..]);
        }
    }
    out
}

/// `textwrap.indent(text, prefix)`: prefix every line, except the lines that
/// consist solely of whitespace.
fn textwrap_indent(text: &str, prefix: &str) -> String {
    let mut out = String::with_capacity(text.len() + prefix.len() * text.lines().count());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if !line.trim().is_empty() {
            out.push_str(prefix);
        }
        out.push_str(line);
    }
    out
}

/// `keep_query(*keep_params, **additional_params)` (ir_qweb.py:511): generate
/// a query string keeping the current request querystring's parameters.
///
/// Reads `odoo.http.request` (the query string and `werkzeug.urls.url_encode`)
/// which the porting unit does not have: `todo!()`.
pub fn keep_query(_keep_params: &[&str], _additional_params: Object) -> String {
    todo!("TODO(port): ir_qweb.py:511 keep_query uses odoo.http.request and werkzeug (unit http-core)")
}

// ---------------------------------------------------------------------------
// python repr
// ---------------------------------------------------------------------------

/// Python `repr()` of a `str` (single or double quotes, escapes like CPython).
pub fn python_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut out = String::with_capacity(s.len() + 2);
    out.push(quote);
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
}

// ---------------------------------------------------------------------------
// QWebError / QWebErrorInfo (ir_qweb.py:539-573)
// ---------------------------------------------------------------------------

/// `QWebErrorInfo` (ir_qweb.py:548): what is known about a rendering error.
#[derive(Clone, Debug, Default)]
pub struct QWebErrorInfo {
    /// `error`: `'{ErrorClassName}: {error}'`.
    pub error: String,
    /// `template`: the reference name (xml id) or None.
    pub template: Option<Value>,
    /// `ref`: the template id or None.
    pub ref_: Option<Value>,
    /// `path`: the xpath of the failing element.
    pub path: Option<String>,
    /// `element`: the xml of the failing element.
    pub element: Option<String>,
    /// `source`: the (ref, path, xml) of the compilation stack.
    pub source: Vec<(Value, String, String)>,
    /// `surrounding`: the generated code around the error (dev mode), `''`
    /// when absent.
    pub surrounding: String,
}

impl std::fmt::Display for QWebErrorInfo {
    /// `QWebErrorInfo.__str__` (ir_qweb.py:558).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut info = vec![self.error.clone()];
        if let Some(template) = &self.template {
            info.push(format!("Template: {template}"));
        }
        if let Some(ref_) = &self.ref_ {
            info.push(format!("Reference: {ref_}"));
        }
        if let Some(path) = &self.path {
            info.push(format!("Path: {path}"));
        }
        if let Some(element) = &self.element {
            info.push(format!("Element: {element}"));
        }
        if !self.source.is_empty() {
            let source = self
                .source
                .iter()
                .map(|(ref_, path, xml)| {
                    format!("({}, {}, {})", ref_.py_repr(), python_repr(path), python_repr(xml))
                })
                .collect::<Vec<_>>()
                .join("\n          ");
            info.push(format!("From: {source}"));
        }
        if !self.surrounding.is_empty() {
            info.push(format!("QWeb generated code:\n{}", self.surrounding));
        }
        write!(f, "{}", info.join("\n    "))
    }
}

/// `QWebError` (ir_qweb.py:539): an exception carrying a [`QWebErrorInfo`].
///
/// Python raises it as an exception; the port keeps the structure and raises
/// it as an internal `OdooError` with the rendered message (see
/// `into_odoo_error`).
#[derive(Clone, Debug)]
pub struct QWebError {
    /// `self.qweb`.
    pub qweb: QWebErrorInfo,
}

impl QWebError {
    /// `QWebError(qweb)`.
    pub fn new(qweb: QWebErrorInfo) -> QWebError {
        QWebError { qweb }
    }

    /// `str(error)`.
    pub fn message(&self) -> String {
        format!("Error while rendering the template:\n    {}", self.qweb)
    }

    /// Raise it as the port's error type (`except Exception` at the RPC layer
    /// turns a `QWebError` into a server-side error, not a `UserError`).
    pub fn into_odoo_error(self) -> OdooError {
        OdooError::internal(self.message())
    }
}

impl std::fmt::Display for QWebError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

// ---------------------------------------------------------------------------
// QwebCallParameters / QwebStackFrame / QwebContent (ir_qweb.py:576-677)
// ---------------------------------------------------------------------------

/// `scope: bool | Literal['root']` of `QwebCallParameters`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QwebScope {
    /// `False`
    #[default]
    False,
    /// `True`
    True,
    /// `'root'`
    Root,
}

/// `QwebCallParameters` (ir_qweb.py:576): what a compiled directive needs to
/// call a sub-template or defer a content.
#[derive(Clone, Debug)]
pub struct QwebCallParameters {
    /// `context`
    pub context: Object,
    /// `view_ref` (template id, xml id or t-name)
    pub view_ref: Value,
    /// `method`
    pub method: Option<String>,
    /// `values`
    pub values: Option<Object>,
    /// `root_values`
    pub root_values: Option<Object>,
    /// `scope`
    pub scope: QwebScope,
    /// `directive`
    pub directive: String,
    /// `path_xml`: `(ref, path, xml)` of the calling node
    pub path_xml: Option<(Value, String, String)>,
}

impl Default for QwebCallParameters {
    /// The empty parameters; `Value` has no `Default`, `view_ref` starts null.
    fn default() -> QwebCallParameters {
        QwebCallParameters {
            context: Object::new(),
            view_ref: Value::Null,
            method: None,
            values: None,
            root_values: None,
            scope: Default::default(),
            directive: String::new(),
            path_xml: None,
        }
    }
}

impl std::fmt::Display for QwebCallParameters {
    /// `QwebCallParameters.__repr__` (ir_qweb.py:586): a consistent log shape,
    /// with the context and values cleaned of their technical keys.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let context: Vec<String> = self
            .context
            .iter()
            .filter(|(k, _)| !k.starts_with('_'))
            .map(|(k, v)| format!("{}: {}", python_repr(k), v.py_repr()))
            .collect();
        let qweb_root_values = self
            .values
            .as_ref()
            .and_then(|v| v.get("__qweb_root_values"))
            .cloned()
            .unwrap_or(Value::Null);
        let values: Vec<String> = self
            .values
            .as_ref()
            .map(|v| {
                v.iter()
                    .filter(|(k, val)| {
                        k.as_str() != "__qweb_root_values"
                            && k.as_str() != "__qweb_attrs__"
                            && qweb_root_values.get(k) != Some(val)
                    })
                    .map(|(k, v)| format!("{}: {}", python_repr(k), v.py_repr()))
                    .collect()
            })
            .unwrap_or_default();
        write!(
            f,
            "<QwebCallParameters context={{{}}} view_ref={} method={} values={{{}}} scope={:?} directive={} path_xml={}>",
            context.join(", "),
            self.view_ref.py_repr(),
            match &self.method {
                Some(m) => python_repr(m),
                None => "None".to_string(),
            },
            values.join(", "),
            self.scope,
            python_repr(&self.directive),
            match &self.path_xml {
                Some(p) => format!("({}, {}, {})", p.0.py_repr(), python_repr(&p.1), python_repr(&p.2)),
                None => "None".to_string(),
            },
        )
    }
}

/// One item yielded by the rendering iterator:
/// `str | QwebCallParameters | QwebContent`.
pub enum RenderItem {
    /// a rendered fragment
    Str(String),
    /// deferred content (`QwebContent`)
    Content(QwebContent),
    /// a call of a sub-template (`QwebCallParameters`)
    Params(QwebCallParameters),
}

/// `QwebStackFrame` (ir_qweb.py:602): one level of the rendering stack.
pub struct QwebStackFrame {
    /// `params`
    pub params: RenderItem,
    /// `irQweb` -- the recordset the frame renders with
    pub ir_qweb: odoo_orm::records::Records,
    /// `iterator` -- the remaining items of the frame; the rendering engine of
    /// the Python compiles the template into python generators, the port keeps
    /// the remaining items in a vec until the engine exists.
    pub iterator: std::collections::VecDeque<RenderItem>,
    /// `values`
    pub values: Object,
    /// `options`
    pub options: Option<Object>,
}

impl std::fmt::Debug for QwebStackFrame {
    /// `QwebStackFrame.__repr__` (ir_qweb.py:609).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let params = match &self.params {
            RenderItem::Str(s) => format!("Str({})", python_repr(s)),
            RenderItem::Content(c) => format!("<QwebContent {}>", c.params),
            RenderItem::Params(p) => format!("{p}"),
        };
        write!(f, "<QwebStackFrame {params}>")
    }
}

/// The per-render `process` dict (ir_qweb.py:753): the compiled functions,
/// options and codes loaded so far. The maps are insertion-ordered `Vec`s of
/// pairs (the unit crate has no `indexmap` dependency; python dicts keep
/// their insertion order, so do these).
#[derive(Clone, Debug, Default)]
pub struct Process {
    /// `process['qweb_loaded_functions']`
    pub loaded_functions: Vec<(String, TemplateFunction)>,
    /// `process['qweb_loaded_options']`, keyed by the `str()` of the ref
    pub loaded_options: Object,
    /// `process['qweb_loaded_codes']`, keyed by the `str()` of the ref
    pub loaded_codes: Object,
}

/// One entry of the `template_functions` dict (ir_qweb.py:1095). Python
/// compiles the generated code into real generator functions with `eval`; the
/// Rust port has no eval, so the compiled functions stay *generated source*
/// until the QWeb engine executes them.
#[derive(Clone, Debug)]
pub enum TemplateFunction {
    /// the generated source of a `def {name}(self, values, root_values, process)` generator
    Source(String),
    /// `not_found_template` (ir_qweb.py:1075): the template could not be
    /// loaded; the function raises `error` (or logs and renders `''`).
    NotFound {
        /// the exception class name to raise (`Error`)
        error_kind: String,
        /// the error message (`message`)
        message: String,
        /// the python traceback captured at load time (`stack`)
        stack: String,
    },
}

/// `QwebContent` (ir_qweb.py:613): wraps a snippet to be used as a string
/// value or a fragment. String operations load the snippet; inserting it in
/// the document (`t-out="value"`) lets the params bubble up to
/// `_render_iterall`.
pub struct QwebContent {
    /// `irQweb`
    pub ir_qweb: odoo_orm::records::Records,
    /// `html`: the rendered snippet, once evaluated
    pub html: Option<String>,
    /// `params__`
    pub params: QwebCallParameters,
    /// `process__`
    pub process: Process,
}

impl QwebContent {
    /// `QwebContent.__str__` (ir_qweb.py:638): render the snippet once and
    /// cache it in `html`. The rendering needs the generator engine of
    /// `_render_iterall` (see the unit status).
    pub fn to_html(&mut self) -> String {
        if self.html.is_none() {
            let rendered = self.render_snippet();
            self.html = Some(rendered);
        }
        self.html.clone().unwrap_or_default()
    }

    /// The `self.irQweb._render_iterall(...)` call of `__str__`; the
    /// `irQweb` property also checks the thread dbname against the cursor,
    /// which the port (one cursor per environment) always satisfies.
    fn render_snippet(&mut self) -> String {
        let _ = (&self.ir_qweb, &self.params, &self.process);
        todo!(
            "TODO(port): ir_qweb.py:644 QwebContent.__str__ renders through _render_iterall (QWeb engine)"
        )
    }
}

impl std::fmt::Display for QwebContent {
    /// `QwebContent.__repr__` renders like `str()` in string contexts; the
    /// repr used by the logs is [`Debug`].
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.clone_for_display().to_html())
    }
}

impl QwebContent {
    fn clone_for_display(&self) -> QwebContent {
        QwebContent {
            ir_qweb: self.ir_qweb.clone(),
            html: self.html.clone(),
            params: self.params.clone(),
            process: self.process.clone(),
        }
    }
}

impl std::fmt::Debug for QwebContent {
    /// `QwebContent.__repr__` (ir_qweb.py:649).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<QwebContent {}>", self.params)
    }
}

// ---------------------------------------------------------------------------
// QwebJSON (ir_qweb.py:680-696)
// ---------------------------------------------------------------------------

/// `qwebJSON.dumps(value)` (ir_qweb.py:689): JSON of the template values,
/// where anything JSON cannot represent natively falls back to `str(obj)`
/// (mappings become dicts, binaries decode, `QwebContent` renders). The Rust
/// `Value::to_json` already lowers every non-JSON shape.
pub fn qweb_json_dumps(value: &Value) -> String {
    value.to_json().to_string()
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_void_elements() {
        assert!(is_void_element("br"));
        assert!(is_void_element("img"));
        assert!(!is_void_element("div"));
        assert!(!is_void_element("t"));
    }

    #[test]
    fn test_allowed_keyword() {
        for name in ["True", "False", "None", "and", "or", "not", "in", "is", "dict", "list", "len"] {
            assert!(ALLOWED_KEYWORD.contains(name), "{name} must be allowed");
        }
        for name in ["open", "eval", "values", "object", "request"] {
            assert!(!ALLOWED_KEYWORD.contains(name), "{name} must not be allowed");
        }
    }

    #[test]
    fn test_special_directives() {
        for name in ["t-translation", "t-ignore", "t-title", "id", "name", "data-oe-model", "data-oe-xpath"] {
            assert!(SPECIAL_DIRECTIVES.contains(name), "{name} must be special");
        }
        assert!(!SPECIAL_DIRECTIVES.contains("t-if"));
    }

    #[test]
    fn test_id_or_xmlid() {
        assert_eq!(_id_or_xmlid(&Value::from("33")), Value::from(33i64));
        assert_eq!(_id_or_xmlid(&Value::from(12)), Value::from(12i64));
        assert_eq!(_id_or_xmlid(&Value::from("web.layout")), Value::from("web.layout"));
    }

    #[test]
    fn test_indent_code() {
        // dedent removes only the COMMON leading whitespace (the "a" line has
        // none), strip, then indent EVERY non-blank line by 4 * level
        assert_eq!(indent_code("a\n    b", 0), "a\n    b");
        assert_eq!(indent_code("    a\n        b\n", 1), "    a\n        b");
        assert_eq!(indent_code("\n        x\n    ", 2), "        x");
    }

    #[test]
    fn test_python_repr() {
        assert_eq!(python_repr("abc"), "'abc'");
        assert_eq!(python_repr("it's"), "\"it's\"");
        assert_eq!(python_repr("a\"b"), "'a\"b'");
        assert_eq!(python_repr("a\nb"), "'a\\nb'");
        assert_eq!(python_repr(""), "''");
        assert_eq!(python_repr("100%"), "'100%'");
    }

    #[test]
    fn test_malicious_schemes() {
        assert_eq!(malicious_schemes("javascript:alert(1)"), vec!["javascript:".to_string()]);
        // javascript:history.back() is the one allowed scheme
        assert!(malicious_schemes("javascript:history.back()").is_empty());
        assert!(malicious_schemes("javascript:window.history.back()").is_empty());
        assert!(malicious_schemes("https://odoo.com").is_empty());
        // case-insensitive
        assert_eq!(malicious_schemes("JavaScript:x"), vec!["JavaScript:".to_string()]);
    }

    #[test]
    fn test_qweb_error_info_display() {
        let info = QWebErrorInfo {
            error: "KeyError: 't-as'".to_string(),
            template: Some(Value::from("web.layout")),
            ref_: Some(Value::from(12i64)),
            path: Some("/t/section".to_string()),
            element: Some("<t t-foreach=\"[3, 2, 1]\"/>".to_string()),
            source: vec![(Value::from(12i64), "/t".to_string(), "<t/>".to_string())],
            surrounding: String::new(),
        };
        let text = info.to_string();
        assert!(text.starts_with("KeyError: 't-as'\n    Template: web.layout\n    Reference: 12"));
        assert!(text.contains("Path: /t/section"));
        assert!(text.contains("Element: <t t-foreach=\"[3, 2, 1]\"/>"));
        assert!(text.contains("From: (12, '/t', '<t/>')"));
    }

    #[test]
    fn test_qweb_error_message() {
        let error = QWebError::new(QWebErrorInfo {
            error: "ValueError: boom".to_string(),
            ..Default::default()
        });
        assert_eq!(error.message(), "Error while rendering the template:\n    ValueError: boom");
    }

    #[test]
    fn test_qweb_call_parameters_repr() {
        let params = QwebCallParameters {
            context: vals! {"_unknown": 1, "lang": "en_US"},
            view_ref: Value::from("web.layout"),
            method: Some("template_x".to_string()),
            values: None,
            root_values: None,
            scope: QwebScope::False,
            directive: "t-call".to_string(),
            path_xml: None,
        };
        let text = format!("{params}");
        assert!(text.starts_with("<QwebCallParameters "));
        // technical context keys (leading '_') are filtered out
        assert!(text.contains("'lang': 'en_US'"));
        assert!(!text.contains("_unknown"));
        assert!(text.ends_with("directive='t-call' path_xml=None>"));
    }

    #[test]
    fn test_qweb_json_dumps() {
        assert_eq!(qweb_json_dumps(&v!({"a": 1})), r#"{"a":1}"#);
        assert_eq!(qweb_json_dumps(&v!(["x", 2])), r#"["x",2]"#);
    }

    #[test]
    fn test_next_etree_template_ref() {
        let first = next_etree_template_ref();
        let second = next_etree_template_ref();
        assert!(second > first);
    }
}
