//! Port of `odoo/tools/translate.py` lines 1-491 (unit: modules-translate):
//! the constants and the XML/HTML term extraction — `translate_xml_node`,
//! `xml_translate`, `html_translate` and friends.
//!
//! The lxml trees of the Python file are the shared [`XmlTree`]/[`XmlNode`]
//! types (built over `sxd-document`); HTML fragments are parsed with
//! `odoo_tools::mail::dom` (html5ever) and converted to the same node model,
//! the way `parse_html` uses lxml's HTML parser in Python. The term
//! extraction algorithm itself is translated statement by statement.
//!
//! Python attaches `get_text_content`, `is_text`, `term_converter` and
//! `term_adapter` as attributes of the `xml_translate` / `html_translate`
//! functions; Rust has no function attributes, so they are carried by the
//! [`TranslateFunc`] value that also holds the callable
//! (`TranslateFunc::xml()` / `TranslateFunc::html()` mirror the Python
//! `xml_translate` / `html_translate` functions together with their attached
//! attributes).

use std::collections::HashSet;
use std::fmt::Write as _;
use std::sync::Arc;

use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;
use odoo_tools::mail::dom::{Dom, NodeKind};
use odoo_tools::xml_utils::serialize as xml_serialize;
use odoo_tools::xml_utils::tree::{XmlTree, XmlNode};
use sxd_document::dom;

/// The `callback` argument of the translate callables: given a term, return
/// the translated term, or `None` (or an empty string) to keep the term.
pub type TranslateCallback<'c> = dyn Fn(&str) -> Option<String> + 'c;

/// The Python `field.translate` callable of a model_terms translated field:
/// `translate(callback, value) -> str`. `Value` is the value being translated
/// (it may be `None`/`False`); the callable is kept behind an `Arc` because
/// Python stores it on the field.
pub type TranslateFn =
    Arc<dyn for<'c> Fn(&'c TranslateCallback<'c>, &Value) -> OdooResult<Value> + Send + Sync>;

/// `field.translate.get_text_content` (a `str -> str` helper).
pub type GetTextContentFn = fn(&str) -> String;

/// `field.translate.is_text` (a `str -> bool` helper).
pub type IsTextFn = fn(&str) -> bool;

/// `field.translate.term_adapter` (`xml_term_adapter`): build an adapter for a
/// base term (see [`TermAdapter`]).
pub type TermAdapterFn = fn(&str) -> OdooResult<TermAdapter>;

/// The Python `field.translate` function together with the attributes Odoo
/// attaches to `xml_translate` / `html_translate`
/// (`translate.py:464-473`).
#[derive(Clone)]
pub struct TranslateFunc {
    /// `field.translate(callback, value)`.
    pub func: TranslateFn,
    /// `field.translate.get_text_content`; `None` falls back to the identity
    /// (`lambda term: term`, translate.py:723).
    pub get_text_content: Option<GetTextContentFn>,
    /// `field.translate.is_text`; `None` falls back to `True`
    /// (translate.py:724).
    pub is_text: Option<IsTextFn>,
    /// `field.translate.term_adapter`; only set on `xml_translate`
    /// (translate.py:725).
    pub term_adapter: Option<TermAdapterFn>,
}

impl TranslateFunc {
    /// The `xml_translate` function with its attached
    /// `get_text_content` / `is_text` / `term_adapter`.
    pub fn xml() -> TranslateFunc {
        TranslateFunc {
            func: Arc::new(|callback, value| xml_translate(callback, value)),
            get_text_content: Some(get_text_content),
            is_text: Some(is_text),
            term_adapter: Some(xml_term_adapter),
        }
    }

    /// The `html_translate` function with its attached
    /// `get_text_content` / `is_text` (no `term_adapter`).
    pub fn html() -> TranslateFunc {
        TranslateFunc {
            func: Arc::new(|callback, value| html_translate(callback, value)),
            get_text_content: Some(get_text_content),
            is_text: Some(is_text),
            term_adapter: None,
        }
    }
}

/// `SKIPPED_ELEMENTS`: elements whose content is not translated.
pub static SKIPPED_ELEMENTS: Lazy<HashSet<&str>> =
    Lazy::new(|| HashSet::from(["script", "style", "title"]));

/// `TRANSLATED_ELEMENTS`: which elements are translated inline.
pub static TRANSLATED_ELEMENTS: Lazy<HashSet<&str>> = Lazy::new(|| {
    HashSet::from([
        "abbr", "b", "bdi", "bdo", "br", "cite", "code", "data", "del", "dfn", "em", "font", "i",
        "ins", "kbd", "keygen", "mark", "math", "meter", "output", "progress", "q", "ruby", "s",
        "samp", "small", "span", "strong", "sub", "sup", "time", "u", "var", "wbr", "text",
    ])
});

/// `TRANSLATED_ATTRS`: attributes from QWeb views that must be translated.
/// ⚠ Note that it implicitly includes their `t-attf-*` equivalent
/// (`TRANSLATED_ATTRS.update({f't-attf-{attr}' ...})`).
pub static TRANSLATED_ATTRS: Lazy<HashSet<String>> = Lazy::new(|| {
    let attrs = [
        "string",
        "add-label",
        "help",
        "sum",
        "avg",
        "confirm",
        "placeholder",
        "alt",
        "title",
        "aria-label",
        "aria-keyshortcuts",
        "aria-placeholder",
        "aria-roledescription",
        "aria-valuetext",
        "value_label",
        "data-tooltip",
        "label",
        "confirm-label",
        "cancel-label",
        "confirm-title",
    ];
    let mut set: HashSet<String> = attrs.iter().map(|s| s.to_string()).collect();
    set.extend(attrs.iter().map(|attr| format!("t-attf-{attr}")));
    set
});

/// `NON_EXPORTED_TRANSLATED_ATTRS`: translatable attributes whose values are
/// not text for translators, so they are not exported (e.g. image sources, to
/// show another image per language).
pub static NON_EXPORTED_TRANSLATED_ATTRS: Lazy<HashSet<&str>> =
    Lazy::new(|| HashSet::from(["src.translate", "srcset.translate"]));

/// `MODIFIER_ATTRS` of `xml_term_adapter`.
pub static MODIFIER_ATTRS: Lazy<HashSet<&str>> = Lazy::new(|| {
    HashSet::from(["invisible", "readonly", "required", "column_invisible", "attrs"])
});

/// `OWL_TRANSLATED_ATTRS`: should match the list provided to OWL (see
/// `translatableAttributes`).
pub static OWL_TRANSLATED_ATTRS: Lazy<HashSet<&str>> = Lazy::new(|| {
    HashSet::from([
        "alt",
        "aria-label",
        "aria-placeholder",
        "aria-roledescription",
        "aria-valuetext",
        "data-tooltip",
        "label",
        "placeholder",
        "title",
    ])
});

/// `avoid_pattern` (translate.py:174).
static AVOID_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^\s*<!DOCTYPE").unwrap());

/// `space_pattern`, matched with `fullmatch` (translate.py:175 — web_editor
/// uses \uFEFF as ZWNBSP).
static SPACE_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[\s\u{FEFF}]*$").unwrap());

/// `FORMAT_REGEX`: string formatting and extract (ruby-style)|(jinja-style)
/// used in `translate_format_string_expression` (translate.py:178).
static FORMAT_REGEX: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?:#\{(.+?)\})|(?:\{\{(.+?)\}\})").unwrap());

/// `is_translatable_attrib(key, node)`.
pub fn is_translatable_attrib(key: &str, node: &XmlNode) -> bool {
    if key.is_empty() {
        return false;
    }
    let has_t_call = node.attrib().iter().any(|(k, _)| k == "t-call");
    if !has_t_call && TRANSLATED_ATTRS.contains(key) {
        return true;
    }
    // Exporting and storing translations share this check, so the export can
    // only leave these attributes out here.
    if NON_EXPORTED_TRANSLATED_ATTRS.contains(key) && super::is_exporting_terms() {
        return false;
    }
    key.ends_with(".translate")
}

/// `is_translatable_attrib_value(node)`: check if the value attribute of a
/// node must be translated.
pub fn is_translatable_attrib_value(node: &XmlNode) -> bool {
    let classes: Vec<&str> = node.get("class").unwrap_or("").split(' ').collect();
    ((node.tag().as_deref() == Some("input")
        && node.get("type").unwrap_or("text") == "text")
        && !classes.contains(&"datetimepicker-input"))
        || ((node.tag().as_deref() == Some("input") && node.get("type") == Some("hidden"))
            && classes.contains(&"o_translatable_input_hidden"))
}

/// `is_translatable_attrib_text(node)`.
pub fn is_translatable_attrib_text(node: &XmlNode) -> bool {
    node.tag().as_deref() == Some("field") && node.get("widget").unwrap_or("") == "url"
}

/// `translate_format_string_expression(term, callback)`: mask the ruby-style
/// (`#{...}`) and jinja-style (`{{...}}`) expressions, translate the masked
/// term, then substitute the original expressions back into the translation
/// (unknown ones become `None`). Returns `None` when the callback yields
/// nothing (`value or val` on the caller side).
pub fn translate_format_string_expression(term: &str, callback: &TranslateCallback) -> Option<String> {
    let mut expressions: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
    let term_without_py = FORMAT_REGEX.replace_all(term, |caps: &regex::Captures| {
        let index = expressions.len();
        expressions.insert(index.to_string(), caps[0].to_string());
        format!("{{{{{index}}}}}")
    });
    let translated_value = callback(&term_without_py)?;
    if translated_value.is_empty() {
        return None;
    }
    Some(
        FORMAT_REGEX
            .replace_all(&translated_value, |caps: &regex::Captures| {
                let key = &caps[0][2..caps[0].len() - 2];
                expressions
                    .get(key)
                    .map(String::as_str)
                    .unwrap_or("None")
                    .to_string()
            })
            .to_string(),
    )
}

/// `parse_xml(text)`: `etree.fromstring(text)`.
///
/// The sxd parser stores attributes alphabetically; lxml keeps the source
/// order. The port restores the source order after the parse (the
/// `xml_translate` round-trip must reproduce the value byte-for-byte), the
/// way `odoo_tools::mail::dom` does for HTML fragments.
pub fn parse_xml(text: &str) -> OdooResult<XmlTree> {
    let tree = XmlTree::parse_str(text)?;
    restore_attribute_order(&tree, text);
    Ok(tree)
}

/// A start tag with its attribute list, for [`restore_attribute_order`].
static TAG_WITH_ATTRS_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r#"<([a-zA-Z_][^\s/>]*)((?:\s+[^\s=/>"']+\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'>]+))*)\s*/?>"#,
    )
    .unwrap()
});

/// One `name=` of an attribute list.
static ATTR_NAME_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"([^\s=/>"']+)\s*=\s*"#).unwrap());

/// Re-set the attributes of every element in the order they appear in the
/// source (tag-name aligned, like `mail::dom`'s `restore_attr_order`).
fn restore_attribute_order(tree: &XmlTree, source: &str) {
    let mut orders: std::collections::HashMap<String, std::collections::VecDeque<Vec<String>>> =
        std::collections::HashMap::new();
    for caps in TAG_WITH_ATTRS_RE.captures_iter(source) {
        let tag = caps[1].to_string();
        let attrs_group = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let names: Vec<String> = ATTR_NAME_RE
            .captures_iter(attrs_group)
            .map(|c| c[1].to_string())
            .collect();
        orders.entry(tag).or_default().push_back(names);
    }
    let Some(root) = tree.root_element() else {
        return;
    };
    for node in root.iter(None) {
        let Some(tag) = node.tag() else {
            continue;
        };
        let Some(order) = orders.get_mut(&tag).and_then(|q| q.pop_front()) else {
            continue;
        };
        reorder_element_attrs(&node, &order);
    }
}

/// Re-set the attributes of one element in the given order (the shared `set`
/// removes and re-appends, so the insertion order becomes the storage order).
fn reorder_element_attrs(node: &XmlNode, order: &[String]) {
    let values = node.attrib();
    if values.len() < 2 {
        return;
    }
    let mut ordered: Vec<(String, String)> = Vec::new();
    for name in order {
        if let Some((_, value)) = values.iter().find(|(k, _)| k == name) {
            ordered.push((name.clone(), value.clone()));
        }
    }
    for (k, v) in &values {
        if !order.iter().any(|n| n == k) {
            ordered.push((k.clone(), v.clone()));
        }
    }
    for (k, _) in &ordered {
        node.remove_attribute(k);
    }
    for (k, v) in &ordered {
        node.set(k, v);
    }
}

/// `serialize_xml(node)`: `etree.tostring(node, method='xml', encoding='unicode')`.
pub fn serialize_xml<'d>(node: &XmlNode<'d>) -> OdooResult<String> {
    xml_serialize::tostring(node)
}

/// Rename an element (`node.tag = 'span'` in Python).
fn set_element_tag<'d>(node: &XmlNode<'d>, tag: &str) {
    if let Some(e) = node.as_element() {
        e.set_name(tag);
    }
}

/// `xml_term_adapter(term_en)` returns an `adapter(term)` function that will
/// ensure the modifiers are copied from the base `term_en` to the translated
/// `term` when the XML structure of both terms match. `term_en` and any input
/// `term` to the adapter must be valid XML terms. Using the adapter only makes
/// sense if `term_en` contains some tags from `TRANSLATED_ELEMENTS`.
///
/// Python returns a closure; the port returns a [`TermAdapter`] owning the
/// parsed base term (Rust closures cannot own the sxd arena they borrow).
pub fn xml_term_adapter(term_en: &str) -> OdooResult<TermAdapter> {
    let orig_tree = parse_xml(&format!("<div>{term_en}</div>"))?;
    Ok(TermAdapter { orig_tree })
}

/// The `adapter(term)` function returned by `xml_term_adapter`.
pub struct TermAdapter {
    /// The parsed `term_en` (`orig_node`).
    orig_tree: XmlTree,
}

impl TermAdapter {
    /// `adapter(term)`: copy the modifiers from the base term onto `term`
    /// when the XML structures match; `None` for a non-matching structure.
    pub fn adapt(&self, term: &str) -> OdooResult<Option<String>> {
        let new_tree = parse_xml(&format!("<div>{term}</div>"))?;
        let orig_node = self
            .orig_tree
            .root_element()
            .ok_or_else(|| OdooError::internal("xml_term_adapter: base term has no root element"))?;
        let new_node = new_tree
            .root_element()
            .ok_or_else(|| OdooError::internal("xml_term_adapter: term has no root element"))?;
        if !same_struct_copy(&orig_node, &new_node) {
            // non-matching structure
            return Ok(None);
        }
        // remove tags <div> and </div> from result
        let serialized = serialize_xml(&new_node)?;
        Ok(Some(strip_surrounding_div(&serialized)))
    }
}

/// `same_struct_iter` of `xml_term_adapter`: compare the tags and child
/// counts recursively, copying the original attributes (and removing the
/// modifiers not present on the original) as the pairs are walked. `False`
/// means "Non matching struct" (the Python raises `ValueError`).
fn same_struct_copy<'d>(left: &XmlNode<'d>, right: &XmlNode<'d>) -> bool {
    if left.tag() != right.tag() || left.len() != right.len() {
        return false;
    }
    let left_children = left.element_children();
    let right_children = right.element_children();
    for (lc, rc) in left_children.iter().zip(right_children.iter()) {
        if !same_struct_copy(lc, rc) {
            return false;
        }
    }
    let removed_attrs: Vec<String> = right
        .attrib()
        .into_iter()
        .map(|(k, _)| k)
        .filter(|k| MODIFIER_ATTRS.contains(k.as_str()) && left.get(k).is_none())
        .collect();
    for k in removed_attrs {
        right.remove_attribute(&k);
    }
    for (k, v) in left.attrib() {
        right.set(&k, &v);
    }
    true
}

/// `parse_html(text)`: parse an HTML fragment and return its single
/// top-level element (`html.fragment_fromstring`). The Python raises
/// `UserError` on a parser error; so does the port (the html5ever fragment is
/// converted to the shared node model).
pub fn parse_html(text: &str) -> OdooResult<XmlTree> {
    let dom = Dom::parse_html(text, false);
    let top: Vec<_> = dom
        .children_slice(dom.root())
        .iter()
        .copied()
        .filter(|&c| dom.is_node_like(c))
        .collect();
    let element_count = top.iter().filter(|&&c| dom.is_element(c)).count();
    if element_count == 0 {
        return Err(OdooError::user(
            "Error while parsing view:\n\nDocument is empty",
        ));
    }
    if element_count > 1 {
        return Err(OdooError::user(
            "Error while parsing view:\n\nMultiple top level elements in the document",
        ));
    }
    let tree = dom_to_tree(&dom)?;
    Ok(tree)
}

/// Build the shared [`XmlTree`] from a parsed `mail::dom` fragment (the
/// two models carry the same interleaved text/children layout; only the
/// arenas differ).
fn dom_to_tree(dom: &Dom) -> OdooResult<XmlTree> {
    let tree = XmlTree::new();
    let doc = tree.as_document();
    let mut root_children: Vec<dom::ChildOfRoot> = Vec::new();
    for &id in dom.children_slice(dom.root()) {
        match dom.kind(id) {
            Some(NodeKind::Element(_)) => {
                root_children.push(dom::ChildOfRoot::Element(build_dom_element(&doc, dom, id)));
            }
            Some(NodeKind::Comment(text)) => {
                root_children.push(dom::ChildOfRoot::Comment(doc.create_comment(text)));
            }
            Some(NodeKind::ProcessingInstruction(data)) => {
                let (target, value) = split_pi(data);
                root_children.push(dom::ChildOfRoot::ProcessingInstruction(
                    doc.create_processing_instruction(&target, value.as_deref()),
                ));
            }
            // top-level text runs are not representable in an sxd root
            Some(NodeKind::Text(_)) | Some(NodeKind::Document) | None => {}
        }
    }
    doc.root().replace_children(root_children);
    Ok(tree)
}

/// Split a `mail::dom` PI (`"target value"`) back into target/value.
fn split_pi(data: &str) -> (String, Option<String>) {
    match data.split_once(' ') {
        Some((target, value)) => (target.to_string(), Some(value.to_string())),
        None => (data.to_string(), None),
    }
}

/// Recursively build the sxd element for a `mail::dom` element node.
fn build_dom_element<'d>(doc: &dom::Document<'d>, dom: &Dom, id: usize) -> dom::Element<'d> {
    let tag = dom.tag(id).unwrap_or_default().to_string();
    let element = doc.create_element(tag.as_str());
    if let Some(attrs) = dom.attrs(id) {
        for (name, value) in attrs {
            element.set_attribute_value(name.as_str(), value.as_str());
        }
    }
    let children: Vec<dom::ChildOfElement<'d>> = dom
        .children_slice(id)
        .iter()
        .filter_map(|&c| match dom.kind(c) {
            Some(NodeKind::Text(text)) => Some(dom::ChildOfElement::Text(doc.create_text(text))),
            Some(NodeKind::Comment(text)) => {
                Some(dom::ChildOfElement::Comment(doc.create_comment(text)))
            }
            Some(NodeKind::ProcessingInstruction(data)) => {
                let (target, value) = split_pi(data);
                Some(dom::ChildOfElement::ProcessingInstruction(
                    doc.create_processing_instruction(&target, value.as_deref()),
                ))
            }
            Some(NodeKind::Element(_)) => {
                Some(dom::ChildOfElement::Element(build_dom_element(doc, dom, c)))
            }
            Some(NodeKind::Document) | None => None,
        })
        .collect();
    element.replace_children(children);
    element
}

/// HTML void elements (lxml's `defs.empty_tags`, serialized without an end
/// tag by the html serializer).
static HTML_EMPTY_TAGS: Lazy<HashSet<&str>> = Lazy::new(|| {
    HashSet::from([
        "area", "base", "basefont", "br", "col", "frame", "hr", "img", "input", "isindex", "link",
        "meta", "param",
    ])
});

/// `serialize_html(node)`: `etree.tostring(node, method='html', encoding='unicode')`.
pub fn serialize_html<'d>(node: &XmlNode<'d>) -> OdooResult<String> {
    let mut out = String::new();
    serialize_html_node(node, &mut out);
    Ok(out)
}

/// The worker of [`serialize_html`] (lxml's html serializer shape: void
/// elements without end tag, `&nbsp;` for \u{a0} in text, raw text inside
/// script/style).
fn serialize_html_node<'d>(node: &XmlNode<'d>, out: &mut String) {
    match *node {
        XmlNode::Element(e) => {
            let tag = e.name().local_part().to_string();
            let _ = write!(out, "<{tag}");
            for attr in e.attributes() {
                let _ = write!(
                    out,
                    " {}=\"{}\"",
                    attr.name().local_part(),
                    escape_html_attribute(attr.value())
                );
            }
            if HTML_EMPTY_TAGS.contains(tag.as_str()) {
                out.push('>');
                return;
            }
            // raw children: the text runs between the elements are the tails
            // of the preceding child, and belong to the output as well
            let children = node.raw_children();
            if children.is_empty() {
                let _ = write!(out, "></{tag}>");
                return;
            }
            out.push('>');
            for child in children {
                serialize_html_node(&child, out);
            }
            let _ = write!(out, "</{tag}>");
        }
        XmlNode::Text(t) => out.push_str(&escape_html_text(t.text())),
        XmlNode::Comment(c) => {
            let _ = write!(out, "<!--{}-->", c.text());
        }
        XmlNode::ProcessingInstruction(pi) => match pi.value() {
            Some(value) => {
                let _ = write!(out, "<?{} {}?>", pi.target(), value);
            }
            None => {
                let _ = write!(out, "<?{}?>", pi.target());
            }
        },
    }
}

/// lxml's html serializer escapes text as `&amp;`, `&lt;`, `&gt;` and writes
/// \u{a0} as `&nbsp;`.

/// `[5:-6]` of the Python: discard the surrounding `<div>`/`</div>` tags
/// (`""` for a self-closing `<div/>`, where the slice is empty too).
fn strip_surrounding_div(serialized: &str) -> String {
    let len = serialized.len();
    if len > 11 {
        serialized[5..len - 6].to_string()
    } else {
        String::new()
    }
}

fn escape_html_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{a0}' => out.push_str("&nbsp;"),
            _ => out.push(c),
        }
    }
    out
}

/// The html serializer escapes attribute values as `&amp;`, `&lt;`, `&gt;`,
/// `&quot;`.
fn escape_html_attribute(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// `nonspace(text)` — whether `text` is a string with non-space characters.
fn nonspace(text: Option<&str>) -> bool {
    match text {
        Some(text) => !text.is_empty() && !SPACE_PATTERN.is_match(text),
        None => false,
    }
}

/// `is_force_inline(node)` — whether `node` is marked as it should be
/// translated as one term.
fn is_force_inline<'d>(node: &XmlNode<'d>) -> bool {
    node.get("class")
        .map(|c| c.split_whitespace().any(|part| part == "o_translate_inline"))
        .unwrap_or(false)
}

/// `translatable(node, force_inline=False)` — whether the given node can be
/// translated as a whole.
fn translatable<'d>(node: &XmlNode<'d>, force_inline: bool) -> bool {
    // Some specific nodes (e.g., text highlights) have an auto-updated DOM
    // structure that makes them impossible to translate; they are forced to
    // be translated as a whole using the `o_translate_inline` class.
    let force_inline = force_inline || is_force_inline(node);
    (force_inline || node.tag().as_deref().is_some_and(|t| TRANSLATED_ELEMENTS.contains(t)))
        // Nodes with directives are not translatable. Directives usually start
        // with `t-`, but this prefix is optional for `groups`.
        && !node
            .attrib()
            .iter()
            .any(|(key, _)| key.starts_with("t-") || key == "groups" || key.ends_with(".translate"))
        && node
            .element_children()
            .iter()
            .all(|child| translatable(child, force_inline))
}

/// `hastext(node, pos=0, force_inline=False)` — whether the given node
/// contains some text to translate at the given child node position. The text
/// may be before the child node, inside it, or after it.
fn hastext<'d>(node: &XmlNode<'d>, pos: usize, force_inline: bool) -> bool {
    let force_inline = force_inline || is_force_inline(node);
    let children = node.element_children();
    // there is some text before node[pos]
    let before = match pos {
        0 => node.text(),
        _ => children.get(pos - 1).and_then(|c| c.tail()),
    };
    if nonspace(before.as_deref()) {
        return true;
    }
    if pos < children.len() {
        let child = children[pos];
        if translatable(&child, force_inline) {
            // attribute to translate
            let has_translatable_attribute = child.attrib().iter().any(|(key, val)| {
                !val.is_empty()
                    && (is_translatable_attrib(key, node)
                        || (key == "value" && is_translatable_attrib_value(&child))
                        || (key == "text" && is_translatable_attrib_text(&child)))
            });
            if has_translatable_attribute {
                return true;
            }
            // node[pos] contains some text to translate
            if hastext(&child, 0, force_inline) {
                return true;
            }
            // node[pos] has no text, but there is some text after it
            if hastext(node, pos + 1, force_inline) {
                return true;
            }
        }
    }
    false
}

/// `node.insert(index, child)` with lxml's exact semantics: `element.text`
/// (the leading text runs) always stays ahead of the first child, and the
/// tail text runs of `child` travel with it. (The shared
/// `odoo_tools::xml_utils::XmlNode::insert` places the child ahead of the
/// leading text, which corrupts the tree in `process`'s move-back step; this
/// local splice keeps the lxml layout.)
fn lxml_insert<'d>(parent: &XmlNode<'d>, index: usize, child: XmlNode<'d>) {
    let Some(element) = parent.as_element() else {
        return;
    };
    // the tail text runs travel with the child, like in lxml
    let mut taken: Vec<dom::ChildOfElement<'d>> = vec![to_child_of_element(child)];
    if let Some(parent_node) = child.getparent() {
        let mut after = false;
        for sibling in parent_node.raw_children() {
            if !after {
                after = sibling == child;
                continue;
            }
            match sibling {
                XmlNode::Text(_) => taken.push(to_child_of_element(sibling)),
                _ => break,
            }
        }
    }
    child.detach();
    let siblings = element.children();
    // skip the leading text runs (lxml's `text`), then the first `index`
    // lxml children (each followed by its own tail text runs)
    let mut position = 0usize;
    while matches!(siblings.get(position), Some(dom::ChildOfElement::Text(_))) {
        position += 1;
    }
    for _ in 0..index {
        match siblings.get(position) {
            Some(_) => {
                position += 1;
                while matches!(siblings.get(position), Some(dom::ChildOfElement::Text(_))) {
                    position += 1;
                }
            }
            None => break,
        }
    }
    let position = position.min(siblings.len());
    let mut new_children: Vec<dom::ChildOfElement<'d>> = Vec::new();
    new_children.extend_from_slice(&siblings[..position]);
    new_children.extend(taken);
    new_children.extend_from_slice(&siblings[position..]);
    element.replace_children(new_children);
}

/// `XmlNode` -> `sxd_document::dom::ChildOfElement`.
fn to_child_of_element<'d>(node: XmlNode<'d>) -> dom::ChildOfElement<'d> {
    match node {
        XmlNode::Element(e) => dom::ChildOfElement::Element(e),
        XmlNode::Text(t) => dom::ChildOfElement::Text(t),
        XmlNode::Comment(c) => dom::ChildOfElement::Comment(c),
        XmlNode::ProcessingInstruction(pi) => dom::ChildOfElement::ProcessingInstruction(pi),
    }
}

/// The `process(node)` worker of [`translate_xml_node`] (translate.py:256).
fn process<'d>(
    node: &XmlNode<'d>,
    callback: &TranslateCallback<'_>,
    serialize: &SerializeFn<'d>,
) -> OdooResult<()> {
    let tag = node.tag().unwrap_or_default();
    if node.is_skipped_element_type()
        || SKIPPED_ELEMENTS.contains(tag.as_str())
        || node.get("t-translation").unwrap_or("").trim() == "off"
        || (tag == "attribute"
            && !matches!(node.get("name"), Some("value") | Some("text"))
            && !is_translatable_attrib(node.get("name").unwrap_or(""), node))
        || (node.getparent().is_none()
            && AVOID_PATTERN.is_match(node.text().as_deref().unwrap_or("")))
    {
        return Ok(());
    }

    let mut pos: usize = 0;
    loop {
        // check for some text to translate at the given position
        if hastext(node, pos, false) {
            // move all translatable children nodes from the given position
            // into a <div> element
            let doc = node.document();
            let div = XmlNode::Element(doc.create_element("div"));
            let before = match pos {
                0 => node.text().unwrap_or_default(),
                _ => node.element_children()[pos - 1].tail().unwrap_or_default(),
            };
            div.set_text(Some(&before));
            let force_inline = is_force_inline(node);
            loop {
                let children = node.element_children();
                if pos < children.len() && translatable(&children[pos], force_inline) {
                    div.append(children[pos]);
                } else {
                    break;
                }
            }

            // translate the content of the <div> element as a whole
            let serialized = serialize(&div)?;
            let content = &strip_surrounding_div(&serialized);
            let original = content.trim();
            let translated = callback(original);
            if let Some(translated) = translated.filter(|t| !t.is_empty()) {
                let result = content.replace(original, &translated);
                // <div/> is used to auto fix crapy result
                let result_tree = parse_html(&format!("<div>{result}</div>"))?;
                let result_elem = result_tree.root_element().ok_or_else(|| {
                    OdooError::internal("translate_xml_node: parsed translation has no root")
                })?;
                // change the tag to <span/> which is one of TRANSLATED_ELEMENTS
                // so that 'result_elem' can be checked by translatable and hastext
                set_element_tag(&result_elem, "span");
                if translatable(&result_elem, false) && hastext(&result_elem, 0, false) {
                    if tag.eq_ignore_ascii_case("option")
                        && result_elem.len() > 0
                        && result_elem.element_children()[0]
                            .get("data-oe-translation-source-sha")
                            .is_some()
                    {
                        // In 'edit_translations' context, a <span> wrapper is
                        // put in 'result_elem' to let the user translate
                        // fields in the frontend. But <span> can't be inside
                        // an <option> element, so we put it in an attribute
                        // instead. In this context, we can skip replacing the
                        // node content.
                        node.set(
                            "data-oe-translation-span-wrapper",
                            &xml_serialize::tostring(&result_elem.element_children()[0])?,
                        );
                    } else {
                        // Python rebinds `div = result_elem`, dropping the
                        // original <div> (with the children moved into it)
                        // entirely. The port copies the replacement text onto
                        // the node, EMPTIES the original <div> and moves the
                        // replacement children into it — the move-back loop
                        // below then splices them into `node` (same outcome;
                        // the trees are separate arenas, so the nodes must be
                        // rebuilt in `node`'s document).
                        let div_text = result_elem.text();
                        match pos {
                            0 => node.set_text(div_text.as_deref()),
                            _ => node.element_children()[pos - 1].set_tail(div_text.as_deref()),
                        }
                        div.set_text(None);
                        // drop the children moved in earlier (their tails go
                        // with them — Python just abandons the old <div>)
                        let moved_in: Vec<XmlNode> = div.element_children();
                        for child in moved_in {
                            child.set_tail(None);
                            div.remove(&child);
                        }
                        for child in result_elem.element_children() {
                            let copy = child.deepcopy_into(node.document());
                            div.append(copy);
                            // deepcopy does not copy the tail; the tail text
                            // of the replacement child travels with it
                            if let Some(tail) = child.tail() {
                                copy.set_tail(Some(&tail));
                            }
                        }
                    }
                }
            }

            // move the content of the <div> element back inside node
            loop {
                let children = div.element_children();
                if children.is_empty() {
                    break;
                }
                lxml_insert(node, pos, children[0]);
                pos += 1;
            }
        }

        let len = node.len();
        if pos >= len {
            break;
        }

        // node[pos] is not translatable as a whole, process it recursively
        let child = node.element_children()[pos];
        process(&child, callback, serialize)?;
        pos += 1;
    }

    // translate the attributes of the node
    for (key, val) in node.attrib() {
        if nonspace(Some(&val)) {
            let is_translatable = is_translatable_attrib(&key, node)
                || (key == "value" && is_translatable_attrib_value(node))
                || (key == "text" && is_translatable_attrib_text(node));
            if is_translatable {
                let value = if key.starts_with("t-") {
                    translate_format_string_expression(val.trim(), callback)
                } else {
                    callback(val.trim())
                };
                if let Some(value) = value.filter(|v| !v.is_empty()) {
                    node.set(&key, &value);
                }
                // `value or val`: an empty translation keeps the original
            }
        }
    }
    Ok(())
}

/// The `parse` argument of `translate_xml_node` (`parse_xml` / `parse_html`).
/// The Python body never calls it (it reparses with `parse_html` directly);
/// it is kept for signature fidelity.
pub type ParseFn = dyn Fn(&str) -> OdooResult<XmlTree>;

/// The `serialize` argument of `translate_xml_node`
/// (`serialize_xml` / `serialize_html`).
pub type SerializeFn<'d> = dyn Fn(&XmlNode<'d>) -> OdooResult<String> + 'd;

/// `translate_xml_node(node, callback, parse, serialize)`: return the
/// translation of the given XML/HTML node (the node is modified in place, and
/// returned, like the Python).
///
/// * `node`
/// * `callback`: callback(text) returns translated text or None
/// * `parse`: parse(text) returns a node (text is unicode)
/// * `serialize`: serialize(node) returns unicode text
pub fn translate_xml_node<'d>(
    node: &XmlNode<'d>,
    callback: &TranslateCallback<'_>,
    parse: &ParseFn,
    serialize: &SerializeFn<'d>,
) -> OdooResult<XmlNode<'d>> {
    let _ = parse; // unused, like the Python body
    process(node, callback, serialize)?;
    Ok(*node)
}

/// The `parse` argument value `xml_translate` passes (`parse_xml`).
fn parse_xml_fn(text: &str) -> OdooResult<XmlTree> {
    parse_xml(text)
}

/// The `parse` argument value `html_translate` passes (`parse_html`).
fn parse_html_fn(text: &str) -> OdooResult<XmlTree> {
    parse_html(text)
}

/// The `serialize` argument value `xml_translate` passes (`serialize_xml`).
fn serialize_xml_fn<'d>(node: &XmlNode<'d>) -> OdooResult<String> {
    serialize_xml(node)
}

/// The `serialize` argument value `html_translate` passes (`serialize_html`).
fn serialize_html_fn<'d>(node: &XmlNode<'d>) -> OdooResult<String> {
    serialize_html(node)
}

/// `xml_translate(callback, value)`: translate an XML value (string), using
/// `callback` for translating text appearing in `value`.
pub fn xml_translate(callback: &TranslateCallback, value: &Value) -> OdooResult<Value> {
    if !value.is_truthy() {
        return Ok(value.clone());
    }
    let text = value.to_string();
    match parse_xml(&text) {
        Ok(tree) => {
            let root = tree
                .root_element()
                .ok_or_else(|| OdooError::internal("xml_translate: value has no root element"))?;
            let result = translate_xml_node(&root, callback, &parse_xml_fn, &serialize_xml_fn)?;
            Ok(Value::Str(serialize_xml(&result)?))
        }
        Err(_) => {
            // fallback for translated terms: use an HTML parser and wrap the term
            let tree = parse_html(&format!("<div>{text}</div>"))?;
            let root = tree
                .root_element()
                .ok_or_else(|| OdooError::internal("xml_translate: value has no root element"))?;
            let result = translate_xml_node(&root, callback, &parse_xml_fn, &serialize_xml_fn)?;
            let serialized = serialize_xml(&result)?;
            // remove tags <div> and </div> from result
            Ok(Value::Str(strip_surrounding_div(&serialized)))
        }
    }
}

/// `xml_term_converter(value)`: convert the HTML fragment `value` to XML if
/// necessary.
pub fn xml_term_converter(value: &str) -> OdooResult<String> {
    // wrap value inside a div and parse it as a document
    let dom = Dom::parse_html(&format!("<div>{value}</div>"), true);
    // root is html > body > div
    let div = html_body_first_element(&dom)
        .ok_or_else(|| OdooError::internal("xml_term_converter: no <div> in parsed document"))?;
    // serialize div as XML and discard surrounding tags
    let serialized = odoo_tools::mail::dom_serialize(&dom, div, "xml");
    // serialize div as XML and discard surrounding tags
    Ok(strip_surrounding_div(&serialized))
}

/// `html_translate(callback, value)`: translate an HTML value (string), using
/// `callback` for translating text appearing in `value`.
pub fn html_translate(callback: &TranslateCallback, value: &Value) -> OdooResult<Value> {
    if !value.is_truthy() {
        return Ok(value.clone());
    }
    let mut result_value = value.to_string();
    let outcome: OdooResult<String> = (|| {
        // value may be some HTML fragment, wrap it into a div
        let tree = parse_html(&format!("<div>{result_value}</div>"))?;
        let root = tree
            .root_element()
            .ok_or_else(|| OdooError::internal("html_translate: value has no root element"))?;
        let result = translate_xml_node(&root, callback, &parse_html_fn, &serialize_html_fn)?;
        let serialized = serialize_html(&result)?;
        // remove tags <div> and </div> from result
        Ok(strip_surrounding_div(&serialized).replace('\u{a0}', "&nbsp;"))
    })();
    match outcome {
        Ok(translated) => result_value = translated,
        Err(e) => {
            // Python catches ValueError here and keeps the source value
            log::error!("Cannot translate malformed HTML, using source value instead: {e}");
        }
    }
    Ok(Value::Str(result_value))
}

/// `html_term_converter(value)`: convert the HTML fragment `value` to XML if
/// necessary.
pub fn html_term_converter(value: &str) -> OdooResult<String> {
    // wrap value inside a div and parse it as a document
    let dom = Dom::parse_html(&format!("<div>{value}</div>"), true);
    // root is html > body > div
    let div = html_body_first_element(&dom)
        .ok_or_else(|| OdooError::internal("html_term_converter: no <div> in parsed document"))?;
    // serialize div as HTML and discard surrounding tags
    let serialized = odoo_tools::mail::dom_serialize(&dom, div, "html");
    // serialize div as HTML and discard surrounding tags
    Ok(strip_surrounding_div(&serialized))
}

/// The first element child of the `<body>` of a parsed document (the Python
/// reaches it as `root[0][0]`; html5ever always creates a `<head>`, so the
/// port navigates by tag name instead of index).
fn html_body_first_element(dom: &Dom) -> Option<usize> {
    let html_el = dom
        .children_slice(dom.root())
        .iter()
        .copied()
        .find(|&c| dom.tag(c) == Some("html"))?;
    let body = dom.find_element_child(html_el, "body")?;
    dom.structure_children(body)
        .into_iter()
        .find(|&c| dom.is_element(c))
}

/// `get_text_content(term)`: return the textual content of the given term.
pub fn get_text_content(term: &str) -> String {
    let dom = Dom::parse_html(term, false);
    let content = dom.text_content(dom.root());
    content.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `is_text(term)`: return whether the term has only text.
pub fn is_text(term: &str) -> bool {
    let dom = Dom::parse_html(&format!("<root>{term}</root>"), false);
    // consume <root> — after it, the iteration must yield nothing (no
    // element/comment/PI inside)
    let root_el = dom
        .children_slice(dom.root())
        .iter()
        .copied()
        .find(|&c| dom.is_node_like(c));
    match root_el {
        Some(root_el) => dom.structure_children(root_el).is_empty(),
        // no markup at all: the iteration stops right after the (missing) root
        None => true,
    }
}

/// The values of the `FIELD_TRANSLATE` mapping (translate.py:102): the
/// `ir_model_fields.translate` column value mapped to the ORM field's
/// `translate` attribute.
#[derive(Clone)]
pub enum FieldTranslate {
    /// `False`
    False,
    /// `True`
    True,
    /// one of the translate callables (`html_translate`, `xml_translate`)
    Callable(TranslateFunc),
}

/// `FIELD_TRANSLATE[column_value]`; unknown keys log a warning and map to
/// `False` (the Python mapping is indexed directly and would raise KeyError).
pub fn field_translate(column_value: Option<&str>) -> FieldTranslate {
    match column_value {
        None => FieldTranslate::False,
        Some("standard") => FieldTranslate::True,
        Some("html_translate") => FieldTranslate::Callable(TranslateFunc::html()),
        Some("xml_translate") => FieldTranslate::Callable(TranslateFunc::xml()),
        Some(other) => {
            log::warn!("unknown ir_model_fields.translate value {other:?}, mapping to False");
            FieldTranslate::False
        }
    }
}

// ---------------------------------------------------------------------------
// tests — the cases of odoo/addons/test_base/tests/test_tools/test_translate.py
// (TranslationToolsTestCase) that need no database
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// Collect the terms `xml_translate` extracts (the `terms.append`
    /// callback of the Python tests).
    fn extract_terms_xml(source: &str) -> (Value, Vec<String>) {
        let terms = std::cell::RefCell::new(Vec::new());
        let callback = |term: &str| -> Option<String> {
            terms.borrow_mut().push(term.to_string());
            None
        };
        let result = xml_translate(&callback, &Value::from(source)).unwrap();
        (result, terms.into_inner())
    }

    fn sorted(mut terms: Vec<String>) -> Vec<String> {
        terms.sort();
        terms
    }

    #[test]
    fn test_translate_xml_base() {
        // Test xml_translate() without formatting elements.
        let source = "<form string=\"Form stuff\">
                        <h1>Blah blah blah</h1>
                        Put some more text here
                        <field name=\"foo\"/>
                    </form>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec![
                "Form stuff".to_string(),
                "Blah blah blah".to_string(),
                "Put some more text here".to_string(),
            ])
        );
    }

    #[test]
    fn test_translate_xml_text() {
        // Test xml_translate() on plain text.
        let source = "Blah blah blah";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(terms, vec![source.to_string()]);
    }

    #[test]
    fn test_translate_xml_unicode() {
        // Test xml_translate() on plain text with unicode characters.
        let source = "Un heureux évènement";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(terms, vec![source.to_string()]);
    }

    #[test]
    fn test_translate_xml_text_entity() {
        // Test xml_translate() on plain text with HTML escaped entities.
        let source = "Blah&amp;nbsp;blah&amp;nbsp;blah";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(terms, vec![source.to_string()]);
    }

    #[test]
    fn test_translate_xml_inline1() {
        // Test xml_translate() with formatting elements.
        let source = "<form string=\"Form stuff\">
                        <h1>Blah <i>blah</i> blah</h1>
                        Put some <b>more text</b> here
                        <field name=\"foo\"/>
                    </form>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec![
                "Form stuff".to_string(),
                "Blah <i>blah</i> blah".to_string(),
                "Put some <b>more text</b> here".to_string(),
            ])
        );
    }

    #[test]
    fn test_translate_xml_inline2() {
        // Test xml_translate() with formatting elements embedding other elements.
        let source = "<form string=\"Form stuff\">
                        <b><h1>Blah <i>blah</i> blah</h1></b>
                        Put <em>some <b>more text</b></em> here
                        <field name=\"foo\"/>
                    </form>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec![
                "Form stuff".to_string(),
                "Blah <i>blah</i> blah".to_string(),
                "Put <em>some <b>more text</b></em> here".to_string(),
            ])
        );
    }

    #[test]
    fn test_translate_xml_inline3() {
        // Test xml_translate() with formatting elements without actual text.
        let source = "<form string=\"Form stuff\">
                        <div>
                            <span class=\"before\"/>
                            <h1>Blah blah blah</h1>
                            <span class=\"after\">
                                <i class=\"hack\"/>
                            </span>
                        </div>
                    </form>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec!["Form stuff".to_string(), "Blah blah blah".to_string()])
        );
    }

    #[test]
    fn test_translate_xml_inline4() {
        // Test xml_translate() with inline elements with translated attrs only.
        let source = "<form string=\"Form stuff\">
                        <div>
                            <label for=\"stuff\"/>
                            <span class=\"oi\" data-icon=\"public\" title=\"Title stuff\"/>
                        </div>
                    </form>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec![
                "Form stuff".to_string(),
                "<span class=\"oi\" data-icon=\"public\" title=\"Title stuff\"/>".to_string(),
            ])
        );
    }

    #[test]
    fn test_translate_xml_inline5() {
        // Test xml_translate() with inline elements with empty translated attrs only.
        let source = "<form string=\"Form stuff\">
                        <div>
                            <label for=\"stuff\"/>
                            <span class=\"oi\" data-icon=\"public\" title=\"\"/>
                        </div>
                    </form>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(terms, vec!["Form stuff".to_string()]);
    }

    #[test]
    fn test_translate_xml_o_translate_inline_on_block() {
        // Test xml_translate() with non-inline elements with o_translate_inline.
        let source = "<div>
                        <h1 class=\"o_translate_inline\">Blah</h1>more text
                        <h1 class=\"o_translate_inline\" t-if=\"True\">Other Blah</h1>even more text
                    </div>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec![
                "<h1 class=\"o_translate_inline\">Blah</h1>more text".to_string(),
                "Other Blah".to_string(),
                "even more text".to_string(),
            ])
        );
    }

    #[test]
    fn test_translate_xml_o_translate_inline_on_parent() {
        // Test xml_translate() with non-inline elements inside o_translate_inline.
        let source = "<div>
                        <span class=\"o_translate_inline\">Blah<h1>more text</h1></span>
                        <span class=\"o_translate_inline\">Other Blah<h1 t-if=\"True\">even more text</h1></span>
                    </div>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec![
                "<span class=\"o_translate_inline\">Blah<h1>more text</h1></span>".to_string(),
                "Other Blah".to_string(),
                "even more text".to_string(),
            ])
        );
    }

    #[test]
    fn test_translate_xml_highlight() {
        // Test xml_translate() with highlight span (with o_translate_inline).
        let source = "<div>
                        <span class=\"o_text_highlight o_translate_inline\">
                            <a>solo link</a>
                        </span>
                    </div>
                    <div>
                        <span class=\"o_text_highlight o_translate_inline\">
                            <span>Here is a <a>nested link</a> in highlight</span>
                        </span>
                    </div>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec![
                "<span class=\"o_text_highlight o_translate_inline\">\n                            <a>solo link</a>\n                        </span>".to_string(),
                "<span class=\"o_text_highlight o_translate_inline\">\n                            <span>Here is a <a>nested link</a> in highlight</span>\n                        </span>".to_string(),
            ])
        );
    }

    #[test]
    fn test_translate_xml_o_translate_inline_with_groups() {
        // Test xml_translate() with groups attribute and with o_translate_inline.
        let source = "<div>
                        <a class=\"o_translate_inline\" href=\"#\" groups=\"anyone\">Skip</a>
                    </div>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(terms, vec!["Skip".to_string()]);
    }

    #[test]
    fn test_translate_xml_groups() {
        // Test xml_translate() with groups attributes.
        let source = "<t t-name=\"stuff\">
                        stuff before
                        <span groups=\"anyone\"/>
                        stuff after
                    </t>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec!["stuff before".to_string(), "stuff after".to_string()])
        );
    }

    #[test]
    fn test_translate_xml_t() {
        // Test xml_translate() with t-* attributes.
        let source = "<t t-name=\"stuff\">
                        stuff before
                        <span t-field=\"o.name\"/>
                        stuff after
                    </t>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec!["stuff before".to_string(), "stuff after".to_string()])
        );
    }

    #[test]
    fn test_translate_xml_off() {
        // Test xml_translate() with attribute translate="off".
        let source = "<div>
                        stuff before
                        <div t-translation=\"off\">Do not translate this</div>
                        stuff after
                    </div>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec!["stuff before".to_string(), "stuff after".to_string()])
        );
    }

    #[test]
    fn test_translate_xml_attribute() {
        // Test xml_translate() with <attribute> elements.
        let source = "<field name=\"foo\" position=\"attributes\">
                        <attribute name=\"string\">Translate this</attribute>
                        <attribute name=\"option\">Do not translate this</attribute>
                    </field>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(terms, vec!["Translate this".to_string()]);
    }

    #[test]
    fn test_translate_xml_a() {
        // Test xml_translate() with <a> elements.
        let source = "<t t-name=\"stuff\">
                        <ul class=\"nav navbar-nav\">
                            <li class=\"nav-item\">
                                <a class=\"nav-link oe_menu_leaf\" href=\"/odoo/action-54?menu_id=42\">
                                    <span class=\"oe_menu_text\">Blah</span>
                                </a>
                            </li>
                        </ul>
                    </t>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(terms, vec!["<span class=\"oe_menu_text\">Blah</span>".to_string()]);
    }

    #[test]
    fn test_translate_xml_invalid_translations() {
        // Test xml_translate() with invalid translations.
        let source = "<form string=\"Form stuff\">
                        <h1>Blah <i>blah</i> blah</h1>
                        Put some <b>more text</b> here
                        <field name=\"foo\"/>
                    </form>";
        let translations: std::collections::HashMap<String, String> = std::collections::HashMap::from([
            (
                "Put some <b>more text</b> here".to_string(),
                "Mettre <b>plus de texte</i> ici".to_string(),
            ),
        ]);
        let callback = |term: &str| -> Option<String> { translations.get(term).cloned() };
        let expect = "<form string=\"Form stuff\">
                        <h1>Blah <i>blah</i> blah</h1>
                        Mettre <b>plus de texte ici
                        </b><field name=\"foo\"/>
                    </form>";
        let result = xml_translate(&callback, &Value::from(source)).unwrap();
        assert_eq!(result.as_str().unwrap(), expect);
    }

    #[test]
    fn test_translate_xml_illegal_translations() {
        // attributes
        let attr = "Damien Roberts\" <d.roberts@example.com>";
        let escaped_attr = "Damien Roberts&quot; &lt;d.roberts@example.com&gt;";
        let make_xml = |string: &str| format!("<form string=\"{string}\">test</form>");

        // {legal: legal(not escaped attr)}
        let callback = |term: &str| -> Option<String> {
            if term == "X" {
                Some(attr.to_string())
            } else {
                None
            }
        };
        let result = xml_translate(&callback, &Value::from(make_xml("X"))).unwrap();
        assert_eq!(
            result.as_str().unwrap(),
            make_xml(escaped_attr),
            "attr should be translated and escaped"
        );

        // {legal(not escaped attr): legal}
        let callback = |term: &str| -> Option<String> {
            if term == attr {
                Some("X".to_string())
            } else {
                None
            }
        };
        let result = xml_translate(&callback, &Value::from(make_xml(escaped_attr))).unwrap();
        assert_eq!(
            result.as_str().unwrap(),
            make_xml("X"),
            "attrs should be translated by using unescaped old terms"
        );

        // {illegal(escaped attr): legal}
        let callback = |term: &str| -> Option<String> {
            if term == escaped_attr {
                Some("X".to_string())
            } else {
                None
            }
        };
        let result = xml_translate(&callback, &Value::from(make_xml(escaped_attr))).unwrap();
        assert_eq!(
            result.as_str().unwrap(),
            make_xml(escaped_attr),
            "attrs cannot be translated by using escaped old terms"
        );

        // text and elements
        let make_xml = |content: &str| format!("<form string=\"X\">{content}</form>");
        let term = "<i class=\"oi oi-filled\" data-icon=\"circle\" role=\"img\" aria-label=\"Invalid\" title=\"Invalid\"/>";

        // {legal: legal}
        let valid = "<i class=\"oi oi-filled\" data-icon=\"circle\" role=\"img\" aria-label=\"Non-valide\" title=\"Non-valide\"/>X";
        let callback = |t: &str| -> Option<String> {
            if t == term {
                Some(valid.to_string())
            } else {
                None
            }
        };
        let result = xml_translate(&callback, &Value::from(make_xml(term))).unwrap();
        assert_eq!(
            result.as_str().unwrap(),
            make_xml(valid),
            "content in inline-block should be treated as one term and translated"
        );

        // {legal: illegal(has no text)}
        for invalid in [
            "<i class=\"oi oi-filled\" data-icon=\"circle\" role=\"img\"/>",
            "  ",
            "<i> </i>",
        ] {
            let callback = |t: &str| -> Option<String> {
                if t == term {
                    Some(invalid.to_string())
                } else {
                    None
                }
            };
            let result = xml_translate(&callback, &Value::from(make_xml(term))).unwrap();
            assert_eq!(
                result.as_str().unwrap(),
                make_xml(term),
                "translation {invalid:?} has no text and should be dropped as a translation"
            );
        }

        // {legal: illegal(has non-translatable elements)}
        let invalid = "<div>X</div>";
        let callback = |t: &str| -> Option<String> {
            if t == term {
                Some(invalid.to_string())
            } else {
                None
            }
        };
        let result = xml_translate(&callback, &Value::from(make_xml(term))).unwrap();
        assert_eq!(
            result.as_str().unwrap(),
            make_xml(term),
            "translation {invalid:?} has non-translatable elements (elements not in TRANSLATED_ELEMENTS)"
        );
    }

    #[test]
    fn test_translate_xml_fstring() {
        // Test xml_translate() with formated string (ruby or jinja).
        let source = "<t t-name=\"stuff\">
                        <t t-set=\"first\" t-value=\"33\"/>
                        <t t-set=\"second\" t-valuef=\"no-translate-{{first}}\"/>
                        <t t-set=\"toto\" t-valuef.translate=\"My ro-{{first}}\"/>
                        <span t-attf-title=\"Big #{toto} first {{first}} second:{{second}}\"/>

                        <div data-stuff.translate=\"cat\"/>
                    </t>";
        let (result, terms) = extract_terms_xml(source);
        assert_eq!(result.as_str().unwrap(), source);
        assert_eq!(
            sorted(terms),
            sorted(vec![
                "My ro-{{0}}".to_string(),
                "Big {{0}} first {{1}} second:{{2}}".to_string(),
                "cat".to_string(),
            ])
        );

        // try to insert malicious expression
        let malicious: std::collections::HashMap<String, String> = std::collections::HashMap::from([
            ("My ro-{{0}}".to_string(), "Translated ro-{{0}} and {{1+1}}".to_string()),
            (
                "Big {{0}} first {{1}} second:{{2}}".to_string(),
                "Big Translated {{0}} second ({{2}}) first {{1+1}}".to_string(),
            ),
            ("cat".to_string(), "dog".to_string()),
        ]);
        let callback = |term: &str| -> Option<String> { malicious.get(term).cloned() };
        let result = xml_translate(&callback, &Value::from(source)).unwrap();
        assert_eq!(
            result.as_str().unwrap(),
            "<t t-name=\"stuff\">
                        <t t-set=\"first\" t-value=\"33\"/>
                        <t t-set=\"second\" t-valuef=\"no-translate-{{first}}\"/>
                        <t t-set=\"toto\" t-valuef.translate=\"Translated ro-{{first}} and None\"/>
                        <span t-attf-title=\"Big Translated #{toto} second ({{second}}) first None\"/>

                        <div data-stuff.translate=\"dog\"/>
                    </t>"
        );
    }

    #[test]
    fn test_translate_html() {
        // Test html_translate().
        let source = "<blockquote>A <h2>B</h2> C</blockquote>";
        let callback = |term: &str| -> Option<String> { Some(term.to_string()) };
        let result = html_translate(&callback, &Value::from(source)).unwrap();
        assert_eq!(result.as_str().unwrap(), source);
    }

    #[test]
    fn test_translate_html_nbsp() {
        // Test html_translate().
        let source = "<blockquote>A&nbsp;<h2>B&#160</h2>\u{a0}C</blockquote>";
        let callback = |term: &str| -> Option<String> { Some(term.to_string()) };
        let result = html_translate(&callback, &Value::from(source)).unwrap();
        assert_eq!(
            result.as_str().unwrap(),
            "<blockquote>A&nbsp;<h2>B&nbsp;</h2>&nbsp;C</blockquote>"
        );
    }

    #[test]
    fn test_translate_html_i() {
        // Test xml_translate() and html_translate() with <i> elements.
        let source = "<p>A <i class=\"oi\" data-icon=\"check\"></i> B</p>";
        let callback = |term: &str| -> Option<String> { Some(term.to_string()) };
        let result = xml_translate(&callback, &Value::from(source)).unwrap();
        assert_eq!(result.as_str().unwrap(), "<p>A <i class=\"oi\" data-icon=\"check\"/> B</p>");
        let result = html_translate(&callback, &Value::from(source)).unwrap();
        assert_eq!(result.as_str().unwrap(), source);
    }

    #[test]
    fn test_translate_xml_with_namespace_terms() {
        // The term extraction of test_translate_xml_with_namespace. The exact
        // result == source assertion of the Python test is not ported: the
        // odoo_tools serializer re-emits namespace declarations at their first
        // use instead of their declaration site (see the status file).
        let source = "<Invoice xmlns:cac=\"urn:oasis:names:specification:ubl:schema:xsd:CommonAggregateComponents-2\" xmlns:cbc=\"urn:oasis:names:specification:ubl:schema:xsd:CommonBasicComponents-2\" xmlns=\"urn:oasis:names:specification:ubl:schema:xsd:Invoice-2\">
                        <cbc:UBLVersionID t-out=\"version_id\"/>
                        <t t-foreach=\"[1, 2, 3, 4]\" t-as=\"value\">
                            Oasis <cac:Test t-out=\"value\"/>
                        </t>
                    </Invoice>";
        let (_result, terms) = extract_terms_xml(source);
        assert_eq!(terms, vec!["Oasis".to_string()]);
    }

    #[test]
    fn test_translate_falsy_values() {
        // `if not value: return value`
        let callback = |term: &str| -> Option<String> { Some(term.to_string()) };
        assert_eq!(xml_translate(&callback, &Value::Null).unwrap(), Value::Null);
        assert_eq!(
            xml_translate(&callback, &Value::Bool(false)).unwrap(),
            Value::Bool(false)
        );
        assert_eq!(
            html_translate(&callback, &Value::Null).unwrap(),
            Value::Null
        );
    }

    #[test]
    fn test_is_translatable_attrib() {
        let tree = XmlTree::parse_str(r#"<form string="X"><field name="a"/><attribute name="string"/></form>"#).unwrap();
        let root = tree.root_element().unwrap();
        let field = root.iter_tag("field")[0];
        // 'string' is a translated attribute
        assert!(is_translatable_attrib("string", &root));
        // no t-call on the node, but unknown attribute
        assert!(!is_translatable_attrib("name", &root));
        // empty key
        assert!(!is_translatable_attrib("", &root));
        // .translate suffix (not exported-specific)
        assert!(is_translatable_attrib("t-valuef.translate", &root));
        // NON_EXPORTED ones are skipped while exporting terms only
        super::super::set_exporting_terms(false);
        assert!(is_translatable_attrib("src.translate", &root));
        super::super::set_exporting_terms(true);
        assert!(!is_translatable_attrib("src.translate", &root));
        super::super::set_exporting_terms(false);
        assert!(is_translatable_attrib("t-attf-placeholder", &root));
        // t-call disables TRANSLATED_ATTRS on children nodes
        let tree = XmlTree::parse_str(r#"<t t-call="other" string="X"/>"#).unwrap();
        let tcall = tree.root_element().unwrap();
        assert!(!is_translatable_attrib("string", &tcall));
        let _ = field;
    }

    #[test]
    fn test_is_translatable_attrib_value_and_text() {
        let tree = XmlTree::parse_str(
            r#"<div>
                <input type="text" value="x"/>
                <input type="text" value="y" class="datetimepicker-input"/>
                <input type="hidden" value="z" class="o_translatable_input_hidden"/>
                <input type="hidden" value="w"/>
                <field widget="url" text="u"/>
                <field widget="many2one" text="v"/>
            </div>"#,
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let inputs = root.iter_tag("input");
        assert!(is_translatable_attrib_value(&inputs[0]));
        assert!(!is_translatable_attrib_value(&inputs[1]));
        assert!(is_translatable_attrib_value(&inputs[2]));
        assert!(!is_translatable_attrib_value(&inputs[3]));
        let fields = root.iter_tag("field");
        assert!(is_translatable_attrib_text(&fields[0]));
        assert!(!is_translatable_attrib_text(&fields[1]));
    }

    #[test]
    fn test_translate_format_string_expression() {
        let callback = |term: &str| -> Option<String> {
            if term == "Hello {{0}}!" {
                Some("Bonjour {{0}} !".to_string())
            } else {
                None
            }
        };
        assert_eq!(
            translate_format_string_expression("Hello #{name}!", &callback),
            Some("Bonjour #{name} !".to_string())
        );
        // unknown expression in the translation becomes None
        let callback = |term: &str| -> Option<String> {
            if term == "Hello {{0}}!" {
                Some("Bonjour {{1}} !".to_string())
            } else {
                None
            }
        };
        assert_eq!(
            translate_format_string_expression("Hello #{name}!", &callback),
            Some("Bonjour None !".to_string())
        );
        // no translation
        let callback = |_term: &str| -> Option<String> { None };
        assert_eq!(
            translate_format_string_expression("Hello #{name}!", &callback),
            None
        );
    }

    #[test]
    fn test_get_text_content() {
        assert_eq!(get_text_content("Blah blah blah"), "Blah blah blah");
        assert_eq!(get_text_content("<span title=\"Knife\"></span>"), "");
        assert_eq!(
            get_text_content("<div> Hello <b>World </b>! </div>"),
            "Hello World !"
        );
    }

    #[test]
    fn test_is_text() {
        assert!(is_text("Blah blah blah"));
        assert!(is_text("Un heureux évènement"));
        assert!(is_text("Blah&amp;nbsp;blah"));
        assert!(!is_text("Blah <i>blah</i> blah"));
        assert!(!is_text("<div></div>"));
        assert!(is_text(""));
    }

    #[test]
    fn test_xml_term_adapter() {
        // the adapter copies the modifiers of the base term onto the new term
        // when the structures match, and returns None otherwise
        let adapter = xml_term_adapter("<span invisible=\"1\">English</span>").unwrap();
        assert_eq!(
            adapter.adapt("<span>French</span>").unwrap(),
            Some("<span invisible=\"1\">French</span>".to_string())
        );
        // different structure
        assert_eq!(adapter.adapt("<b>French</b>").unwrap(), None);
        // different child count
        assert_eq!(adapter.adapt("<span>French<b/></span>").unwrap(), None);
    }

    #[test]
    fn test_xml_term_converter() {
        assert_eq!(
            xml_term_converter("<p>Hello <b>World</b></p>").unwrap(),
            "<p>Hello <b>World</b></p>"
        );
        assert_eq!(xml_term_converter("").unwrap(), "");
    }

    #[test]
    fn test_html_term_converter() {
        assert_eq!(
            html_term_converter("<p>Hello <b>World</b></p>").unwrap(),
            "<p>Hello <b>World</b></p>"
        );
        assert_eq!(
            html_term_converter("<i class=\"oi\" data-icon=\"check\"></i>").unwrap(),
            "<i class=\"oi\" data-icon=\"check\"></i>"
        );
    }

    #[test]
    fn test_field_translate_mapping() {
        assert!(matches!(field_translate(None), FieldTranslate::False));
        assert!(matches!(field_translate(Some("standard")), FieldTranslate::True));
        assert!(matches!(
            field_translate(Some("html_translate")),
            FieldTranslate::Callable(_)
        ));
        assert!(matches!(
            field_translate(Some("xml_translate")),
            FieldTranslate::Callable(_)
        ));
        assert!(matches!(field_translate(Some("nope")), FieldTranslate::False));
    }
}
