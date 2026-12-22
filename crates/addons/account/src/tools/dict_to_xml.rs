//! Port of `odoo/addons/account/tools/dict_to_xml.py` (unit
//! account-tools-dict_to_xml): render a Python dict (`Object`) as an XML
//! node, the way `lxml.etree` builds it in the Python source.
//!
//! `odoo_tools::xml_utils` only provides document parsing/serializing over
//! borrowed `sxd-document` handles ([`XmlNode`](odoo_tools::xml_utils::XmlNode)
//! is tied to its [`XmlTree`]); `dict_to_xml` hands back a standalone owned
//! element, so this file also defines the minimal owned element tree
//! ([`Element`]) that keeps the Python semantics: namespaces (an ordered
//! `nsmap`, `{uri}local` tag names in the lxml `QName.text` form),
//! attributes in insertion order, optional text and ordered children, and an
//! lxml-like `tostring()`.
//!
//! Not ported (no Rust equivalent needed): `from lxml import etree` (the
//! [`Element`] stand-in below).

use std::sync::Arc;

// every ported file starts with the prelude; this file uses `Object`/`Value`
// and `OdooError` from it
#[allow(unused_imports)]
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_tools::xml_utils::remove_control_characters;

// ---------------------------------------------------------------------------
// The minimal element tree (the `lxml.etree` stand-in)
// ---------------------------------------------------------------------------

/// The `nsmap` of lxml: an ordered `prefix -> namespace URI` mapping where
/// the Python `None` prefix (the keyless entry) is the default namespace.
pub type NsMap = Vec<(Option<String>, String)>;

/// `nsmap.get(prefix)`: the namespace URI registered under `prefix`.
fn nsmap_get<'a>(nsmap: &'a NsMap, prefix: Option<&str>) -> Option<&'a str> {
    nsmap.iter().find(|(p, _)| p.as_deref() == prefix).map(|(_, uri)| uri.as_str())
}

/// `nsmap_a | nsmap_b` (dict merge): values of `b` win, keys keep the
/// position they have in `a`, keys only in `b` are appended.
fn merge_nsmaps(base: &NsMap, extra: &NsMap) -> NsMap {
    let mut merged = base.clone();
    for (prefix, uri) in extra {
        match merged.iter_mut().find(|(p, _)| p == prefix) {
            Some((_, existing)) => *existing = uri.clone(),
            None => merged.push((prefix.clone(), uri.clone())),
        }
    }
    merged
}

/// An owned element, the minimal stand-in for an `lxml.etree._Element`: a
/// tag (in the lxml `QName.text` form `{uri}local` or plain `local`), the
/// `nsmap=` it was created with, ordered attributes, optional text and
/// ordered children.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Element {
    /// `element.tag`.
    pub tag: String,
    /// The `nsmap=` the element was created with (the declarations it
    /// carries).
    pub nsmap: NsMap,
    /// `element.attrib`, in insertion order (values are the `str()` of the
    /// Python values).
    pub attrib: Object,
    /// `element.text`.
    pub text: Option<String>,
    /// The child elements (`len(element)`, `element[i]`, `element.append`).
    pub children: Vec<Element>,
}

impl Element {
    /// `etree.Element(tag, nsmap=nsmap)`.
    pub fn new(tag: impl Into<String>, nsmap: NsMap) -> Element {
        Element { tag: tag.into(), nsmap, attrib: Object::new(), text: None, children: Vec::new() }
    }

    /// `element.set(name, value)`.
    pub fn set(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.attrib.insert(name.into(), Value::from(value.into()));
    }

    /// `element.append(child)`.
    pub fn append(&mut self, child: Element) {
        self.children.push(child);
    }

    /// `element.text` truthiness (Python: an empty string is falsy).
    pub fn text_is_truthy(&self) -> bool {
        self.text.as_deref().map(str::is_empty) == Some(false)
    }

    /// `len(element)`: the number of child elements.
    pub fn len(&self) -> usize {
        self.children.len()
    }

    /// `len(element) == 0`.
    pub fn is_empty(&self) -> bool {
        self.children.is_empty()
    }

    /// `etree.tostring(element)` (no pretty print): the element with the
    /// namespaces of its `nsmap` declared on itself unless an ancestor
    /// already declares the same mapping, `{uri}local` names rendered with
    /// the in-scope prefix (the default namespace only ever prefixes element
    /// names, never attributes) and text/attribute values escaped.
    pub fn tostring(&self) -> String {
        let mut out = String::new();
        let mut scope: NsMap = Vec::new();
        let mut auto_prefix = 0usize;
        write_element(&mut out, self, &mut scope, &mut auto_prefix);
        out
    }
}

/// Split an lxml `QName.text` (`{uri}local`) into its namespace URI and
/// local part.
fn split_qname(name: &str) -> (Option<&str>, &str) {
    if let Some(rest) = name.strip_prefix('{') {
        if let Some(end) = rest.find('}') {
            return (Some(&rest[..end]), &rest[end + 1..]);
        }
    }
    (None, name)
}

/// Escape `&`, `<` and `>` in text content.
fn escape_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Escape `&`, `<`, `>` and `"` in an attribute value.
fn escape_attr(text: &str) -> String {
    escape_text(text).replace('"', "&quot;")
}

/// The prefix to use for a namespace URI: `Some(None)` for the default
/// namespace, `Some(Some(prefix))` for a named one, `None` when the URI has
/// no in-scope prefix.
enum PrefixResolution {
    Default,
    Named(String),
    NotFound,
}

/// Find the prefix of `uri` in the element's own `nsmap` first, then in the
/// inherited declarations. The default namespace is only a match when
/// `allow_default` (element names, never attribute names).
fn resolve_prefix(nsmap: &NsMap, scope: &NsMap, uri: &str, allow_default: bool) -> PrefixResolution {
    for source in [nsmap, scope] {
        for (prefix, mapped) in source {
            if mapped != uri {
                continue;
            }
            return match prefix {
                None if allow_default => PrefixResolution::Default,
                None => continue,
                Some(prefix) => PrefixResolution::Named(prefix.clone()),
            };
        }
    }
    PrefixResolution::NotFound
}

/// Render one element into `out`, tracking the in-scope namespace
/// declarations in `scope` and the next generated `ns{n}` prefix in
/// `auto_prefix`.
fn write_element(out: &mut String, element: &Element, scope: &mut NsMap, auto_prefix: &mut usize) {
    let base_scope = scope.len();
    // Declare the element's own nsmap entries that are not already in scope
    // with the same mapping (lxml only emits what is new on the element).
    let mut declared: NsMap = Vec::new();
    for (prefix, uri) in &element.nsmap {
        if !scope.iter().any(|(p, u)| p == prefix && u == uri) {
            scope.push((prefix.clone(), uri.clone()));
            declared.push((prefix.clone(), uri.clone()));
        }
    }

    // The rendered name of the element's tag.
    let (uri, local) = split_qname(&element.tag);
    let tag_name = match uri {
        None => local.to_string(),
        Some(uri) => match resolve_prefix(&element.nsmap, scope, uri, true) {
            PrefixResolution::Default => local.to_string(),
            PrefixResolution::Named(prefix) => format!("{prefix}:{local}"),
            PrefixResolution::NotFound => {
                let prefix = format!("ns{auto_prefix}");
                *auto_prefix += 1;
                scope.push((Some(prefix.clone()), uri.to_string()));
                declared.push((Some(prefix.clone()), uri.to_string()));
                format!("{prefix}:{local}")
            }
        },
    };

    // The rendered attribute names (resolved before writing the tag so that
    // a generated prefix is declared with the other namespaces).
    let mut attributes: Vec<(String, String)> = Vec::new();
    for (name, value) in &element.attrib {
        let Some(value) = value.as_str() else {
            continue;
        };
        let (uri, local) = split_qname(name);
        let rendered = match uri {
            None => local.to_string(),
            Some(uri) => match resolve_prefix(&element.nsmap, scope, uri, false) {
                PrefixResolution::Named(prefix) => format!("{prefix}:{local}"),
                PrefixResolution::Default | PrefixResolution::NotFound => {
                    // attributes are never in the default namespace: allocate
                    // a fresh prefix and declare it on this element
                    let prefix = format!("ns{auto_prefix}");
                    *auto_prefix += 1;
                    scope.push((Some(prefix.clone()), uri.to_string()));
                    declared.push((Some(prefix.clone()), uri.to_string()));
                    format!("{prefix}:{local}")
                }
            },
        };
        attributes.push((rendered, value.to_string()));
    }

    out.push('<');
    out.push_str(&tag_name);
    for (prefix, uri) in &declared {
        match prefix {
            None => out.push_str(&format!(" xmlns=\"{}\"", escape_attr(uri))),
            Some(prefix) => out.push_str(&format!(" xmlns:{prefix}=\"{}\"", escape_attr(uri))),
        }
    }
    for (name, value) in &attributes {
        out.push_str(&format!(" {}=\"{}\"", name, escape_attr(value)));
    }

    if element.text.is_some() || !element.children.is_empty() {
        out.push('>');
        if let Some(text) = &element.text {
            out.push_str(&escape_text(text));
        }
        for child in &element.children {
            write_element(out, child, scope, auto_prefix);
        }
        out.push_str(&format!("</{tag_name}>"));
    } else {
        out.push_str("/>");
    }

    scope.truncate(base_scope);
}

// ---------------------------------------------------------------------------
// dict_to_xml (dict_to_xml.py:5-110)
// ---------------------------------------------------------------------------

/// `convert_tag_to_lxml_convention(tag, is_attribute=False)`
/// (dict_to_xml.py:45): resolve a `prefix:local` name against the `nsmap`
/// (using the default namespace for non-attribute names) and return the lxml
/// `QName.text` form `{uri}local`; the name unchanged when the prefix is not
/// in the `nsmap`.
fn convert_tag_to_lxml_convention(tag: &str, is_attribute: bool, nsmap: &NsMap) -> OdooResult<String> {
    if tag.contains(':') {
        // `namespace, local_name = tag.split(':')` — more than one ':' does
        // not unpack in Python either
        let parts: Vec<&str> = tag.split(':').collect();
        if parts.len() != 2 {
            return Err(OdooError::internal(format!(
                "ValueError: too many values to unpack (expected 2), in tag {tag:?}"
            )));
        }
        let (namespace, local_name) = (parts[0], parts[1]);
        if let Some(uri) = nsmap_get(nsmap, Some(namespace)) {
            return Ok(format!("{{{uri}}}{local_name}"));
        }
    } else if !is_attribute {
        // Use the default namespace for non-attribute tags if it is defined
        // in nsmap,
        // e.g. {None: 'urn:oasis:names:specification:ubl:schema:xsd:Invoice-2'}
        if let Some(uri) = nsmap_get(nsmap, None) {
            return Ok(format!("{{{uri}}}{tag}"));
        }
    }
    Ok(tag.to_string())
}

/// `node['_nsmap']` as an `NsMap`. A `Value` object cannot hold the `None`
/// key, so every prefix of `_nsmap` is a named one; the default namespace
/// only comes through the `nsmap` argument (see the status file).
fn node_nsmap(node: &Object) -> OdooResult<NsMap> {
    Ok(node.iter().map(|(prefix, uri)| (Some(prefix.clone()), uri.to_string())).collect())
}

/// `dict_to_xml(node, *, nsmap={}, template=None, render_empty_nodes=False,
/// tag=None, path=None)` (dict_to_xml.py:5): helper to render a Python dict
/// as an XML node.
///
/// The dict is expected to be of the form:
/// - `'_tag'` is rendered as the node's tag
/// - `'_text'` is rendered as the node's text content
/// - `'_nsmap'` is rendered as the node's namespace map
/// - keys starting with `'_'` are not rendered
/// - `'_empty'` allows a specific empty element to be rendered
/// - simple values are rendered as attributes
/// - dicts are rendered as child nodes
/// - lists of dicts are also rendered as child nodes
///
/// :param node: The Python dict to render.
/// :param nsmap: (optional) A dict of namespaces to be used for rendering
///   the node.
/// :param template: (optional) A Python dict providing default values and an
///   order of keys for rendering the node.
/// :param render_empty_nodes: (optional) If True, empty nodes will be
///   rendered in the XML tree.
/// :param tag: (optional) The tag of the node to render (needed only for
///   recursive calls).
/// :param path: (optional) The path of the currently rendered node in the
///   XML tree (needed only for recursive calls).
/// :return: The rendered XML node, `None` when the node is empty and not
///   forced to render.
pub fn dict_to_xml(
    node: &Object,
    nsmap: &NsMap,
    template: Option<&Object>,
    render_empty_nodes: bool,
    tag: Option<&str>,
    path: Option<&str>,
) -> OdooResult<Option<Element>> {
    // `nsmap = nsmap | (node.get('_nsmap') or {})`
    let extra_nsmap = match node.get("_nsmap") {
        None | Some(Value::Null) => NsMap::new(),
        Some(Value::Object(object)) => node_nsmap(object)?,
        Some(other) => {
            return Err(OdooError::internal(format!(
                "TypeError: unsupported operand type(s) for |: 'dict' and '{}' (the _nsmap)",
                other.type_name()
            )));
        }
    };
    let nsmap = merge_nsmaps(nsmap, &extra_nsmap);

    // `if template is not None: node = dict.fromkeys(template) | node` —
    // ensure order of keys: the template keys first, overlaid by the node's
    // own entries.
    let node: Object = match template {
        Some(template) => {
            let mut merged: Object = template.keys().map(|key| (key.clone(), Value::Null)).collect();
            for (key, value) in node {
                merged.insert(key.clone(), value.clone());
            }
            merged
        }
        None => node.clone(),
    };

    // `tag = node.get('_tag') or (template or {}).get('_tag', tag)`
    let tag: Option<String> = match node.get("_tag") {
        Some(value) if value.is_truthy() => match value.as_str() {
            Some(tag) => Some(tag.to_string()),
            None => {
                return Err(OdooError::internal(format!(
                    "TypeError: wrong type for _tag: {}",
                    value.type_name()
                )));
            }
        },
        _ => match template.and_then(|template| template.get("_tag")) {
            Some(Value::Str(tag)) => Some(tag.clone()),
            Some(Value::Null) => None,
            Some(other) => {
                return Err(OdooError::internal(format!(
                    "TypeError: wrong type for the template _tag: {}",
                    other.type_name()
                )));
            }
            None => tag.map(str::to_string),
        },
    };

    // `if tag is None: raise ValueError(f"No tag was specified for node: {str(node)[:20]}")`
    let Some(tag) = tag else {
        return Err(OdooError::internal(format!(
            "No tag was specified for node: {}",
            Value::Object(node.clone()).py_repr().chars().take(20).collect::<String>()
        )));
    };

    // `if path is None: path = tag`
    let path = match path {
        Some(path) => path.to_string(),
        None => tag.clone(),
    };

    let mut element = Element::new(convert_tag_to_lxml_convention(&tag, false, &nsmap)?, nsmap.clone());

    // Add attributes (dict_to_xml.py:71-73)
    for (attr_name, attr_value) in &node {
        let is_complex = matches!(attr_value, Value::Object(_) | Value::Array(_));
        if !attr_name.starts_with('_') && !is_complex && !attr_value.is_null() && !matches!(attr_value, Value::Bool(false))
        {
            element.set(convert_tag_to_lxml_convention(attr_name, true, &nsmap)?, attr_value.to_string());
        }
    }

    // Add text content if present (dict_to_xml.py:76-78)
    match node.get("_text") {
        Some(text) if !text.is_null() && !matches!(text, Value::Bool(false)) => {
            let text = text.to_string();
            let cleaned = remove_control_characters(text.as_bytes());
            let cleaned = String::from_utf8(cleaned).map_err(|error| {
                OdooError::internal(format!("UnicodeDecodeError: invalid UTF-8 in the node text: {error}"))
            })?;
            element.text = Some(cleaned);
        }
        _ => {}
    }

    // Add child nodes (dict_to_xml.py:81-105)
    for (child_tag, child) in &node {
        let is_complex = matches!(child, Value::Object(_) | Value::Array(_));
        if !child_tag.starts_with('_') && is_complex {
            let child_template = template.and_then(|template| template.get(child_tag)).and_then(Value::as_object);
            let mut child_is_empty = true;
            // `child = [child]` when a single dict — child is a list of dicts
            let sub_children: Vec<&Value> = match child {
                Value::Array(items) => items.iter().collect(),
                Value::Object(_) => vec![child],
                _ => Vec::new(),
            };
            for sub_child in sub_children {
                if sub_child.is_null() {
                    continue;
                }
                let Some(sub_child) = sub_child.as_object() else {
                    return Err(OdooError::internal(format!(
                        "AttributeError: '{}' object has no attribute 'get' (child {child_tag})",
                        sub_child.type_name()
                    )));
                };
                let child_element = dict_to_xml(
                    sub_child,
                    &nsmap,
                    child_template,
                    render_empty_nodes,
                    Some(child_tag),
                    Some(&format!("{path}/{child_tag}")),
                )?;
                if let Some(child_element) = child_element {
                    element.append(child_element);
                    child_is_empty = false;
                }
            }

            // Check that all non-empty child nodes are defined in the template
            // (dict_to_xml.py:104-105)
            if let Some(template) = template {
                if !template.contains_key(child_tag) && !child_is_empty {
                    return Err(OdooError::internal(format!(
                        "The following child node is not defined in the template: {path}/{child_tag}"
                    )));
                }
            }
        }
    }

    // dict_to_xml.py:107-108: drop the node when it is empty and not forced
    // to render
    let keep = match node.get("_empty") {
        Some(empty) => empty.is_truthy(),
        None => render_empty_nodes,
    };
    if !keep && element.attrib.is_empty() && !element.text_is_truthy() && element.is_empty() {
        return Ok(None);
    }

    Ok(Some(element))
}

/// The model classes of this file (empty: this module only provides free
/// functions).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// Tests: odoo/addons/account/tests/test_dict_to_xml.py, verbatim (the
// `assertXmlEqual` comparisons become tostring() string comparisons).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// `dict_to_xml(node, ...)` with the recursive-call parameters fixed.
    fn render(
        node: Object,
        nsmap: NsMap,
        template: Option<Object>,
        render_empty_nodes: bool,
        tag: Option<&str>,
    ) -> OdooResult<Option<Element>> {
        dict_to_xml(&node, &nsmap, template.as_ref(), render_empty_nodes, tag, None)
    }

    /// An `NsMap` from `(prefix, uri)` pairs.
    fn nsmap_of(pairs: &[(&str, &str)]) -> NsMap {
        pairs.iter().map(|(prefix, uri)| (Some(prefix.to_string()), uri.to_string())).collect()
    }

    /// `etree.fromstring(expected)` for comparison with `tostring()`.
    fn assert_xml_equal(element: &Element, expected: &str) {
        assert_eq!(element.tostring(), expected, "for element {:?}", element);
    }

    /// test_10_empty_node: an empty node is not rendered.
    #[test]
    fn test_10_empty_node() {
        let element = render(vals! {}, Vec::new(), None, false, Some("Node")).expect("dict_to_xml");
        assert!(element.is_none());
    }

    /// test_11_render_empty_node.
    #[test]
    fn test_11_render_empty_node() {
        let element =
            render(vals! {}, Vec::new(), None, true, Some("Node")).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(&element, "<Node/>");
    }

    /// test_12_render_single_empty_node.
    #[test]
    fn test_12_render_single_empty_node() {
        let element = render(vals! {"_empty": true}, Vec::new(), None, false, Some("Node"))
            .expect("dict_to_xml")
            .expect("rendered");
        assert_xml_equal(&element, "<Node/>");
    }

    /// test_13_force_not_render_empty_node.
    #[test]
    fn test_13_force_not_render_empty_node() {
        let element = render(vals! {"_empty": false}, Vec::new(), None, true, Some("Node")).expect("dict_to_xml");
        assert!(element.is_none());
    }

    /// test_21_simple_node.
    #[test]
    fn test_21_simple_node() {
        let node = vals! {
            "_tag": "Node",
            "_text": "content",
            "_comment": "comment",
            "attribute1": "value1",
            "attribute2": null,
        };
        let element = render(node, Vec::new(), None, false, None).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(&element, "<Node attribute1=\"value1\">content</Node>");
    }

    /// test_22_simple_node_with_nsmap.
    #[test]
    fn test_22_simple_node_with_nsmap() {
        let node = vals! {
            "_tag": "ns1:Node",
            "_text": "content",
            "_comment": "comment",
            "attribute1": "value1",
            "ns2:attribute2": "value2",
            "ns2:attribute3": null,
        };
        let nsmap = vec![(None, "urn:ns0".to_string())].into_iter().chain(nsmap_of(&[("ns1", "urn:ns1"), ("ns2", "urn:ns2")])).collect();
        let element = render(node, nsmap, None, false, None).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(
            &element,
            "<ns1:Node xmlns=\"urn:ns0\" xmlns:ns1=\"urn:ns1\" xmlns:ns2=\"urn:ns2\" \
             attribute1=\"value1\" ns2:attribute2=\"value2\">content</ns1:Node>",
        );
    }

    /// test_23_default_namespace: the root and its child are both in the
    /// default namespace, the plain attributes are not.
    #[test]
    fn test_23_default_namespace() {
        let namespace = "urn:example";
        let node = vals! {
            "_tag": "Root",
            "id": "root",
            "Child": v!({
                "_text": "content",
                "id": "child",
            }),
        };
        let nsmap = vec![(None, namespace.to_string())];
        let element = render(node, nsmap, None, false, None).expect("dict_to_xml").expect("rendered");
        // `etree.QName(element).namespace` / `etree.QName(element[0]).namespace`
        assert_eq!(split_qname(&element.tag).0, Some(namespace));
        assert_eq!(split_qname(&element.children[0].tag).0, Some(namespace));
        assert_eq!(element.attrib.get("id").and_then(Value::as_str), Some("root"));
        assert_eq!(element.children[0].attrib.get("id").and_then(Value::as_str), Some("child"));
    }

    /// test_31_compound_node.
    #[test]
    fn test_31_compound_node() {
        let node = vals! {
            "_tag": "Parent",
            "Child1": v!({
                "_text": "content 1",
                "attribute1": "value1",
            }),
            "Child2": v!({
                "_text": null,
                "attribute2": null,
            }),
            "Child3": v!([
                v!({"attribute3": "value3"}),
                v!({"attribute4": "value4"}),
            ]),
        };
        let element = render(node, Vec::new(), None, false, None).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(
            &element,
            "<Parent><Child1 attribute1=\"value1\">content 1</Child1>\
             <Child3 attribute3=\"value3\"/><Child3 attribute4=\"value4\"/>\
             </Parent>",
        );
    }

    /// test_32_compound_node_render_empty_nodes.
    #[test]
    fn test_32_compound_node_render_empty_nodes() {
        let node = vals! {
            "_tag": "Parent",
            "Child1": v!({
                "_text": "content 1",
                "attribute1": "value1",
            }),
            "Child2": v!({
                "_text": null,
                "attribute2": null,
            }),
            "Child3": v!([
                v!({"attribute3": "value3"}),
                v!({"attribute4": null}),
                null,
            ]),
        };
        let element = render(node, Vec::new(), None, true, None).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(
            &element,
            "<Parent><Child1 attribute1=\"value1\">content 1</Child1>\
             <Child2/>\
             <Child3 attribute3=\"value3\"/>\
             <Child3/>\
             </Parent>",
        );
    }

    /// test_33_compound_node_with_template: the template defines the order
    /// of the keys.
    #[test]
    fn test_33_compound_node_with_template() {
        let node = vals! {
            "_tag": "Parent",
            "Child3": v!([
                v!({"attribute3": "value3"}),
                v!({"attribute4": "value4"}),
                null,
            ]),
            "Child2": v!({
                "_text": null,
                "attribute2": null,
            }),
            "Child1": v!({
                "_text": "content 1",
                "attribute1": "value1",
            }),
        };
        let template = vals! {"Child1": v!({}), "Child3": v!({})};
        let element = render(node, Vec::new(), Some(template), false, None)
            .expect("dict_to_xml")
            .expect("rendered");
        assert_xml_equal(
            &element,
            "<Parent><Child1 attribute1=\"value1\">content 1</Child1>\
             <Child3 attribute3=\"value3\"/>\
             <Child3 attribute4=\"value4\"/>\
             </Parent>",
        );
    }

    /// test_34_compound_node_with_template_raises: a non-empty child node
    /// that is not in the template raises `ValueError`.
    #[test]
    fn test_34_compound_node_with_template_raises() {
        let node = vals! {
            "_tag": "Parent",
            "Child3": v!([
                v!({"attribute3": "value3"}),
                v!({"attribute4": "value4"}),
                null,
            ]),
            "UnknownChild": v!({
                "_text": "something",
            }),
            "Child1": v!({
                "_text": "content 1",
                "attribute1": "value1",
            }),
        };
        let template = vals! {"Child1": v!({}), "Child3": v!({})};
        let error = render(node, Vec::new(), Some(template), false, None).expect_err("ValueError");
        assert!(
            error.to_string().contains(
                "The following child node is not defined in the template: Parent/UnknownChild"
            ),
            "{error}"
        );
    }

    /// test_35_compound_node_with_template_and_nsmap.
    #[test]
    fn test_35_compound_node_with_template_and_nsmap() {
        let node = vals! {
            "_tag": "Parent",
            "ns3:Child3": v!([
                v!({"attribute3": "value3"}),
                v!({"attribute4": "value4"}),
                null,
            ]),
            "ns2:Child2": v!({
                "_text": null,
                "attribute2": null,
            }),
            "ns1:Child1": v!({
                "_text": "content 1",
                "attribute1": "value1",
            }),
        };
        let template = vals! {"ns1:Child1": v!({}), "ns3:Child3": v!({})};
        let nsmap = vec![(None, "urn:ns0".to_string())]
            .into_iter()
            .chain(nsmap_of(&[("ns1", "urn:ns1"), ("ns2", "urn:ns2"), ("ns3", "urn:ns3")]))
            .collect();
        let element = render(node, nsmap, Some(template), false, None).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(
            &element,
            "<Parent xmlns=\"urn:ns0\" xmlns:ns1=\"urn:ns1\" xmlns:ns2=\"urn:ns2\" xmlns:ns3=\"urn:ns3\">\
             <ns1:Child1 attribute1=\"value1\">content 1</ns1:Child1>\
             <ns3:Child3 attribute3=\"value3\"/>\
             <ns3:Child3 attribute4=\"value4\"/>\
             </Parent>",
        );
    }

    /// test_40_complex_example.
    #[test]
    fn test_40_complex_example() {
        let node = vals! {
            "_tag": "Parent",
            "_comment": "comment",
            "ns1:Child1": v!([
                v!({
                    "ns2:attribute1": "value1",
                    "ns3:SubChild1": v!({
                        "_text": "content 1",
                        "attribute2": "value2",
                    }),
                    "ns3:SubChild2": v!({
                        "_text": null,
                    }),
                }),
                v!({
                    "ns2:attribute2": null,
                    "ns3:Subchild3": v!({
                        "_text": null,
                    }),
                }),
                null,
            ]),
        };
        let template = vals! {
            "ns1:Child1": v!({
                "ns3:SubChild1": v!({}),
            }),
        };
        let nsmap = vec![(None, "urn:ns0".to_string())]
            .into_iter()
            .chain(nsmap_of(&[("ns1", "urn:ns1"), ("ns2", "urn:ns2"), ("ns3", "urn:ns3")]))
            .collect();
        let element = render(node, nsmap, Some(template), false, None).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(
            &element,
            "<Parent xmlns=\"urn:ns0\" xmlns:ns1=\"urn:ns1\" xmlns:ns2=\"urn:ns2\" xmlns:ns3=\"urn:ns3\">\
             <ns1:Child1 ns2:attribute1=\"value1\">\
             <ns3:SubChild1 attribute2=\"value2\">content 1</ns3:SubChild1>\
             </ns1:Child1>\
             </Parent>",
        );
    }

    /// test_41_complex_example_render_empty_nodes.
    #[test]
    fn test_41_complex_example_render_empty_nodes() {
        let node = vals! {
            "_tag": "Parent",
            "_comment": "comment",
            "ns1:Child1": v!([
                v!({
                    "ns2:attribute1": "value1",
                    "ns3:SubChild1": v!({
                        "_text": "content 1",
                        "attribute2": "value2",
                    }),
                    "ns3:SubChild2": v!({
                        "_text": null,
                    }),
                }),
                v!({
                    "ns2:attribute2": null,
                    "ns3:Subchild3": v!({
                        "_text": null,
                    }),
                }),
                null,
            ]),
        };
        let template = vals! {
            "ns1:Child1": v!({
                "ns3:SubChild1": v!({}),
                "ns3:SubChild2": v!({}),
                "ns3:Subchild3": v!({}),
            }),
        };
        let nsmap = vec![(None, "urn:ns0".to_string())]
            .into_iter()
            .chain(nsmap_of(&[("ns1", "urn:ns1"), ("ns2", "urn:ns2"), ("ns3", "urn:ns3")]))
            .collect();
        let element = render(node, nsmap, Some(template), true, None).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(
            &element,
            "<Parent xmlns=\"urn:ns0\" xmlns:ns1=\"urn:ns1\" xmlns:ns2=\"urn:ns2\" xmlns:ns3=\"urn:ns3\">\
             <ns1:Child1 ns2:attribute1=\"value1\">\
             <ns3:SubChild1 attribute2=\"value2\">content 1</ns3:SubChild1>\
             <ns3:SubChild2/>\
             </ns1:Child1>\
             <ns1:Child1>\
             <ns3:Subchild3/>\
             </ns1:Child1>\
             </Parent>",
        );
    }

    /// The `ValueError` of dict_to_xml.py:63 when no tag was given.
    #[test]
    fn test_no_tag_raises() {
        let error = render(vals! {}, Vec::new(), None, false, None).expect_err("ValueError");
        assert!(error.to_string().contains("No tag was specified for node: {}"), "{error}");
    }

    /// `remove_control_characters` is applied to the text content
    /// (dict_to_xml.py:78).
    #[test]
    fn test_text_without_control_characters() {
        let node = vals! {"_tag": "Node", "_text": "a\u{7}b"};
        let element = render(node, Vec::new(), None, false, None).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(&element, "<Node>ab</Node>");
    }

    /// Text escaping in content and attribute values.
    #[test]
    fn test_text_and_attribute_escaping() {
        let node = vals! {"_tag": "Node", "_text": "a<b&c", "attr": "x\"y&z"};
        let element = render(node, Vec::new(), None, false, None).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(&element, "<Node attr=\"x&quot;y&amp;z\">a&lt;b&amp;c</Node>");
    }

    /// Non-str attribute values are rendered like Python `str()`: numbers,
    /// `True` (False is skipped like `None`).
    #[test]
    fn test_attribute_value_shapes() {
        let node = vals! {"_tag": "Node", "count": 3, "ratio": 2.5, "flag": true, "off": false};
        let element = render(node, Vec::new(), None, false, None).expect("dict_to_xml").expect("rendered");
        assert_xml_equal(&element, "<Node count=\"3\" ratio=\"2.5\" flag=\"True\"/>");
    }

    /// A tag with more than one ':' does not unpack (dict_to_xml.py:48).
    #[test]
    fn test_tag_with_two_colons_raises() {
        let node = vals! {"_tag": "a:b:c"};
        let error = render(node, nsmap_of(&[("a", "urn:a"), ("b", "urn:b")]), None, false, None).expect_err("ValueError");
        assert!(error.to_string().contains("too many values to unpack"), "{error}");
    }

    /// The `_tag` of the template is used when the node has none.
    #[test]
    fn test_tag_from_template() {
        let node = vals! {"attribute": "value"};
        let template = vals! {"_tag": "FromTemplate"};
        let element = render(node, Vec::new(), Some(template), false, Some("Ignored"))
            .expect("dict_to_xml")
            .expect("rendered");
        assert_xml_equal(&element, "<FromTemplate attribute=\"value\"/>");
    }

    /// The file defines no model: `defs()` stays empty.
    #[test]
    fn test_defs_is_empty() {
        assert!(defs().is_empty());
    }
}
