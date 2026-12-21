//! Port of `odoo/addons/base/models/ir_qweb.py` lines 1417-1476 (unit
//! base-ir-qweb): the compile context and the helpers of the compilation —
//! `_append_text`, `_rstrip_text`, `_flush_text`, `_is_static_node`,
//! `_remove_translate_suffix` and `_pre_processing_att`.
//!
//! The Python `compile_context` is a dict threaded through the compilation;
//! the Rust port carries the same keys in [`CompileContext`]. The `root`
//! etree and the etrees themselves cannot live in the context across the
//! unit boundary (nodes borrow their tree): the code generation methods of
//! `engine.rs` walk the nodes directly, and `compile_context['root']` is
//! kept by the caller (see the unit status).

use odoo::prelude::*;
use odoo_tools::xml_utils::XmlNode;

use super::helpers::{python_repr, RSTRIP_REGEXP};
use super::pyexpr::_compile_to_str;

/// The `compile_context` dict the compilation methods share
/// (ir_qweb.py:1119-1180).
#[derive(Clone, Debug)]
pub struct CompileContext {
    /// `compile_context['ref']`: the reference used to call `_compile`
    /// (usually the template id).
    pub ref_: Value,
    /// `compile_context['ref_name']`: the reference name or key (usually the
    /// template xml id).
    pub ref_name: Option<String>,
    /// `compile_context['ref_xml']`: the str xml of the reference template,
    /// useful for debugging, dev mode and profiling.
    pub ref_xml: Option<String>,
    /// `compile_context['template']`: the identifier passed to `_compile`.
    pub template: Value,
    /// `compile_context['_qweb_error_path_xml']`: `[ref, path, xml]` of the
    /// last node being compiled (debugging and error messages).
    pub error_path_xml: (Option<Value>, Option<String>, Option<String>),
    /// `compile_context['nsmap']`: the inherited namespaces, prefix -> uri
    /// (insertion-ordered, like the python dict).
    pub nsmap: Vec<(String, String)>,
    /// the prefix of `compile_context['make_name']` (the def name).
    pub make_name_prefix: String,
    /// the counter of `compile_context['make_name']`.
    pub make_name_counter: usize,
    /// `compile_context['template_functions']`: generated code lines, by
    /// function name (insertion-ordered, like the python dict).
    pub template_functions: Vec<(String, Vec<String>)>,
    /// `compile_context['_text_concat']`: the textual chunks waiting to be
    /// flushed into one `yield`.
    pub text_concat: Vec<String>,
}

impl Default for CompileContext {
    /// An empty context; `Value` has no `Default`, the references start null
    /// like `compile_context.get(key, False)` reads.
    fn default() -> CompileContext {
        CompileContext {
            ref_: Value::Null,
            ref_name: None,
            ref_xml: None,
            template: Value::Null,
            error_path_xml: (None, None, None),
            nsmap: Vec::new(),
            make_name_prefix: String::new(),
            make_name_counter: 0,
            template_functions: Vec::new(),
            text_concat: Vec::new(),
        }
    }
}

impl CompileContext {
    /// `compile_context['make_name'](prefix)` (ir_qweb.py:1176): a unique
    /// name for a generated helper.
    pub fn make_name(&mut self, prefix: &str) -> String {
        let name = format!("{}_{}_{}", self.make_name_prefix, prefix, self.make_name_counter);
        self.make_name_counter += 1;
        name
    }
}

/// `_append_text(self, text, compile_context)` (ir_qweb.py:1419): add an item
/// (converted to a string) to the list. This will be concatenated and added
/// during a call to the `_flush_text` method, so that the template yields one
/// string containing all the parts.
pub fn _append_text(compile_context: &mut CompileContext, text: &str) {
    // _compile_to_str of a `str` cannot fail
    let text = _compile_to_str(&Value::from(text)).expect("_compile_to_str of a str cannot fail");
    compile_context.text_concat.push(text);
}

/// `_rstrip_text(self, compile_context)` (ir_qweb.py:1426): the text to flush
/// is right stripped, and the stripped content is returned.
pub fn _rstrip_text(compile_context: &mut CompileContext) -> String {
    let text_concat = &mut compile_context.text_concat;
    let Some(last) = text_concat.last_mut() else {
        return String::new();
    };
    let result = RSTRIP_REGEXP.find(last);
    let strip = result.map(|m| m.as_str().to_string()).unwrap_or_default();
    *last = RSTRIP_REGEXP.replace(last, "").into_owned();
    strip
}

/// `_flush_text(self, compile_context, level, rstrip=False)` (ir_qweb.py:1440):
/// concatenate all the textual chunks added by `_append_text` into a single
/// yield. If no text to flush, return an empty list. If rstrip the text is
/// right stripped.
pub fn _flush_text(compile_context: &mut CompileContext, level: usize, rstrip: bool) -> Vec<String> {
    if compile_context.text_concat.is_empty() {
        return Vec::new();
    }
    if rstrip {
        _rstrip_text(compile_context);
    }
    let text: String = std::mem::take(&mut compile_context.text_concat).join("");
    if text.is_empty() {
        return Vec::new();
    }
    vec![format!("{}yield {}", "    ".repeat(level), python_repr(&text))]
}

/// `_is_static_node(self, el, compile_context)` (ir_qweb.py:1460): test
/// whether the given element is purely static, i.e. there are no `t-*`
/// attributes, it does not require dynamic rendering for its attributes.
pub fn _is_static_node(el: &XmlNode, _compile_context: &CompileContext) -> bool {
    let tag = el.tag();
    let attrib = el.attrib();
    tag.as_deref() != Some("t")
        && !attrib.iter().any(|(name, _)| name == "groups")
        && !attrib
            .iter()
            .any(|(name, _)| name.starts_with("t-") && !matches!(name.as_str(), "t-tag-open" | "t-tag-close" | "t-inner-content"))
}

/// `_remove_translate_suffix(self, attrib)` (ir_qweb.py:1470): every
/// `key.translate` attribute becomes `key` (the translation flag is popped
/// and re-assigned, so it moves to the end like in a python dict).
pub fn _remove_translate_suffix(el: &XmlNode) {
    for (key, value) in el.attrib() {
        if let Some(base) = key.strip_suffix(".translate") {
            el.remove_attribute(&key);
            el.set(base, &value);
        }
    }
}

/// `_pre_processing_att(self, attrib)` (ir_qweb.py:1475).
pub fn _pre_processing_att(el: &XmlNode) {
    _remove_translate_suffix(el);
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use odoo_tools::xml_utils::XmlTree;

    use super::*;

    fn make_context() -> CompileContext {
        let mut ctx = CompileContext::default();
        ctx.make_name_prefix = "template_x".to_string();
        ctx
    }

    #[test]
    fn test_make_name() {
        let mut ctx = make_context();
        assert_eq!(ctx.make_name("if"), "template_x_if_0");
        assert_eq!(ctx.make_name("foreach"), "template_x_foreach_1");
    }

    #[test]
    fn test_append_and_flush_text() {
        let mut ctx = make_context();
        assert!(_flush_text(&mut ctx, 1, false).is_empty());
        _append_text(&mut ctx, "Hello ");
        _append_text(&mut ctx, "world");
        assert_eq!(_flush_text(&mut ctx, 1, false), vec!["    yield 'Hello world'"]);
        // the buffer is empty now
        assert!(_flush_text(&mut ctx, 1, false).is_empty());
    }

    #[test]
    fn test_flush_text_rstrip() {
        let mut ctx = make_context();
        _append_text(&mut ctx, "text\n  ");
        // 4 spaces per level
        assert_eq!(_flush_text(&mut ctx, 2, true), vec!["        yield 'text'"]);
    }

    #[test]
    fn test_flush_text_only_spaces() {
        let mut ctx = make_context();
        _append_text(&mut ctx, "\n  ");
        // right-stripping leaves an empty text: nothing to yield
        assert_eq!(_flush_text(&mut ctx, 1, true), Vec::<String>::new());
        // without rstrip the spaces are yielded
        _append_text(&mut ctx, "\n  ");
        assert_eq!(_flush_text(&mut ctx, 1, false), vec!["    yield '\\n  '"]);
    }

    #[test]
    fn test_rstrip_text() {
        let mut ctx = make_context();
        _append_text(&mut ctx, "a\n\t");
        let stripped = _rstrip_text(&mut ctx);
        assert_eq!(stripped, "\n\t");
        assert_eq!(ctx.text_concat, vec!["a"]);
        // no trailing whitespace: nothing stripped
        let stripped = _rstrip_text(&mut ctx);
        assert_eq!(stripped, "");
    }

    /// Run `f` on the root element of `xml` (the tree outlives the call).
    fn with_element<R>(xml: &str, f: impl FnOnce(&XmlNode) -> R) -> R {
        let tree = XmlTree::parse_str(xml).unwrap();
        let root = tree.root_element().unwrap();
        f(&root)
    }

    #[test]
    fn test_is_static_node() {
        let ctx = make_context();
        let cases = [
            ("<div class=\"a\">x</div>", true),
            ("<div>ok</div>", true),
            ("<t t-if=\"1\"/>", false),
            ("<t/>", false),
            ("<div t-att-x=\"1\"/>", false),
            ("<div t-out=\"x\"/>", false),
            // the technical directives added by _compile_node are static-safe
            ("<div t-tag-open=\"d\" t-tag-close=\"d\" t-inner-content=\"True\"/>", true),
            ("<div groups=\"base.group_user\"/>", false),
        ];
        for (xml, expected) in cases {
            with_element(xml, |root| {
                assert_eq!(_is_static_node(root, &ctx), expected, "{xml}");
            });
        }
    }

    #[test]
    fn test_remove_translate_suffix() {
        let ctx = make_context();
        with_element("<div t-att-x.translate=\"a\" t-attf-class.translate=\"b\" z=\"c\"/>", |root| {
            _pre_processing_att(root);
            let attrib: Vec<(String, String)> = root.attrib();
            // like a python dict pop+assign, the renamed attributes move to the end
            assert_eq!(
                attrib,
                vec![
                    ("z".to_string(), "c".to_string()),
                    ("t-att-x".to_string(), "a".to_string()),
                    ("t-attf-class".to_string(), "b".to_string()),
                ]
            );
        });
        // the context is accepted by _is_static_node but unused
        let _ = ctx;
    }
}
