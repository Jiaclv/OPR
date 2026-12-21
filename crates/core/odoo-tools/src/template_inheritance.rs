//! Port of `odoo/tools/template_inheritance.py` (unit: tools-f).
//!
//! The core of view inheritance: locate the nodes of a source architecture
//! designated by an inheriting view's spec nodes, then apply the changes
//! (`position="inside"/"before"/"after"/"replace"/"attributes"`, `move`,
//! `t-*` attributes). Everything runs on the repository-wide XML tree types
//! ([`crate::xml_utils::tree`]).
//!
//! Not ported (module machinery):
//! - `__all__ = []` — Python import machinery.
//! - `from odoo.tools.translate import LazyTranslate` / `_lt = ...` — the
//!   translation wrappers; messages stay in English per the porting guide.
//! - `_logger` — the Python file logs nothing.

use std::cell::RefCell;
use std::collections::HashSet;
use std::collections::VecDeque;

use odoo::prelude::*;

use once_cell::sync::Lazy;
use regex::Regex;

use crate::xml_utils::serialize::tostring_with_tail;
use crate::xml_utils::tree::XmlNode;
use crate::xml_utils::xpath;

/// `\n[ \t]*$` — the whitespace run at the end of a text/tail.
static RSTRIP_REGEXP: Lazy<Regex> = Lazy::new(|| Regex::new(r"\n[ \t]*$").unwrap());

/// Attribute names that contain Python expressions.
pub static PYTHON_ATTRIBUTES: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    ["readonly", "required", "invisible", "column_invisible", "t-if", "t-elif"]
        .into_iter()
        .collect()
});

/// The `re.search` of `RSTRIP_REGEXP`, returning the matched text
/// (`result.group(0)`). Python's `$` also matches right before a trailing
/// newline, which the Rust regex does not do — emulate it.
fn rstrip_search(text: &str) -> Option<String> {
    if let Some(m) = RSTRIP_REGEXP.find(text) {
        return Some(m.as_str().to_string());
    }
    if let Some(stripped) = text.strip_suffix('\n') {
        if let Some(m) = RSTRIP_REGEXP.find(stripped) {
            return Some(m.as_str().to_string());
        }
    }
    None
}

/// Is this node an `apply-inheritance-specs-node-removal` processing
/// instruction (the marker left behind by `position="replace"` with
/// `inherit_branding`)?
fn is_node_removal_pi<'d>(node: &XmlNode<'d>) -> bool {
    match node.as_processing_instruction() {
        Some(pi) => pi.target() == "apply-inheritance-specs-node-removal",
        None => false,
    }
}

/// Insert the children of `spec` before `node`, preserving the text layout
/// (`spec`'s text goes right before `node`, and the whitespace that was there
/// is pushed to the end of `spec`'s content).
fn add_stripped_items_before<'d>(
    node: &XmlNode<'d>,
    spec: &XmlNode<'d>,
    extract: &dyn Fn(&XmlNode<'d>) -> OdooResult<XmlNode<'d>>,
) -> OdooResult<()> {
    let text = spec.text().unwrap_or_default();

    let before_text: String;
    // the nearest preceding sibling that is not a node-removal PI
    let prev = node
        .preceding_siblings()
        .into_iter()
        .find(|n| !is_node_removal_pi(n));
    let fallback_text = if spec.text().is_none() { None } else { Some(String::new()) };
    match prev {
        None => {
            let parent = node.getparent().ok_or_else(|| {
                OdooError::internal("add_stripped_items_before on a node without parent")
            })?;
            let parent_text = parent.text();
            let result = parent_text.as_deref().and_then(|t| rstrip_search(t));
            before_text = result.unwrap_or_default();
            let new_text = format!("{}{}", parent_text.unwrap_or_default().trim_end(), text);
            let new_text = if new_text.is_empty() { fallback_text } else { Some(new_text) };
            parent.set_text(new_text.as_deref());
        }
        Some(prev) => {
            let prev_tail = prev.tail();
            let result = prev_tail.as_deref().and_then(|t| rstrip_search(t));
            before_text = result.unwrap_or_default();
            let new_tail = format!("{}{}", prev_tail.unwrap_or_default().trim_end(), text);
            prev.set_tail(Some(&new_tail));
        }
    }

    if !spec.is_empty() {
        let last = spec.element_children().pop().expect("spec has children");
        let new_tail = format!("{}{}", last.tail().unwrap_or_default().trim_end(), before_text);
        last.set_tail(Some(&new_tail));
    } else {
        let new_text = format!("{}{}", spec.text().unwrap_or_default().trim_end(), before_text);
        spec.set_text(Some(&new_text));
    }

    for child in spec.element_children() {
        let mut child = child;
        if child.get("position") == Some("move") {
            let tail = child.tail();
            child = extract(&child)?;
            child.set_tail(tail.as_deref());
        }
        node.addprevious(child);
    }
    Ok(())
}

/// Add text before ``node`` in its XML tree.
pub fn add_text_before<'d>(node: &XmlNode<'d>, text: Option<&str>) {
    let Some(text) = text else { return };
    match node.getprevious() {
        Some(prev) => {
            let new_tail = format!("{}{}", prev.tail().unwrap_or_default(), text);
            prev.set_tail(Some(&new_tail));
        }
        None => {
            if let Some(parent) = node.getparent() {
                let new_text = format!("{}{}", parent.text().unwrap_or_default().trim_end(), text);
                parent.set_text(Some(&new_text));
            }
        }
    }
}

/// Remove ``node`` but not its tail, from its XML tree.
pub fn remove_element<'d>(node: &XmlNode<'d>) -> OdooResult<()> {
    add_text_before(node, node.tail().as_deref());
    node.set_tail(None);
    let parent = node
        .getparent()
        .ok_or_else(|| OdooError::internal("remove_element on a node without parent"))?;
    parent.remove(node);
    Ok(())
}

/// Locate a node in a source (parent) architecture.
///
/// Given a complete source (parent) architecture (i.e. the field `arch` in a
/// view), and a 'spec' node (a node in an inheriting view that specifies the
/// location in the source view of what should be changed), return (if it
/// exists) the node in the source view matching the specification.
///
/// * `arch`: a parent architecture to modify
/// * `spec`: a modifying node in an inheriting view
pub fn locate_node<'d>(
    arch: &XmlNode<'d>,
    spec: &XmlNode<'d>,
) -> OdooResult<Option<XmlNode<'d>>> {
    let spec_tag = spec.tag();
    if spec_tag.as_deref() == Some("xpath") {
        let expr = match spec.get("expr") {
            Some(expr) => expr,
            None => {
                return Err(OdooError::validation(
                    "Missing 'expr' attribute in xpath specification",
                ))
            }
        };
        let compiled = match xpath::compile_xpath(expr, &[]) {
            Ok(compiled) => compiled,
            Err(_) => {
                return Err(OdooError::validation(format!(
                    "Invalid Expression while parsing xpath \u{201c}{expr}\u{201d}"
                )))
            }
        };
        let nodes = xpath_nodes_from(compiled, *arch)?;
        return Ok(nodes.into_iter().next());
    } else if spec_tag.as_deref() == Some("field") {
        // Only compare the field name: a field can be only once in a given
        // view at a given level (and for multilevel expressions, we should
        // use xpath inheritance spec anyway).
        for node in arch.iter_tag("field") {
            if node.get("name") == spec.get("name") {
                return Ok(Some(node));
            }
        }
        return Ok(None);
    }

    let spec_attrib = spec.attrib();
    for node in arch.iter_tag(&spec_tag.unwrap_or_default()) {
        if spec_attrib
            .iter()
            .filter(|(attr, _)| attr != "position")
            .all(|(attr, value)| node.get(attr) == Some(value.as_str()))
        {
            return Ok(Some(node));
        }
    }
    Ok(None)
}

/// Evaluate a compiled XPath from `arch`, returning the elements in document
/// order (the `xPath(arch)` call of `locate_node`).
fn xpath_nodes_from<'d>(
    compiled: sxd_xpath::XPath,
    arch: XmlNode<'d>,
) -> OdooResult<Vec<XmlNode<'d>>> {
    let value = xpath::evaluate_compiled(&compiled, arch, &[])?;
    Ok(match value {
        sxd_xpath::Value::Nodeset(nodeset) => nodeset
            .document_order()
            .into_iter()
            .filter_map(|node| node.element())
            .map(XmlNode::Element)
            .collect(),
        _ => Vec::new(),
    })
}

/// Locate the nodes of `arch` matching an XPath expression, with optional
/// `[(prefix, uri)]` namespaces — the `arch.xpath(expr, namespaces=...)`
/// equivalent used by the modules and view layers.
pub fn locate_node_by_xpath<'d>(
    arch: &XmlNode<'d>,
    expr: &str,
    namespaces: &[(String, String)],
) -> OdooResult<Vec<XmlNode<'d>>> {
    xpath::xpath_elements(*arch, expr, namespaces)
}

/// The `extract` utility function of `apply_inheritance_specs`: locate a node
/// given a specification, remove it from the source and return it.
struct Extractor<'a, 'p, 'd> {
    source: &'a RefCell<XmlNode<'d>>,
    pre_locate: &'a RefCell<Option<&'p mut dyn FnMut(&XmlNode<'d>)>>,
}

impl<'a, 'p, 'd> Extractor<'a, 'p, 'd> {
    fn run(&self, spec: &XmlNode<'d>) -> OdooResult<XmlNode<'d>> {
        if !spec.is_empty() {
            return Err(OdooError::internal(format!(
                "Invalid specification for moved nodes: \u{201c}{}\u{201d}",
                tostring_with_tail(spec)?
            )));
        }
        if let Some(pre_locate) = self.pre_locate.borrow_mut().as_deref_mut() {
            pre_locate(spec);
        }
        let to_extract = locate_node(&self.source.borrow(), spec)?;
        match to_extract {
            Some(to_extract) => {
                remove_element(&to_extract)?;
                Ok(to_extract)
            }
            None => Err(OdooError::internal(format!(
                "Element \u{201c}{}\u{201d} cannot be located in parent view",
                tostring_with_tail(spec)?
            ))),
        }
    }
}

/// Apply an inheriting view (a descendant of the base view).
///
/// Apply to a source architecture all the spec nodes (i.e. nodes describing
/// where and what changes to apply to some parent architecture) given by an
/// inheriting view.
///
/// * `source`: a parent architecture to modify
/// * `specs_tree`: a modifying architecture in an inheriting view (the Python
///   accepts a single `Element` or a `list`; pass a one-element slice)
/// * `inherit_branding`: marks node removals with a processing instruction so
///   branding distribution can track them
/// * `pre_locate`: function executed before locating a node. This function
///   receives a spec as argument; required by studio to properly handle
///   `group_ids`.
///
/// Returns the modified source (which may be a *new* node when a root-level
/// `replace` swaps the whole root).
pub fn apply_inheritance_specs<'d>(
    source: &XmlNode<'d>,
    specs_tree: &[XmlNode<'d>],
    inherit_branding: bool,
    pre_locate: Option<&mut dyn FnMut(&XmlNode<'d>)>,
) -> OdooResult<XmlNode<'d>> {
    // Queue of specification nodes (i.e. nodes describing where and what
    // changes to apply to some parent architecture).
    let specs = RefCell::new(specs_tree.iter().copied().collect::<VecDeque<_>>());
    let source = RefCell::new(*source);
    let pre_locate = RefCell::new(pre_locate);
    let extractor = Extractor { source: &source, pre_locate: &pre_locate };
    let extract = |spec: &XmlNode<'d>| extractor.run(spec);

    loop {
        let spec = { specs.borrow_mut().pop_front() };
        let Some(spec) = spec else { break };
        if spec.is_skipped_element_type() {
            continue;
        }
        if spec.tag().as_deref() == Some("data") {
            specs.borrow_mut().extend(spec.element_children());
            continue;
        }
        if let Some(pre_locate) = pre_locate.borrow_mut().as_deref_mut() {
            pre_locate(&spec);
        }
        let node = locate_node(&source.borrow(), &spec)?;
        if let Some(node) = node {
            let pos = spec.get("position").unwrap_or("inside").to_string();
            if pos == "replace" {
                apply_replace(&source, &spec, &node, inherit_branding, &extract)?;
            } else if pos == "attributes" {
                apply_attributes(&spec, &node)?;
            } else if pos == "inside" {
                // add a sentinel element at the end, insert content of spec
                // before the sentinel, then remove the sentinel element
                let sentinel = XmlNode::Element(node.document().create_element("sentinel"));
                node.append(sentinel);
                add_stripped_items_before(&sentinel, &spec, &extract)?;
                remove_element(&sentinel)?;
            } else if pos == "after" {
                // add a sentinel element right after node, insert content of
                // spec before the sentinel, then remove the sentinel element
                let sentinel = XmlNode::Element(node.document().create_element("sentinel"));
                node.addnext(sentinel);
                if let Some(tail) = node.tail() {
                    // for lxml >= 5.1: the tail stays attached to `node`
                    sentinel.set_tail(Some(&tail));
                    node.set_tail(None);
                }
                add_stripped_items_before(&sentinel, &spec, &extract)?;
                remove_element(&sentinel)?;
            } else if pos == "before" {
                add_stripped_items_before(&node, &spec, &extract)?;
            } else {
                return Err(OdooError::internal(format!(
                    "Invalid position attribute: '{pos}'"
                )));
            }
        } else {
            let attrs: String = spec
                .attrib()
                .iter()
                .filter(|(attr, _)| attr != "position")
                .map(|(attr, value)| format!(" {}=\"{}\"", attr, html_escape_attr(value)))
                .collect();
            let tag = format!("<{}{}>", spec.tag().unwrap_or_default(), attrs);
            return Err(OdooError::internal(format!(
                "Element '{tag}' cannot be located in parent view"
            )));
        }
    }

    Ok(source.into_inner())
}

/// The `position="replace"` branch (outer and inner modes).
fn apply_replace<'d>(
    source: &RefCell<XmlNode<'d>>,
    spec: &XmlNode<'d>,
    node: &XmlNode<'d>,
    inherit_branding: bool,
    extract: &dyn Fn(&XmlNode<'d>) -> OdooResult<XmlNode<'d>>,
) -> OdooResult<()> {
    let mode = spec.get("mode").unwrap_or("outer").to_string();
    if mode == "outer" {
        for loc in xpath::xpath_elements(*spec, ".//*[text()='$0']", &[])? {
            loc.set_text(Some(""));
            let copied_node = node.deepcopy_into(spec.document());
            // TODO: Remove 'inherit_branding' logic if possible; currently
            // needed to track node removal for branding distribution. Avoid
            // marking root nodes to prevent sibling branding issues.
            if inherit_branding {
                copied_node.set("data-oe-no-branding", "1");
            }
            loc.append(copied_node);
        }
        if node.getparent().is_none() {
            let mut spec_content: Option<XmlNode<'d>> = None;
            let mut comment: Option<XmlNode<'d>> = None;
            for content in spec.element_children() {
                if !content.is_comment() {
                    spec_content = Some(content);
                    break;
                } else {
                    comment = Some(content);
                }
            }
            let Some(spec_content) = spec_content else {
                // Python: copy.deepcopy(None) then .set() -> AttributeError
                return Err(OdooError::internal(
                    "Element cannot be replaced: the spec has no content",
                ));
            };
            let new_source = spec_content.deepcopy_into(node.document());
            // only keep the t-name of a template root node
            if let Some(t_name) = node.get("t-name") {
                new_source.set("t-name", t_name);
            }
            if let Some(comment) = comment {
                let text = new_source.text();
                new_source.set_text(None);
                comment.set_tail(text.as_deref());
                new_source.insert(0, comment);
            }
            *source.borrow_mut() = new_source;
        } else {
            // Ideally the notion of 'inherit_branding' should not exist in
            // this function. Given the current state of the code, it is
            // however necessary to know where nodes were removed when
            // distributing branding. As a stable fix, this solution was
            // chosen: the location is marked with a "ProcessingInstruction"
            // which will not impact the "Element" structure of the resulting
            // tree. Exception: if we happen to replace a node that already
            // has xpath branding (root level nodes), do not mark the location
            // of the removal as it will mess up the branding of siblings
            // elements coming from other views, after the branding is
            // distributed (and those processing instructions removed).
            if inherit_branding && node.get("data-oe-xpath").is_none() {
                let tag = node.tag().unwrap_or_default();
                let pi = node.document().create_processing_instruction(
                    "apply-inheritance-specs-node-removal",
                    Some(&tag),
                );
                node.addprevious(XmlNode::ProcessingInstruction(pi));
            }

            for child in spec.element_children() {
                let mut child = child;
                if child.get("position") == Some("move") {
                    child = extract(&child)?;
                }
                node.addprevious(child);
            }
            let parent = node.getparent().expect("checked above");
            parent.remove(node);
        }
    } else if mode == "inner" {
        // use a sentinel to keep the existing children nodes, so that one can
        // move existing children nodes inside the new content of the node
        // (with position="move")
        let sentinel = XmlNode::Element(node.document().create_element("sentinel"));
        if let Some(first_child) = node.element_children().into_iter().next() {
            first_child.addprevious(sentinel);
        } else {
            node.append(sentinel);
        }
        // fill the node with the spec *before* the sentinel
        // remove node.text before that operation, otherwise it will
        // be merged with the new content's text
        node.set_text(None);
        let spec_copy = spec.deepcopy_into(node.document());
        add_stripped_items_before(&sentinel, &spec_copy, extract)?;
        // now remove the old content and the sentinel
        for child in node.element_children().into_iter().rev() {
            node.remove(&child);
            if child == sentinel {
                break;
            }
        }
    } else {
        return Err(OdooError::internal(format!(
            "Invalid mode attribute: \u{201c}{mode}\u{201d}"
        )));
    }
    Ok(())
}

/// The `position="attributes"` branch.
fn apply_attributes<'d>(spec: &XmlNode<'d>, node: &XmlNode<'d>) -> OdooResult<()> {
    for child in spec.iterfind_any_namespace("attribute") {
        // The element should only have attributes:
        // - name (mandatory),
        // - add, remove, separator
        // - any attribute that starts with data-oe-*
        let unknown: Vec<String> = child
            .attrib()
            .into_iter()
            .map(|(key, _)| key)
            .filter(|key| {
                !matches!(key.as_str(), "name" | "add" | "remove" | "separator")
                    && !key.starts_with("data-oe-")
            })
            .collect();
        if !unknown.is_empty() {
            let unknown = unknown
                .iter()
                .map(|key| format!("'{key}'"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(OdooError::internal(format!(
                "Invalid attributes {unknown} in element <attribute>"
            )));
        }

        let attribute = child
            .get("name")
            .ok_or_else(|| OdooError::internal("<attribute> without name"))?
            .to_string();

        let add = child.get("add").unwrap_or("").to_string();
        let remove = child.get("remove").unwrap_or("").to_string();
        let value: Option<String> = if (!add.is_empty()) || (!remove.is_empty()) {
            if child.text().map(|t| !t.is_empty()).unwrap_or(false) {
                return Err(OdooError::internal(format!(
                    "Element <attribute> with 'add' or 'remove' cannot contain text '{}'",
                    child.text().unwrap_or_default()
                )));
            }
            let mut value_str = node.get(&attribute).unwrap_or("").to_string();
            let separator = child.get("separator");

            if PYTHON_ATTRIBUTES.contains(attribute.as_str())
                || attribute.starts_with("decoration-")
            {
                // attribute containing a python expression
                let separator = separator.unwrap_or("").trim().to_string();
                if separator != "and" && separator != "or" {
                    return Err(OdooError::internal(format!(
                        "Invalid separator '{separator}' for python expression '{attribute}'; \
                         valid values are 'and' and 'or'"
                    )));
                }
                if !remove.is_empty() {
                    // the Python interpolates `remove` raw in the pattern
                    let whole_pattern =
                        Regex::new(&format!("^\\(*{}\\)*$", remove)).map_err(|e| {
                            OdooError::internal(format!("Invalid remove pattern: {e}"))
                        })?;
                    if whole_pattern.is_match(&value_str) {
                        value_str = String::new();
                    } else {
                        let patterns = [
                            format!("({remove}) {separator} "),
                            format!(" {separator} ({remove})"),
                            format!("{remove} {separator} "),
                            format!(" {separator} {remove}"),
                        ];
                        for pattern in patterns {
                            if let Some(index) = value_str.find(&pattern) {
                                value_str = format!(
                                    "{}{}",
                                    &value_str[..index],
                                    &value_str[index + pattern.len()..]
                                );
                                break;
                            }
                        }
                    }
                }
                if !add.is_empty() {
                    value_str = if value_str.is_empty() {
                        add.clone()
                    } else {
                        format!("({value_str}) {separator} ({add})")
                    };
                }
            } else {
                let joiner: String;
                let splitter: Splitter;
                match separator {
                    None => {
                        joiner = ",".to_string();
                        splitter = Splitter::Char(",");
                    }
                    Some(" ") => {
                        // squash spaces (Python: separator = None -> split(None))
                        joiner = " ".to_string();
                        splitter = Splitter::Whitespace;
                    }
                    Some("") => {
                        // Python str.split('') raises ValueError
                        return Err(OdooError::internal(
                            "empty separator in element <attribute>",
                        ));
                    }
                    Some(sep) => {
                        joiner = sep.to_string();
                        splitter = Splitter::Char(sep);
                    }
                }
                let values: Vec<&str> = match splitter {
                    Splitter::Char(sep) => value_str.split(sep).map(str::trim).collect(),
                    Splitter::Whitespace => value_str.split_whitespace().map(str::trim).collect(),
                };
                let to_add: Vec<&str> = match splitter {
                    Splitter::Char(sep) => {
                        add.split(sep).map(str::trim).filter(|s| !s.is_empty()).collect()
                    }
                    Splitter::Whitespace => add.split_whitespace().map(str::trim).collect(),
                };
                let to_remove: HashSet<&str> = match splitter {
                    Splitter::Char(sep) => remove.split(sep).map(str::trim).collect(),
                    Splitter::Whitespace => remove.split_whitespace().map(str::trim).collect(),
                };
                value_str = values
                    .into_iter()
                    .filter(|v| !v.is_empty() && !to_remove.contains(v))
                    .chain(to_add)
                    .collect::<Vec<_>>()
                    .join(&joiner);
            }
            Some(value_str)
        } else {
            Some(child.text().unwrap_or_default())
        };

        if value.as_deref().map(|v| !v.is_empty()).unwrap_or(false) {
            node.set(&attribute, value.as_deref().unwrap_or_default());
        } else if node.get(&attribute).is_some() {
            node.remove_attribute(&attribute);
        }
    }
    Ok(())
}

/// How `<attribute>` values are split ([`Splitter::Whitespace`] reproduces
/// Python's `str.split(None)` semantics for the space-squashing separator).
#[derive(Copy, Clone)]
enum Splitter<'a> {
    Char(&'a str),
    Whitespace,
}

/// The `html_escape(spec.get(attr))` of the error message. The Python calls
/// `misc.html_escape` (unit tools-a); this uses the `html-escape` crate
/// directly (already a dependency), so `"` comes out as `&quot;` instead of
/// markupsafe's `&#34;` — same semantics.
fn html_escape_attr(value: &str) -> String {
    html_escape::encode_quoted_attribute(value).into_owned()
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml_utils::serialize::tostring;
    use crate::xml_utils::tree::XmlTree;

    #[test]
    fn locate_node_by_xpath_expr() {
        let source_tree = XmlTree::parse_str(
            "<form><group><field name='a'/><field name='b'/></group></form>",
        )
        .unwrap();
        let specs_tree =
            XmlTree::parse_str("<xpath expr=\"//field[@name='b']\" position='inside'/>").unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        let node = locate_node(&source, &specs).unwrap().unwrap();
        assert_eq!(node.get("name"), Some("b"));
    }

    #[test]
    fn locate_node_missing_expr() {
        let source_tree = XmlTree::parse_str("<form/>").unwrap();
        let specs_tree = XmlTree::parse_str("<xpath position='inside'/>").unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        let err = locate_node(&source, &specs).unwrap_err();
        assert!(err.is_user_error());
    }

    #[test]
    fn locate_node_invalid_expression() {
        let source_tree = XmlTree::parse_str("<form/>").unwrap();
        let specs_tree = XmlTree::parse_str("<xpath expr='//[' position='inside'/>").unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        let err = locate_node(&source, &specs).unwrap_err();
        assert!(err.is_user_error(), "expected ValidationError, got {err:?}");
    }

    #[test]
    fn locate_node_by_field_name() {
        let source_tree =
            XmlTree::parse_str("<form><field name='a'/><group><field name='b'/></group></form>")
                .unwrap();
        let specs_tree = XmlTree::parse_str("<field name='b' position='inside'/>").unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        let node = locate_node(&source, &specs).unwrap().unwrap();
        assert_eq!(node.get("name"), Some("b"));
    }

    #[test]
    fn locate_node_by_tag_and_attributes() {
        let source_tree =
            XmlTree::parse_str("<form><div class='x' id='1'/><div class='x' id='2'/></form>")
                .unwrap();
        let specs_tree = XmlTree::parse_str("<div class='x' id='2' position='replace'/>").unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        let node = locate_node(&source, &specs).unwrap().unwrap();
        assert_eq!(node.get("id"), Some("2"));
    }

    #[test]
    fn position_inside() {
        let source_tree = XmlTree::parse_str("<form><field name='a'/></form>").unwrap();
        let specs_tree =
            XmlTree::parse_str("<field name='a' position='inside'><label for='a'/></field>")
                .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&source_tree.root_element().unwrap()).unwrap();
        assert_eq!(out, "<form><field name=\"a\"><label for=\"a\"/></field></form>");
    }

    #[test]
    fn position_before_and_after_with_data_wrapper() {
        let source_tree = XmlTree::parse_str("<form><field name='a'/></form>").unwrap();
        let specs_tree = XmlTree::parse_str(
            "<data><field name='a' position='before'><p>before</p></field>\
             <field name='a' position='after'><p>after</p></field></data>",
        )
        .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&source_tree.root_element().unwrap()).unwrap();
        assert_eq!(out, "<form><p>before</p><field name=\"a\"/><p>after</p></form>");
    }

    #[test]
    fn position_replace() {
        let source_tree =
            XmlTree::parse_str("<form><field name='a'/><field name='b'/></form>").unwrap();
        let specs_tree =
            XmlTree::parse_str("<field name='a' position='replace'><div>new</div></field>")
                .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&source_tree.root_element().unwrap()).unwrap();
        assert_eq!(out, "<form><div>new</div><field name=\"b\"/></form>");
    }

    #[test]
    fn position_replace_with_dollar_zero() {
        // <div>$0</div> placeholders receive a copy of the located node
        let source_tree = XmlTree::parse_str("<form><field name='a'/></form>").unwrap();
        let specs_tree =
            XmlTree::parse_str("<field name='a' position='replace'><div>$0</div></field>")
                .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&source_tree.root_element().unwrap()).unwrap();
        assert_eq!(out, "<form><div><field name=\"a\"/></div></form>");
    }

    #[test]
    fn position_replace_inner() {
        // like Odoo's test_replace_inner, mode="inner" is used on field specs
        // (the field branch of locate_node only compares the name)
        let source_tree =
            XmlTree::parse_str("<form><field name='target'><span>old</span></field></form>")
                .unwrap();
        let specs_tree = XmlTree::parse_str(
            "<field name='target' position='replace' mode='inner'><span>new</span></field>",
        )
        .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&source_tree.root_element().unwrap()).unwrap();
        assert_eq!(out, "<form><field name=\"target\"><span>new</span></field></form>");
    }

    #[test]
    fn position_replace_inner_literal_dollar_zero() {
        // unlike outer replace, mode=inner does not expand $0
        let source_tree =
            XmlTree::parse_str("<form><field name='target'><span id='keep'/></field></form>")
                .unwrap();
        let specs_tree = XmlTree::parse_str(
            "<field name='target' position='replace' mode='inner'><wrap>$0</wrap></field>",
        )
        .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&source_tree.root_element().unwrap()).unwrap();
        assert_eq!(out, "<form><field name=\"target\"><wrap>$0</wrap></field></form>");
    }

    #[test]
    fn position_attributes_simple() {
        let source_tree = XmlTree::parse_str("<form><div class='a b'/></form>").unwrap();
        let specs_tree = XmlTree::parse_str(
            "<div class='a b' position='attributes'><attribute name='class'>c</attribute></div>",
        )
        .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&source_tree.root_element().unwrap()).unwrap();
        assert_eq!(out, "<form><div class=\"c\"/></form>");
    }

    #[test]
    fn position_attributes_add_remove() {
        let source_tree = XmlTree::parse_str("<form><div groups='a,b,c' class='x'/></form>")
            .unwrap();
        let specs_tree = XmlTree::parse_str(
            "<div groups='a,b,c' position='attributes'>\
             <attribute name='groups' add='d' remove='a,b'/>\
             <attribute name='class' remove='x'/>\
             </div>",
        )
        .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&source_tree.root_element().unwrap()).unwrap();
        assert_eq!(out, "<form><div groups=\"c,d\"/></form>");
    }

    #[test]
    fn position_attributes_python_expression() {
        let source_tree = XmlTree::parse_str("<form><div invisible=\"a or b\"/></form>").unwrap();
        let specs_tree = XmlTree::parse_str(
            "<div invisible=\"a or b\" position='attributes'>\
             <attribute name='invisible' add='c' separator='or'/>\
             </div>",
        )
        .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&source_tree.root_element().unwrap()).unwrap();
        assert_eq!(out, "<form><div invisible=\"(a or b) or (c)\"/></form>");
    }

    #[test]
    fn position_move() {
        let source_tree =
            XmlTree::parse_str("<form><field name='a'/><field name='b'/></form>").unwrap();
        let specs_tree = XmlTree::parse_str(
            "<data><field name='a' position='before'><field name='b' position='move'/></field></data>",
        )
        .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&source_tree.root_element().unwrap()).unwrap();
        assert_eq!(out, "<form><field name=\"b\"/><field name=\"a\"/></form>");
    }

    #[test]
    fn unknown_element_error() {
        let source_tree = XmlTree::parse_str("<form><field name='a'/></form>").unwrap();
        let specs_tree = XmlTree::parse_str("<field name='zzz' position='inside'/>").unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        let err = apply_inheritance_specs(&source, &[specs], false, None).unwrap_err();
        let message = format!("{err}");
        assert!(message.contains("cannot be located in parent view"), "got {message}");
    }

    #[test]
    fn invalid_position_error() {
        let source_tree = XmlTree::parse_str("<form><field name='a'/></form>").unwrap();
        let specs_tree = XmlTree::parse_str("<field name='a' position='nowhere'/>").unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        let err = apply_inheritance_specs(&source, &[specs], false, None).unwrap_err();
        assert!(format!("{err}").contains("Invalid position attribute"));
    }

    #[test]
    fn root_replace_swaps_source() {
        // replacing the root node: the spec's first content child becomes the
        // new source, keeping the template's t-name
        let source_tree = XmlTree::parse_str("<template t-name='xx'><div/></template>").unwrap();
        let specs_tree =
            XmlTree::parse_str("<template position='replace'><main><div/></main></template>")
                .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        let new_source = apply_inheritance_specs(&source, &[specs], false, None).unwrap();
        let out = tostring(&new_source).unwrap();
        assert_eq!(out, "<main t-name=\"xx\"><div/></main>");
    }

    #[test]
    fn inherit_branding_marks_removal() {
        let source_tree = XmlTree::parse_str("<form><field name='a'/></form>").unwrap();
        let specs_tree =
            XmlTree::parse_str("<field name='a' position='replace'><span/></field>").unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        apply_inheritance_specs(&source, &[specs], true, None).unwrap();
        let children = source.element_children();
        // field removed, PI marker + span inserted
        let tags: Vec<String> = children
            .iter()
            .map(|n| match n {
                XmlNode::ProcessingInstruction(_) => "PI".to_string(),
                other => other.tag().unwrap_or_default(),
            })
            .collect();
        assert_eq!(tags, vec!["PI", "span"]);
    }

    #[test]
    fn pre_locate_is_called() {
        let source_tree = XmlTree::parse_str("<form><field name='a'/></form>").unwrap();
        let specs_tree = XmlTree::parse_str("<field name='a' position='inside'/>").unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        let seen = std::rc::Rc::new(RefCell::new(0));
        let seen2 = seen.clone();
        let mut pre_locate = move |_spec: &XmlNode| {
            *seen2.borrow_mut() += 1;
        };
        apply_inheritance_specs(&source, &[specs], false, Some(&mut pre_locate)).unwrap();
        assert_eq!(*seen.borrow(), 1);
    }

    #[test]
    fn add_text_before_and_remove_element_keep_tail() {
        let tree = XmlTree::parse_str("<a><b/>tail<c/></a>").unwrap();
        let root = tree.root_element().unwrap();
        let b = root.element_children()[0];
        remove_element(&b).unwrap();
        let out = tostring(&root).unwrap();
        assert_eq!(out, "<a>tail<c/></a>");
    }

    #[test]
    fn rstrip_regexp_behaviour() {
        assert_eq!(rstrip_search("abc\n  "), Some("\n  ".to_string()));
        assert_eq!(rstrip_search("abc\n\n"), Some("\n".to_string()));
        assert_eq!(rstrip_search("abc x "), None);
        assert_eq!(rstrip_search(""), None);
    }

    #[test]
    fn move_with_children_is_invalid() {
        let source_tree = XmlTree::parse_str("<form><field name='a'/></form>").unwrap();
        let specs_tree = XmlTree::parse_str(
            "<data><field name='a' position='before'><field name='a' position='move'>\
             <child/></field></field></data>",
        )
        .unwrap();
        let source = source_tree.root_element().unwrap();
        let specs = specs_tree.root_element().unwrap();
        let err = apply_inheritance_specs(&source, &[specs], false, None).unwrap_err();
        assert!(format!("{err}").contains("Invalid specification for moved nodes"));
    }
}
