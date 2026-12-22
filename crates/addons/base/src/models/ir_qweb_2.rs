//! Port of `odoo/addons/base/models/ir_qweb.py` lines 1719-3122 (unit base-ir-qweb-2).
//!
//! This is the **second part** of the `IrQweb` abstract model: every method
//! whose `def` lies between lines 1719 and 3122 of the Python file --
//! `_directives_eval_order` and the `_compile_directive_*` family (the
//! directive -> python-code generation), the rendering-time helpers
//! (`_render_attributes`, `_post_processing_att`, `_debug_trace`,
//! `_get_field`, `_get_widget`) and the asset-bundle helpers. The first part
//! (constants, helper classes, `_compile`, `_compile_expr`, the text-buffer
//! helpers, ...) lives in `ir_qweb.rs` (unit base-ir-qweb); the `render`
//! function and the `ir.qweb.field.*` converters live in `ir_qweb_render.rs`
//! (unit base-ir-qweb-render).
//!
//! The compilation pipeline and the asset helpers are large, so they are split
//! into topic submodules (`compile`, `rendering`, `assets`); this file holds
//! the shared [`CompileContext`] (the port of the Python `compile_context`
//! dict), the module-level constants the directives need, and the pure
//! extension `ModelDef`.
//!
//! Unit boundary: the `ir.qweb` methods defined before line 1719 of the
//! Python file (`_compile_expr`, `_compile_format`, `_append_text`,
//! `_flush_text`, `_rstrip_text`, `_is_static_node`, `_pre_processing_att`,
//! `_compile_bool`) live in `ir_qweb.rs` (unit base-ir-qweb); since the
//! integration pass the two units share THIS `CompileContext` definition, and
//! the seams at the bottom of `compile.rs` call those part-1 functions. The
//! constants below mirror module-level constants of the Python file owned by
//! unit base-ir-qweb; they are duplicated here (the port compiles, the
//! constants are equal) -- hoisting them into one place is optional cleanup.

use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;
use regex::Regex;

use odoo_tools::xml_utils::{serialize, XmlTree, XmlNode};

#[path = "ir_qweb_2/compile.rs"]
pub mod compile;
#[path = "ir_qweb_2/rendering.rs"]
pub mod rendering;
#[path = "ir_qweb_2/assets.rs"]
pub mod assets;

pub use assets::*;
pub use compile::*;
pub use rendering::*;

/// The logger name of the Python module (`logging.getLogger(__name__)`).
pub const LOGGER: &str = "odoo.addons.base.models.ir_qweb";

// ---------------------------------------------------------------------------
// Module-level constants of ir_qweb.py (defined before line 1719, owned by
// unit base-ir-qweb; duplicated here for standalone compilation).
// ---------------------------------------------------------------------------

/// `VOID_ELEMENTS` (ir_qweb.py:471).
pub const VOID_ELEMENTS: [&str; 16] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "keygen", "link", "menuitem",
    "meta", "param", "source", "track", "wbr",
];

/// `RSTRIP_REGEXP` (ir_qweb.py:476): the trailing `\n[ \t]*` of a chunk.
pub static RSTRIP_REGEXP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n[ \t]*$").unwrap());

/// `LSTRIP_REGEXP` (ir_qweb.py:477): the leading `[ \t]*\n` of a text.
pub static LSTRIP_REGEXP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[ \t]*\n").unwrap());

/// `FIRST_RSTRIP_REGEXP` (ir_qweb.py:478).
pub static FIRST_RSTRIP_REGEXP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\n[ \t]*)+(\n[ \t])").unwrap());

/// `VARNAME_REGEXP` (ir_qweb.py:479).
pub static VARNAME_REGEXP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").unwrap());

/// `SPECIAL_DIRECTIVES` (ir_qweb.py:487): attribute names used outside the
/// context of the QWeb -- the fixed set plus `MOVABLE_BRANDING`
/// (`ir_ui_view.py:33`, unit base-ir-ui-view).
pub const SPECIAL_DIRECTIVES: [&str; 10] = [
    "t-translation",
    "t-ignore",
    "t-title",
    "id",
    "name",
    "data-oe-model",
    "data-oe-id",
    "data-oe-field",
    "data-oe-xpath",
    "data-oe-source-id",
];

/// `T_CALL_SLOT` (ir_qweb.py:490): the name of the variable that holds the
/// `t-call` content of the caller in the called template.
pub const T_CALL_SLOT: &str = "0";

/// `WHITESPACE_REGEX` (ir_qweb.py:496).
pub static WHITESPACE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\s\x00-\x08\x0B\x0C\x0E-\x19]+").unwrap());

// ---------------------------------------------------------------------------
// small text helpers used by the compiled-code generation
// ---------------------------------------------------------------------------

/// `markupsafe.escape` on a str: the five HTML entities, replaced in the
/// order markupsafe does (&, <, >, ", ').
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// `urllib.parse.unquote_plus`: `%xx` sequences decoded as UTF-8 (with
/// replacement, like the Python default), `+` decoded as space.
pub fn unquote_plus(text: &str) -> String {
    let mut bytes: Vec<u8> = Vec::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '+' => bytes.push(b' '),
            '%' if chars.peek().is_some() => {
                let hex: String = chars.clone().take(2).collect();
                if hex.len() == 2 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                    chars.next();
                    chars.next();
                    bytes.push(u8::from_str_radix(&hex, 16).unwrap_or(b'%'));
                } else {
                    let mut buf = [0u8; 4];
                    bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
            _ => {
                let mut buf = [0u8; 4];
                bytes.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `MALICIOUS_SCHEMES(href)` (ir_qweb.py:495): whether any `javascript:`
/// scheme is NOT followed by an optional `window.`-qualified
/// `history.back()`. The regex crate has no look-ahead, so the negative
/// lookahead is applied by hand on each occurrence.
pub fn has_malicious_scheme(href: &str) -> bool {
    static SAFE_TAIL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(window\.)?history\.back\(\)$").unwrap());
    let lower = href.to_lowercase();
    let mut start = 0;
    while let Some(pos) = lower[start..].find("javascript:") {
        let rest = &href[start + pos + "javascript:".len()..];
        if !SAFE_TAIL.is_match(rest) {
            return true;
        }
        start += pos + 1;
    }
    false
}

/// `indent_code(code, level)` (ir_qweb.py:506, unit base-ir-qweb, duplicated
/// here so this unit compiles standalone):
/// `textwrap.indent(textwrap.dedent(code).strip(), ' ' * 4 * level)`.
pub fn indent_code(code: &str, level: usize) -> String {
    textwrap_indent(textwrap_dedent(code).trim(), &" ".repeat(4 * level))
}

/// `textwrap.dedent`: blank the whitespace-only lines (`^[ \t]+$`), take the
/// longest common prefix of the leading `[ \t]+` runs of the other lines and
/// strip it from the start of every line.
fn textwrap_dedent(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut margin: Option<String> = None;
    for line in &lines {
        // whitespace-only lines were blanked by the `^[ \t]+$` substitution
        // and do not contribute to the margin
        if line.chars().all(|c| c == ' ' || c == '\t') {
            continue;
        }
        let ws: String = line.chars().take_while(|&c| c == ' ' || c == '\t').collect();
        if ws.is_empty() {
            continue;
        }
        margin = Some(match margin {
            None => ws,
            Some(m) => {
                let mut common = String::new();
                for (a, b) in m.chars().zip(ws.chars()) {
                    if a != b {
                        break;
                    }
                    common.push(a);
                }
                common
            }
        });
    }
    let margin = margin.unwrap_or_default();
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    for line in &lines {
        if line.chars().all(|c| c == ' ' || c == '\t') {
            out.push(String::new());
        } else if !margin.is_empty() && line.starts_with(&margin) {
            out.push(line[margin.len()..].to_string());
        } else {
            out.push(line.to_string());
        }
    }
    out.join("\n")
}

/// `textwrap.indent(text, prefix)`: add `prefix` to the beginning of every
/// non-blank line (empty and whitespace-only lines are left alone).
fn textwrap_indent(text: &str, prefix: &str) -> String {
    text.split('\n')
        .map(|line| {
            if line.is_empty() || line.chars().all(char::is_whitespace) {
                line.to_string()
            } else {
                format!("{prefix}{line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// ---------------------------------------------------------------------------
// compile context (the port of the `compile_context` dict)
// ---------------------------------------------------------------------------

/// The namespaces in scope: `(prefix, definition)` pairs in order, the default
/// namespace using a `None` prefix (`compile_context['nsmap']`).
pub type NsMap = Vec<(Option<String>, String)>;

/// The unique-name generator: `compile_context['make_name']` is
/// `lambda prefix: f"{def_name}_{prefix}_{next(name_gen)}"` (ir_qweb.py:1176).
pub struct NameGen {
    def_name: String,
    counter: u64,
}

impl NameGen {
    /// `name_gen = count()` with the `def_name` of the template.
    pub fn new(def_name: impl Into<String>) -> NameGen {
        NameGen { def_name: def_name.into(), counter: 0 }
    }

    /// `compile_context['make_name'](prefix)`.
    pub fn make_name(&mut self, prefix: &str) -> String {
        let name = format!("{}_{}_{}", self.def_name, prefix, self.counter);
        self.counter += 1;
        name
    }
}

/// `compile_context['template_functions']`: the generated sub-functions,
/// insertion-ordered like the Python dict (assignment to an existing name
/// keeps its position).
#[derive(Default)]
pub struct FunctionMap(Vec<(String, Vec<String>)>);

impl FunctionMap {
    /// `template_functions[name] = code`.
    pub fn insert(&mut self, name: impl Into<String>, code: Vec<String>) {
        let name = name.into();
        match self.0.iter_mut().find(|(n, _)| *n == name) {
            Some((_, existing)) => *existing = code,
            None => self.0.push((name, code)),
        }
    }

    /// `name in template_functions`.
    pub fn contains(&self, name: &str) -> bool {
        self.0.iter().any(|(n, _)| n == name)
    }

    /// `template_functions.items()`, in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &(String, Vec<String>)> {
        self.0.iter()
    }
}

/// The port of the Python `compile_context` dict (ir_qweb.py:1117-1180, built
/// by `_generate_code` in unit base-ir-qweb): the state shared by the
/// compilation methods. The fields mirror the dict keys; the context entries
/// the compilation only reads (`dev_mode`, `profile`, `preserve_comments`,
/// `edit_translations`, ...) stay in `options`, exactly like the dict holds a
/// copy of `self.env.context`.
pub struct CompileContext {
    /// `compile_context['ref']`: the reference used to get the xml and etree
    /// (usually the template id); `None`, an id or an XML ID.
    pub ref_: Value,
    /// `compile_context['ref_name']`: the reference name or key (usually the
    /// template XML ID).
    pub ref_name: Option<String>,
    /// `compile_context['ref_xml']`: the str xml of the reference template.
    pub ref_xml: Option<String>,
    /// `compile_context['template']`: the identifier passed to `_compile`.
    pub template: Value,
    /// `compile_context['nsmap']`: the namespaces in scope.
    pub nsmap: NsMap,
    /// `compile_context['_qweb_error_path_xml']`: `(ref, path, xml)` of the
    /// last node being compiled -- mutable, like the Python list.
    pub qweb_error_path_xml: [Value; 3],
    /// `compile_context['make_name']`: the unique-name generator.
    pub make_name: NameGen,
    /// `compile_context['template_functions']`: the generated sub-functions,
    /// in insertion order (a Python dict).
    pub template_functions: FunctionMap,
    /// The position in `_directives_eval_order()`: the port of
    /// `compile_context['iter_directives']`. Nested `_compile_directives`
    /// calls continue from it, like the Python iterator they share.
    pub iter_directives: usize,
    /// `compile_context['qweb_attrs_created']`.
    pub qweb_attrs_created: bool,
    /// `compile_context['_text_concat']`: the textual chunks added by
    /// `_append_text` and flushed by `_flush_text` (unit base-ir-qweb).
    pub text_concat: Vec<String>,
    /// The remaining entries of the dict: the copy of `self.env.context`
    /// made by `_generate_code`.
    pub options: Object,
}

impl CompileContext {
    /// An empty context as `_generate_code` starts it; the template
    /// references (`ref`, `ref_name`, ...) are filled in by the caller
    /// (unit base-ir-qweb).
    pub fn new(def_name: impl Into<String>) -> CompileContext {
        CompileContext {
            ref_: null,
            ref_name: None,
            ref_xml: None,
            template: null,
            nsmap: Vec::new(),
            qweb_error_path_xml: [null, null, null],
            make_name: NameGen::new(def_name),
            template_functions: FunctionMap::default(),
            iter_directives: 0,
            qweb_attrs_created: false,
            text_concat: Vec::new(),
            options: Object::new(),
        }
    }

    /// The next directive of `compile_context['iter_directives']`
    /// (`next()` on the iterator).
    pub fn next_directive(&mut self) -> Option<&'static str> {
        let order = compile::directives_eval_order();
        let directive = order.get(self.iter_directives).copied();
        if directive.is_some() {
            self.iter_directives += 1;
        }
        directive
    }

    /// `compile_context.get(key)` truthiness for the boolean context flags
    /// (`dev_mode`, `profile`, `preserve_comments`).
    pub fn flag(&self, key: &str) -> bool {
        self.options.get(key).map(Value::is_truthy).unwrap_or(false)
    }
}

// ---------------------------------------------------------------------------
// element helpers standing in for lxml features the compiler uses
// ---------------------------------------------------------------------------

/// `el.prefix`: the namespace prefix of the element tag. `XmlNode::tag` gives
/// lxml's `prefix:local` form (Clark notation `{uri}local` when the element
/// has no prefix), so the prefix is the part before the last... first colon.
pub fn element_prefix<'d>(el: &XmlNode<'d>) -> Option<String> {
    let tag = el.tag()?;
    if tag.starts_with('{') {
        return None;
    }
    tag.split_once(':').map(|(prefix, _)| prefix.to_string())
}

/// `(etree.QName(el.tag).localname, el_tag)` where
/// `el_tag = unqualified_el_tag if not el.prefix else f'{el.prefix}:{el_tag}'`.
pub fn element_tags<'d>(el: &XmlNode<'d>) -> (String, String) {
    let unqualified_el_tag = el.local_name().to_string();
    let mut el_tag = unqualified_el_tag.clone();
    if let Some(prefix) = element_prefix(el) {
        el_tag = format!("{prefix}:{el_tag}");
    }
    (unqualified_el_tag, el_tag)
}

/// `etree.tostring(etree.Element(el.tag, el.attrib), encoding='unicode')`:
/// the debug xml of the element -- an open tag with its attributes only.
pub fn element_open_tag_xml<'d>(el: &XmlNode<'d>) -> OdooResult<String> {
    let tree = XmlTree::new();
    let probe = tree.create_element(&el.tag().unwrap_or_default());
    for (name, value) in el.attrib() {
        probe.set(&name, &value);
    }
    serialize::tostring(&probe)
}

/// `el.attrib.clear()`.
pub fn clear_attrib<'d>(el: &XmlNode<'d>) {
    for (name, _) in el.attrib() {
        el.remove_attribute(&name);
    }
}

/// `{el.attrib!r}` -- the attributes as a Python dict repr (used in the
/// profiling enter/leave calls of `_compile_directive`).
pub fn attrib_repr<'d>(el: &XmlNode<'d>) -> String {
    let pairs: Vec<String> = el
        .attrib()
        .iter()
        .map(|(k, v)| format!("{}: {}", Value::from(k).py_repr(), Value::from(v).py_repr()))
        .collect();
    format!("{{{}}}", pairs.join(", "))
}

/// `compile_context['root'].getpath(el)`: the XPath of the element. The tree
/// root is not needed to build it -- the parents are walked instead. Like
/// lxml, a positional predicate is emitted only when the tag is not unique
/// among its siblings.
pub fn getpath<'d>(el: &XmlNode<'d>) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut current = *el;
    loop {
        let tag = current.tag().unwrap_or_default();
        let mut same_tag_siblings = 0;
        let mut index = 1;
        if let Some(parent) = current.getparent() {
            for sibling in parent.element_children() {
                if sibling.tag().as_deref() == Some(tag.as_str()) {
                    same_tag_siblings += 1;
                    if sibling == current {
                        index = same_tag_siblings;
                    }
                }
            }
        }
        if same_tag_siblings > 1 {
            parts.push(format!("{tag}[{index}]"));
        } else {
            parts.push(tag);
        }
        match current.getparent() {
            Some(parent) => current = parent,
            None => break,
        }
    }
    parts.reverse();
    format!("/{}", parts.join("/"))
}

// ---------------------------------------------------------------------------
// the model definition: a pure extension of `ir.qweb`
// ---------------------------------------------------------------------------

/// `IrQweb` second part (unit base-ir-qweb-2): a pure extension of the
/// `ir.qweb` abstract model defined in `ir_qweb.rs` (unit base-ir-qweb).
/// Only the methods of this part are registered; the compilation pipeline
/// (element-taking) is exposed as free functions of the `compile` module, its
/// single entry point `_compile_root` being called by `_generate_code` of
/// unit base-ir-qweb (see the status file).
pub struct IrQweb;

impl ModelDef for IrQweb {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_directives_eval_order", directives_eval_order_m),
            Method::new("_post_processing_att", post_processing_att_m),
            Method::new("_render_attributes", render_attributes_m),
            Method::new("_get_widget", get_widget_m),
            Method::new("_get_asset_nodes", get_asset_nodes_m),
            Method::new("_get_asset_links", get_asset_links_m),
            // @tools.conditional('xml' not in tools.config['dev_mode'],
            //     api.ormcache('bundle', 'css', 'js', 'binary',
            //                  'tuple(sorted(assets_params.items()))', 'rtl',
            //                  'autoprefix', cache='assets'))
            // -- the cache is registered unconditionally; the key list uses the
            //   argument names (the port's ormcache has no callable keys).
            Method::new("_generate_asset_links_cache", generate_asset_links_cache_m)
                .ormcache("assets", &["bundle", "css", "js", "binary", "assets_params", "rtl", "autoprefix"]),
            Method::new("_get_asset_content", get_asset_content_m),
            Method::new("_get_asset_bundle", get_asset_bundle_m),
            Method::new("_links_to_nodes", links_to_nodes_m),
            Method::new("_link_to_node", link_to_node_m),
            Method::new("_generate_asset_links", generate_asset_links_m),
            Method::new("_get_asset_link_urls", get_asset_link_urls_m),
            Method::new("_pregenerate_assets_bundles", pregenerate_assets_bundles_m),
            Method::new("_get_bundles_to_pregenarate", get_bundles_to_pregenarate_m),
            Method::new("_get_bundles_from_views", get_bundles_from_views_m),
            Method::new("_get_lazy_bundles_from_js", get_lazy_bundles_from_js_m),
        ]
    }
}

/// The classes of this unit file, for `models::all()` (the pure extension of
/// `ir.qweb` of this part of the Python file).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrQweb)]
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_escape() {
        // markupsafe.escape replaces the five entities, & first
        assert_eq!(escape("a & b < c > d \" e ' f"), "a &amp; b &lt; c &gt; d &quot; e &#39; f");
        assert_eq!(escape("nothing"), "nothing");
        assert_eq!(escape(""), "");
    }

    #[test]
    fn test_unquote_plus() {
        assert_eq!(unquote_plus("a+b"), "a b");
        assert_eq!(unquote_plus("jav%61script%3Aalert"), "javascript:alert");
        assert_eq!(unquote_plus("100%"), "100%");
        // invalid UTF-8 is replaced, like the Python errors='replace'
        assert_eq!(unquote_plus("%ff"), "\u{fffd}");
    }

    #[test]
    fn test_has_malicious_scheme() {
        // MALICIOUS_SCHEMES = re.compile(r'javascript:(?!((window\.)?)history\.back\(\)$)', re.I)
        // -- a `.findall`, so any `javascript:` occurrence in the href counts,
        // wherever it stands in the URL.
        assert!(has_malicious_scheme("javascript:alert(1)"));
        assert!(has_malicious_scheme("JavaScript:doEvil()"));
        assert!(has_malicious_scheme("https://example.com/?x=javascript:none"));
        assert!(!has_malicious_scheme("javascript:history.back()"));
        assert!(!has_malicious_scheme("javascript:window.history.back()"));
        assert!(!has_malicious_scheme("regular href"));
    }

    #[test]
    fn test_indent_code() {
        // textwrap.indent(textwrap.dedent(code).strip(), ' ' * 4 * level)
        let code = "\n    if attrs:\n        yield attrs\n        attrs = None\n";
        assert_eq!(indent_code(code, 0), "if attrs:\n    yield attrs\n    attrs = None");
        assert_eq!(
            indent_code(code, 1),
            "    if attrs:\n        yield attrs\n        attrs = None"
        );
        // a single line is indented as a whole
        assert_eq!(indent_code("attrs = {}", 2), "        attrs = {}");
        // blank lines stay blank (textwrap.indent skips them)
        let code = "\n    a\n\n    b\n";
        assert_eq!(indent_code(code, 1), "    a\n\n    b");
    }

    #[test]
    fn test_getpath() {
        let tree = XmlTree::parse_str("<t><div/><span/><div/></t>").unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(getpath(&root), "/t");
        let children = root.element_children();
        assert_eq!(getpath(&children[0]), "/t/div[1]");
        assert_eq!(getpath(&children[1]), "/t/span");
        assert_eq!(getpath(&children[2]), "/t/div[2]");
    }

    #[test]
    fn test_element_tags() {
        let tree = XmlTree::parse_str("<t:t xmlns:t=\"urn:test\"><t:div/></t:t>").unwrap();
        let root = tree.root_element().unwrap();
        let (unqualified, el_tag) = element_tags(&root.element_children()[0]);
        assert_eq!(unqualified, "div");
        assert_eq!(el_tag, "t:div");
    }

    #[test]
    fn test_compile_context_next_directive() {
        // the iterator of the directives order is shared by the nested
        // `_compile_directives` calls: consuming it from a nested call leaves
        // nothing for the outer loop, exactly like the Python iterator
        let mut ctx = CompileContext::new("template_test_0");
        let mut seen = Vec::new();
        while let Some(directive) = ctx.next_directive() {
            seen.push(directive);
            if seen.len() == 3 {
                // a nested _compile_directives drains the iterator
                while ctx.next_directive().is_some() {}
                break;
            }
        }
        assert_eq!(seen, vec!["elif", "else", "debug"]);
        assert!(ctx.next_directive().is_none());
    }

    #[test]
    fn test_make_name() {
        // compile_context['make_name'] = lambda prefix: f"{def_name}_{prefix}_{next(name_gen)}"
        let mut ctx = CompileContext::new("template_web_layout_0");
        assert_eq!(ctx.make_name.make_name("t_set"), "template_web_layout_0_t_set_0");
        assert_eq!(ctx.make_name.make_name("t_call"), "template_web_layout_0_t_call_1");
    }
}
