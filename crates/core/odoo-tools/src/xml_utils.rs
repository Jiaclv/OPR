//! Port of `odoo/tools/xml_utils.py` (unit: tools-f).
//!
//! Utilities for generating, parsing and checking XML files, on top of the
//! repository-wide XML tree types ([`tree`], built over `sxd-document`).
//!
//! The XSD-based helpers (`_check_with_xsd`, `load_xsd_files_from_url`,
//! `validate_xml_from_attachment`, and the `odoo_resolver` that resolves
//! schema imports from `ir.attachment`) need an XML-Schema engine and the
//! ORM's `ir.attachment`, neither of which exists in the Rust dependency set
//! yet: they keep their signatures and `todo!()` (see `porting/status/tools-f.md`).
//!
//! Not ported (module machinery):
//! - `__all__` — Python import machinery.

#[path = "xml_utils/tree.rs"]
pub mod tree;
#[path = "xml_utils/serialize.rs"]
pub mod serialize;
#[path = "xml_utils/xpath.rs"]
pub mod xpath;

pub use tree::{XmlTree, XmlNode};

use odoo::prelude::*;

/// The characters to be escaped are the control characters #x0 to #x1F and
/// #x7F (most of which cannot appear in XML). XML processors must accept any
/// character in the range specified for Char:
/// `Char ::= #x9 | #xA | #xD | [#x20-#xD7FF] | [#xE000-#xFFFD] | [#x10000-#x10FFFF]`
/// source: https://www.w3.org/TR/xml/
///
/// `remove_control_characters(byte_node: bytes) -> bytes`. On valid UTF-8
/// input this is a per-character filter over the Python regex ranges (note
/// that `\u{7f}` falls inside `\u{20}-\u{D7FF}` and is kept, despite the
/// docstring); on invalid UTF-8 the ASCII control bytes are still removed and
/// the other bytes pass through, like the byte-level regex.
pub fn remove_control_characters(byte_node: &[u8]) -> Vec<u8> {
    match std::str::from_utf8(byte_node) {
        Ok(text) => {
            let mut out = Vec::with_capacity(byte_node.len());
            for c in text.chars() {
                let allowed = matches!(c, '\u{9}' | '\u{A}' | '\u{D}')
                    || matches!(c, '\u{20}'..='\u{D7FF}')
                    || matches!(c, '\u{E000}'..='\u{FFFD}')
                    || matches!(c, '\u{10000}'..='\u{10FFFF}');
                if allowed {
                    let mut buf = [0u8; 4];
                    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                }
            }
            out
        }
        Err(_) => {
            // not UTF-8: only the single-byte control characters can be
            // identified safely
            byte_node
                .iter()
                .copied()
                .filter(|&b| b >= 0x20 || b == 0x9 || b == 0xA || b == 0xD)
                .collect()
        }
    }
}

/// Odoo specific file resolver that can be added to the XML Parser.
///
/// It will search filenames in the `ir.attachment` model. The `env` parameter
/// of the Python constructor is the ORM environment, which this crate does
/// not have yet; it is left to the integrator (the struct only carries the
/// prefix, and [`OdooResolver::resolve`] is a `todo!()`).
pub struct OdooResolver {
    /// Prefix tried before the file name (`{prefix}.{url}`).
    pub prefix: String,
}

impl OdooResolver {
    /// `odoo_resolver(env, prefix)`.
    pub fn new(_env: &odoo::Value, prefix: &str) -> OdooResolver {
        OdooResolver { prefix: prefix.to_string() }
    }

    /// Search `url` in `ir.attachment` and return the resolved content.
    pub fn resolve(&self, _url: &str) -> Option<Vec<u8>> {
        todo!("TODO(port): xml_utils.py:58 uses env['ir.attachment'].search (unit odoo-orm)")
    }
}

/// Get the XSD data from `path` (a file opened with `misc.file_open`) or
/// `url` (saved as `ir.attachment`), validate every `xmls` document against
/// it, then remove the attachment.
///
/// Requires the ORM (`ir.attachment`) and `misc.file_open` (unit tools-a):
/// `todo!()` at the first ORM call.
pub fn _validate_xml(env: &odoo::Value, url: &str, path: &str, xmls: &[Vec<u8>]) -> OdooResult<()> {
    let _ = (env, url, path, xmls);
    todo!(
        "TODO(port): xml_utils.py:65 uses env['ir.attachment'].create and misc.file_open \
         (unit odoo-orm / tools-a)"
    )
}

/// Check an XML against an XSD schema.
///
/// This will raise a UserError if the XML file is not valid according to the
/// XSD file.
///
/// * `tree_or_str`: representation of the tree to be checked
/// * `stream`: the byte stream used to build the XSD schema (a path or an
///   attachment name). If `env` is given, it can also be the name of an
///   attachment in the filestore
/// * `env`: enables resolving the imports of the schema in the filestore with
///   `ir.attachment` (placeholder for the future ORM environment)
/// * `prefix`: prefix tried when resolving the imports of the schema
///
/// No Rust dependency provides XSD validation (lxml's `etree.XMLSchema`), so
/// the whole function is a `todo!()`.
pub fn _check_with_xsd(
    tree_or_str: XmlContent<'_>,
    stream: &str,
    env: Option<&odoo::Value>,
    prefix: Option<&str>,
) -> OdooResult<()> {
    let _ = (tree_or_str, stream, env, prefix);
    todo!(
        "TODO(port): xml_utils.py:113 needs an XSD validation engine \
         (lxml etree.XMLSchema has no Rust equivalent dependency)"
    )
}

/// The accepted shapes of `cleanup_xml_node`'s / `_check_with_xsd`'s
/// `xml_node_or_string` parameter (`etree._Element | str | bytes`).
pub enum XmlContent<'d> {
    Node(XmlNode<'d>),
    Str(String),
    Bytes(Vec<u8>),
}

/// Generate a hierarchical chain of nodes.
///
/// Each new node being the child of the previous one based on the tags
/// contained in `nodes_list`, under the given node `first_parent_node`.
///
/// * `first_parent_node`: parent of the created tree/chain
/// * `nodes_list`: tag names to be created
/// * `last_node_value`: if specified, set the last node's text to this value
///
/// Returns the list of created nodes.
pub fn create_xml_node_chain<'d>(
    first_parent_node: &XmlNode<'d>,
    nodes_list: &[&str],
    last_node_value: Option<&str>,
) -> Vec<XmlNode<'d>> {
    let document = first_parent_node.document();
    let mut res = Vec::with_capacity(nodes_list.len());
    let mut current_node = *first_parent_node;
    for tag in nodes_list {
        let child = XmlNode::Element(document.create_element(*tag));
        current_node.append(child);
        current_node = child;
        res.push(child);
    }

    if let Some(value) = last_node_value {
        current_node.set_text(Some(value));
    }
    res
}

/// Create a new node.
///
/// * `parent_node`: parent of the created node
/// * `node_name`: name of the created node
/// * `node_value`: value of the created node (optional)
///
/// Returns the created node.
pub fn create_xml_node<'d>(
    parent_node: &XmlNode<'d>,
    node_name: &str,
    node_value: Option<&str>,
) -> XmlNode<'d> {
    create_xml_node_chain(parent_node, &[node_name], node_value)
        .into_iter()
        .next()
        .expect("create_xml_node_chain with one tag returns one node")
}

/// Clean up the sub-tree of the provided XML node, in place.
///
/// This is the `etree._Element` branch of `cleanup_xml_node` (the node is
/// modified in place; the Python function returns the same instance, so does
/// this one).
///
/// * `remove_blank_text`: if true, removes whitespace-only text from nodes
/// * `remove_blank_nodes`: if true, removes leaf nodes with no text
///   (iterative, depth-first, done after remove_blank_text)
/// * `indent_level`: depth or level of node within root tree (use -1 to leave
///   indentation as-is)
/// * `indent_space`: string to use for indentation (use '' to remove all
///   indentation)
pub fn cleanup_xml_node<'d>(
    xml_node: &XmlNode<'d>,
    remove_blank_text: bool,
    remove_blank_nodes: bool,
    indent_level: i64,
    indent_space: &str,
) -> XmlNode<'d> {
    leaf_iter(
        None,
        *xml_node,
        indent_level,
        remove_blank_text,
        remove_blank_nodes,
        indent_space,
    );
    *xml_node
}

/// `cleanup_xml_node(xml_string, ...)` for the `str`/`bytes` branch: parse
/// (after `remove_control_characters`, like the Python `recover=True` parser
/// setup) and clean the result. Returns the parsed tree; get its root with
/// [`XmlTree::root_element`].
///
/// Deviation: lxml's `XMLParser(recover=True)` tolerates malformed XML; the
/// sxd parser is strict, so a syntax error is returned as an
/// `OdooError::internal` (the Python raises `XMLSyntaxError` there).
pub fn cleanup_xml_node_from_string(
    xml_node_or_string: &str,
    remove_blank_text: bool,
    remove_blank_nodes: bool,
    indent_level: i64,
    indent_space: &str,
) -> OdooResult<XmlTree> {
    let bytes = remove_control_characters(xml_node_or_string.as_bytes());
    let tree = XmlTree::parse_bytes(&bytes)?;
    if let Some(root) = tree.root_element() {
        cleanup_xml_node(&root, remove_blank_text, remove_blank_nodes, indent_level, indent_space);
    }
    Ok(tree)
}

/// The recursive worker of `cleanup_xml_node` (`leaf_iter` in the Python).
fn leaf_iter<'d>(
    parent_node: Option<XmlNode<'d>>,
    node: XmlNode<'d>,
    level: i64,
    remove_blank_text: bool,
    remove_blank_nodes: bool,
    indent_space: &str,
) {
    // depth-first: any inner node may become a leaf once children are removed
    let children = node.element_children();
    for child_node in children {
        leaf_iter(
            Some(node),
            child_node,
            if level < 0 { level } else { level + 1 },
            remove_blank_text,
            remove_blank_nodes,
            indent_space,
        );
    }

    // Indentation
    if level >= 0 {
        let indent = format!("\n{}", indent_space.repeat(level as usize));
        let tail_blank = node.tail().map(|t| t.trim().is_empty()).unwrap_or(true);
        if tail_blank {
            let new_tail = match parent_node {
                None => "\n".to_string(),
                Some(_) => indent.clone(),
            };
            node.set_tail(Some(&new_tail));
        }
        if !node.is_empty() {
            let text_blank = node.text().map(|t| t.trim().is_empty()).unwrap_or(true);
            if text_blank {
                // First child's indentation is parent's text
                node.set_text(Some(&format!("{indent}{indent_space}")));
            }
            if let Some(last_child) = node.element_children().pop() {
                if last_child.tail().as_deref() == Some(&format!("{indent}{indent_space}")) {
                    // Last child's tail is parent's closing tag indentation
                    last_child.set_tail(Some(&indent));
                }
            }
        }
    }

    // Removal condition: node is leaf (not root nor inner node)
    if let Some(parent) = parent_node {
        if node.is_empty() {
            if remove_blank_text && node.text().map(|t| t.trim().is_empty()).unwrap_or(false) {
                // node.text is None iff node.tag is self-closing (text='' creates closing tag)
                node.set_text(Some(""));
            }
            if remove_blank_nodes && node.text().map(|t| t.is_empty()).unwrap_or(true) {
                parent.remove(&node);
            }
        }
    }
}

/// Load XSD file or ZIP archive. Save XSD files as `ir.attachment`.
///
/// An XSD attachment is saved as `{xsd_name_prefix}.{filename}` where the
/// filename is either the filename obtained from the URL or from the ZIP
/// archive, or the `file_name` param if it is specified and a single XSD is
/// being downloaded. A typical prefix is the calling module's name.
///
/// For ZIP archives, XSD files inside it will be saved as attachments,
/// depending on the provided list of XSD names. ZIP archives themselves are
/// not saved.
///
/// The XSD files content can be modified by providing the
/// `modify_xsd_content` function as argument. Typically, this is used when
/// XSD files depend on each other (with the `schemaLocation` attribute), but
/// it can be used for any purpose.
///
/// Returns every XSD attachment created/fetched, or `false` when an error
/// occurred (see the warning logs of the Python).
///
/// Requires HTTP (`requests`), ZIP reading and the ORM (`ir.attachment`):
/// `todo!()`.
#[allow(clippy::too_many_arguments)]
pub fn load_xsd_files_from_url(
    env: &odoo::Value,
    url: &str,
    file_name: Option<&str>,
    _force_reload: bool,
    _request_max_timeout: u64,
    xsd_name_prefix: &str,
    xsd_names_filter: Option<&[String]>,
    modify_xsd_content: Option<&dyn Fn(&[u8]) -> Vec<u8>>,
) -> OdooResult<odoo::Value> {
    let _ = (env, url, file_name, xsd_name_prefix, xsd_names_filter, modify_xsd_content);
    todo!(
        "TODO(port): xml_utils.py:208 uses requests, zipfile and env['ir.attachment'] \
         (unit odoo-orm; no ZIP reader dependency in this crate)"
    )
}

/// Try and validate the XML content with an XSD attachment. If the XSD
/// attachment cannot be found in database, skip validation without raising.
///
/// Returns the result of [`_check_with_xsd`]. (`reload_files_function` is
/// deprecated in the Python.)
///
/// Requires `_check_with_xsd` with the ORM (`ir.attachment`): `todo!()`.
pub fn validate_xml_from_attachment(
    env: &odoo::Value,
    xml_content: &str,
    xsd_name: &str,
    _reload_files_function: Option<&dyn Fn()>,
    prefix: Option<&str>,
) -> OdooResult<()> {
    let prefixed_xsd_name = match prefix {
        Some(prefix) => format!("{prefix}.{xsd_name}"),
        None => xsd_name.to_string(),
    };
    let _ = (env, xml_content, prefixed_xsd_name);
    todo!(
        "TODO(port): xml_utils.py:330 calls _check_with_xsd with env['ir.attachment'] \
         (unit odoo-orm; no XSD engine)"
    )
}

/// `find_xml_value(xpath, xml_element, namespaces=None)`: the text of the
/// first node matching the XPath, or `None`.
pub fn find_xml_value<'d>(
    xpath: &str,
    xml_element: &XmlNode<'d>,
    namespaces: Option<&[(String, String)]>,
) -> OdooResult<Option<String>> {
    let elements = xpath::xpath_elements(*xml_element, xpath, namespaces.unwrap_or(&[]))?;
    Ok(elements.first().and_then(|element| element.text()))
}

/// Yield leaf attachment nodes in `tree` (the Python is a generator; the
/// matches are collected eagerly, which is how the callers use it).
///
/// Finds EmbeddedDocumentBinaryObject (UBL) and Attachment nodes.
/// `tree` is expected to have comments and processing instructions removed.
pub fn get_xml_embedded_attachment_nodes<'d>(
    tree: &XmlNode<'d>,
) -> impl Iterator<Item = XmlNode<'d>> {
    let mut nodes = tree.iterfind_any_namespace("EmbeddedDocumentBinaryObject");
    nodes.extend(tree.iterfind_any_namespace("Attachment"));
    nodes.into_iter().filter(|attachment_node| attachment_node.is_empty())
}

/// Return the parsed tree if the file is a valid XML file, `None` otherwise.
///
/// * `name`: file name, used to detect XML files with a `text/plain`
///   mimetype (e.g. when created by users not allowed to upload XML-like
///   files, see `ir.attachment._check_contents`)
/// * `content`: file content
/// * `mimetype`: file mimetype
/// * `with_embeddings_only`: return `None` for XML files that cannot embed
///   attachments, without parsing them (see
///   [`get_xml_embedded_attachment_nodes`])
///
/// Comments and processing instructions are removed at parse time (lxml's
/// `XMLParser(remove_comments=True, remove_pis=True)`): their tail text is
/// merged with the surrounding text like lxml does. `resolve_entities=False`
/// has no equivalent: the sxd parser only knows the five predefined entities.
pub fn get_xml_file_tree(
    name: &str,
    content: &[u8],
    mimetype: &str,
    with_embeddings_only: bool,
) -> OdooResult<Option<XmlTree>> {
    if content.is_empty() || mimetype.is_empty() {
        return Ok(None);
    }
    if !(mimetype.ends_with("/xml")
        || (mimetype == "text/plain" && name.to_lowercase().ends_with(".xml")))
    {
        return Ok(None);
    }

    // quick filters, to not parse the XML most of the cases
    if with_embeddings_only
        && !contains_subslice(content, b"EmbeddedDocumentBinaryObject")
        && !contains_subslice(content, b"Attachment")
    {
        return Ok(None);
    }

    match XmlTree::parse_bytes(content) {
        Ok(tree) => {
            if let Some(root) = tree.root_element() {
                strip_comments_and_pis(&root);
            }
            Ok(Some(tree))
        }
        // Python catches etree.XMLSyntaxError and returns None; the sxd
        // parser failures are all syntax errors
        Err(_) => Ok(None),
    }
}

fn contains_subslice(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Remove comments and processing instructions, merging their tail text into
/// the surrounding text (what lxml's `remove_comments=True`/`remove_pis=True`
/// do at parse time).
fn strip_comments_and_pis<'d>(root: &XmlNode<'d>) {
    for child in root.element_children() {
        strip_comments_and_pis(&child);
        if child.is_skipped_element_type() {
            merge_tail_into_previous(root, &child);
            root.remove(&child);
        }
    }
}

/// Append `node`'s tail to the text before it (previous sibling's tail or the
/// parent's text), then clear it — used when removing nodes at parse time.
fn merge_tail_into_previous<'d>(parent: &XmlNode<'d>, node: &XmlNode<'d>) {
    let Some(tail) = node.tail() else { return };
    node.set_tail(None);
    if tail.is_empty() {
        return;
    }
    // the previous lxml sibling of `node` among the raw children
    let element = parent.as_element().expect("parent of sibling is an element");
    let siblings = element.children();
    let position = siblings
        .iter()
        .position(|c| {
            let as_node = match c {
                sxd_document::dom::ChildOfElement::Element(e) => Some(XmlNode::Element(*e)),
                sxd_document::dom::ChildOfElement::Text(t) => Some(XmlNode::Text(*t)),
                sxd_document::dom::ChildOfElement::Comment(cm) => Some(XmlNode::Comment(*cm)),
                sxd_document::dom::ChildOfElement::ProcessingInstruction(pi) => {
                    Some(XmlNode::ProcessingInstruction(*pi))
                }
            };
            as_node == Some(*node)
        })
        .unwrap_or(0);
    let mut previous: Option<XmlNode<'d>> = None;
    for sibling in siblings[..position].iter().rev() {
        match sibling {
            sxd_document::dom::ChildOfElement::Text(_) => continue,
            sxd_document::dom::ChildOfElement::Element(e) => {
                previous = Some(XmlNode::Element(*e));
            }
            sxd_document::dom::ChildOfElement::Comment(c) => {
                previous = Some(XmlNode::Comment(*c));
            }
            sxd_document::dom::ChildOfElement::ProcessingInstruction(pi) => {
                previous = Some(XmlNode::ProcessingInstruction(*pi));
            }
        }
        if previous.is_some() {
            break;
        }
    }
    match previous {
        Some(prev) => {
            let mut new_tail = prev.tail().unwrap_or_default();
            new_tail.push_str(&tail);
            prev.set_tail(Some(&new_tail));
        }
        None => {
            let mut new_text = parent.text().unwrap_or_default();
            new_text.push_str(&tail);
            parent.set_text(Some(&new_text));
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
    fn test_remove_control_characters() {
        // The regex ranges keep \u{7f} (in \u{20}-\u{D7FF}) despite the
        // docstring — replicate the regex, not the doc. Kept: tab, newline,
        // carriage return, everything >= \u{20}.
        let input: &str = "a\u{0}b\u{1}c\u{8}\td\u{b}\ne\u{c}\rf\u{7f}g\u{e0}h\u{1F600}i";
        let output = remove_control_characters(input.as_bytes());
        assert_eq!(String::from_utf8(output).unwrap(), "abc\td\ne\rf\u{7f}g\u{e0}h\u{1F600}i");
        // invalid UTF-8: control bytes dropped, others kept
        let raw = [0x41, 0x01, 0xE9, 0x09];
        assert_eq!(remove_control_characters(&raw), vec![0x41, 0xE9, 0x09]);
    }

    #[test]
    fn test_create_xml_node_chain() {
        let tree = XmlTree::new();
        let root = tree.create_element("root");
        let chain = create_xml_node_chain(&root, &["a", "b", "c"], Some("value"));
        assert_eq!(chain.len(), 3);
        assert_eq!(root.len(), 1);
        let a = root.element_children()[0];
        assert_eq!(a.tag().as_deref(), Some("a"));
        assert_eq!(a.element_children()[0].tag().as_deref(), Some("b"));
        let c = chain[2];
        assert_eq!(c.text().as_deref(), Some("value"));
    }

    #[test]
    fn test_create_xml_node() {
        let tree = XmlTree::new();
        let root = tree.create_element("root");
        let child = create_xml_node(&root, "child", Some("x"));
        assert_eq!(child.tag().as_deref(), Some("child"));
        assert_eq!(child.text().as_deref(), Some("x"));
        assert_eq!(child.getparent(), Some(root));
    }

    #[test]
    fn test_cleanup_xml_node() {
        let tree = cleanup_xml_node_from_string(
            "<a>  <b>x  </b>  <c>  <d>y</d>  </c> </a>",
            true,
            true,
            0,
            "  ",
        )
        .unwrap();
        let out = tree.tostring().unwrap();
        // "x  " (b's text) is meaningful so it stays; b's tail is re-indented
        assert_eq!(out, "<a>\n  <b>x  </b>\n  <c>\n    <d>y</d>\n  </c>\n</a>");
    }

    #[test]
    fn test_cleanup_xml_node_removes_blank_leaves() {
        // blank leaves (whitespace-only or empty text) are removed, tail
        // included, like lxml's remove(); empty parents follow them
        let tree =
            cleanup_xml_node_from_string("<a>  <b>  <c>   </c>  </b>  <d>  <e/>t  </d> </a>", true, true, 0, "  ")
                .unwrap();
        let out = tree.tostring().unwrap();
        // the root keeps its (never-cleaned) text since it is not a leaf
        assert_eq!(out, "<a>  </a>");
    }

    #[test]
    fn test_cleanup_xml_node_no_removal() {
        // remove_blank_nodes=False keeps the blank leaves (with text='')
        let tree = cleanup_xml_node_from_string("<a><b>  </b></a>", true, false, -1, "  ").unwrap();
        let out = tree.tostring().unwrap();
        assert_eq!(out, "<a><b></b></a>");
    }

    #[test]
    fn test_cleanup_xml_node_indent_level() {
        // indent_level=1: the root node is indented as if it were one level deep
        let tree = cleanup_xml_node_from_string("<a><b>t</b></a>", true, true, 1, "\t").unwrap();
        let out = tree.tostring().unwrap();
        assert_eq!(out, "<a>\n\t\t<b>t</b>\n\t</a>");
    }

    #[test]
    fn test_cleanup_xml_node_no_indent() {
        let tree =
            cleanup_xml_node_from_string("<a><b>  <c/>  </b></a>", true, false, -1, "").unwrap();
        let out = tree.tostring().unwrap();
        // level -1: no indentation is touched
        assert_eq!(out, "<a><b>  <c/>  </b></a>");
    }

    #[test]
    fn test_find_xml_value() {
        let tree = XmlTree::parse_str("<invoice><ref>R1</ref><amount>3</amount></invoice>").unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(find_xml_value("//ref", &root, None).unwrap(), Some("R1".to_string()));
        assert_eq!(find_xml_value("//missing", &root, None).unwrap(), None);
        assert_eq!(find_xml_value("//amount", &root, None).unwrap(), Some("3".to_string()));
    }

    #[test]
    fn test_get_xml_embedded_attachment_nodes() {
        let tree = XmlTree::parse_str(
            "<inv><EmbeddedDocumentBinaryObject>abc</EmbeddedDocumentBinaryObject>\
             <x><Attachment><inner/></Attachment></x><Attachment/></inv>",
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let nodes: Vec<_> = get_xml_embedded_attachment_nodes(&root).collect();
        // the second one has a child: only 1st and 3rd are yielded
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].local_name(), "EmbeddedDocumentBinaryObject");
        assert_eq!(nodes[1].local_name(), "Attachment");
    }

    #[test]
    fn test_get_xml_file_tree_filters() {
        assert!(get_xml_file_tree("a.txt", b"<a/>", "text/plain", false).unwrap().is_none());
        assert!(
            get_xml_file_tree("a.xml", b"<a/>", "text/plain", false)
                .unwrap()
                .is_some()
        );
        assert!(
            get_xml_file_tree("a.xml", b"<a/>", "application/xml", false)
                .unwrap()
                .is_some()
        );
        // quick filter on embeddings
        assert!(
            get_xml_file_tree("a.xml", b"<a/>", "application/xml", true)
                .unwrap()
                .is_none()
        );
        assert!(
            get_xml_file_tree(
                "a.xml",
                b"<a><EmbeddedDocumentBinaryObject>x</EmbeddedDocumentBinaryObject></a>",
                "application/xml",
                true
            )
            .unwrap()
            .is_some()
        );
        // empty content
        assert!(get_xml_file_tree("a.xml", b"", "application/xml", false).unwrap().is_none());
        // broken XML
        assert!(
            get_xml_file_tree("a.xml", b"<a><b></a>", "application/xml", false)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn test_get_xml_file_tree_strips_comments_and_pis() {
        let tree = get_xml_file_tree(
            "a.xml",
            b"<a>x<!--comment-->y<?pi data?><b/></a>",
            "application/xml",
            false,
        )
        .unwrap()
        .unwrap();
        let root = tree.root_element().unwrap();
        // comment removed: texts merged into one
        assert_eq!(root.text().as_deref(), Some("xy"));
        let children = root.element_children();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].tag().as_deref(), Some("b"));
    }
}
