//! XML tree types shared by the whole repository — the Rust stand-in for the
//! `lxml.etree` trees that the Python code mutates everywhere.
//!
//! Python's lxml has one mutable `Element` type carrying `text` (before the
//! first child) and `tail` (after the element). The `sxd-document` crate stores
//! `Text` as regular child nodes and has no `tail` concept, so [`XmlNode`]
//! emulates the lxml model on top of it:
//!
//! - `text` is the concatenation of the leading `Text` children;
//! - `tail` is the concatenation of the `Text` children that follow the node,
//!   up to the next element/comment/processing-instruction.
//!
//! Layout, mirroring the lxml API used by Odoo:
//!
//! | lxml                               | here                                       |
//! |------------------------------------|--------------------------------------------|
//! | `etree.fromstring(bytes/str)`      | [`XmlTree::parse_bytes`] / `parse_str`     |
//! | `tree.getroot()`                   | [`XmlTree::root_element`]                  |
//! | `etree.tostring(node)`             | [`super::serialize::tostring`]             |
//! | `node.tag`                         | [`XmlNode::tag`] / `is_comment()` / ...    |
//! | `node.get(attrib)` / `node.attrib` | [`XmlNode::get`] / [`XmlNode::attrib`]     |
//! | `node.text` / `node.tail`          | [`XmlNode::text`] / [`XmlNode::tail`]      |
//! | `node.append/addprevious/addnext`  | same names (they *move* nodes, like lxml)  |
//! | `copy.deepcopy(node)`              | [`XmlNode::deepcopy_into`]                 |
//!
//! [`XmlTree`] owns the `sxd-document::Package` (the arena); [`XmlNode<'d>`]
//! handles borrow it, so a node can only be used while its tree is alive —
//! exactly like holding an lxml element next to its tree. All mutating methods
//! take `&self`: `sxd-document` uses interior mutability, like lxml.
//!
//! Cross-tree moves (`addprevious` of a spec node into the source view) are
//! allowed when both trees are alive in the same scope, which is what
//! `template_inheritance` and the data-file loader need. When Python code uses
//! `copy.deepcopy` to copy spec nodes into the source tree, use
//! [`XmlNode::deepcopy_into`], which rebuilds the nodes in the destination
//! package.
//!
//! XPath 1.0 evaluation (plus lxml's `hasclass(...)` extension) lives in
//! [`super::xpath`]; serialization lives in [`super::serialize`].

use odoo::prelude::*;

use sxd_document::dom;
use sxd_document::parser;
use sxd_document::Package;

// ---------------------------------------------------------------------------
// Node handle
// ---------------------------------------------------------------------------

/// A node of an XML tree — the equivalent of an lxml `etree._Element` handle.
///
/// Text nodes exist in `sxd-document` but lxml does not expose them as nodes;
/// they are kept in the enum so the tree surgery code can move them around
/// (they are only reachable through [`XmlNode::text`] / [`XmlNode::tail`]).
#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub enum XmlNode<'d> {
    Element(dom::Element<'d>),
    Text(dom::Text<'d>),
    Comment(dom::Comment<'d>),
    ProcessingInstruction(dom::ProcessingInstruction<'d>),
}

impl<'d> XmlNode<'d> {
    /// The document this node belongs to; used to create sibling/child nodes
    /// in the same package (`node.document().create_element(...)`).
    pub fn document(&self) -> dom::Document<'d> {
        match *self {
            XmlNode::Element(e) => e.document(),
            XmlNode::Text(t) => t.document(),
            XmlNode::Comment(c) => c.document(),
            XmlNode::ProcessingInstruction(pi) => pi.document(),
        }
    }

    /// The wrapped sxd element, when this is an element.
    pub fn as_element(&self) -> Option<dom::Element<'d>> {
        match *self {
            XmlNode::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn as_comment(&self) -> Option<dom::Comment<'d>> {
        match *self {
            XmlNode::Comment(c) => Some(c),
            _ => None,
        }
    }

    pub fn as_processing_instruction(&self) -> Option<dom::ProcessingInstruction<'d>> {
        match *self {
            XmlNode::ProcessingInstruction(pi) => Some(pi),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<dom::Text<'d>> {
        match *self {
            XmlNode::Text(t) => Some(t),
            _ => None,
        }
    }

    pub fn is_element(&self) -> bool {
        self.as_element().is_some()
    }

    /// `node.tag is etree.Comment`.
    pub fn is_comment(&self) -> bool {
        self.as_comment().is_some()
    }

    /// `isinstance(node, etree.ProcessingInstruction)`.
    pub fn is_processing_instruction(&self) -> bool {
        self.as_processing_instruction().is_some()
    }

    /// `isinstance(node, misc.SKIPPED_ELEMENT_TYPES)`: comments and
    /// processing instructions, which view inheritance skips.
    pub fn is_skipped_element_type(&self) -> bool {
        self.is_comment() || self.is_processing_instruction()
    }

    /// The qualified name as lxml's `node.tag` renders it: `prefix:local` for
    /// a namespaced element (prefix resolved from the in-scope declarations),
    /// `local` otherwise. `None` for comments (lxml compares
    /// `node.tag is etree.Comment`, which is [`XmlNode::is_comment`] here);
    /// the PI target for processing instructions (like lxml).
    pub fn tag(&self) -> Option<String> {
        match *self {
            XmlNode::Element(e) => Some(element_tag(&e)),
            XmlNode::Comment(_) => None,
            XmlNode::ProcessingInstruction(pi) => Some(pi.target().to_string()),
            XmlNode::Text(_) => None,
        }
    }

    /// The local name of an element (`etree.QName(node).localname`).
    /// Empty string for non-elements.
    pub fn local_name(&self) -> &str {
        match *self {
            XmlNode::Element(e) => e.name().local_part(),
            _ => "",
        }
    }

    /// The children lxml iterates over: elements, comments and PIs. Text is
    /// not part of the lxml child model (`len(node)`, `node[i]`, iteration).
    pub fn element_children(&self) -> Vec<XmlNode<'d>> {
        match self.as_element() {
            Some(e) => e
                .children()
                .into_iter()
                .filter_map(XmlNode::from_child)
                .filter(|n| !n.is_text())
                .collect(),
            None => Vec::new(),
        }
    }

    /// All children in storage order, text nodes included. Used by the
    /// text/tail emulation and the serializer, not by lxml-style code.
    pub fn raw_children(&self) -> Vec<XmlNode<'d>> {
        match self.as_element() {
            Some(e) => e.children().into_iter().filter_map(XmlNode::from_child).collect(),
            None => Vec::new(),
        }
    }

    /// `len(node)`: number of lxml children (no text).
    pub fn len(&self) -> usize {
        self.element_children().len()
    }

    /// `len(node) == 0`.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `node.getparent()`: the parent element, or `None` for the root element
    /// and for document-level nodes (comments/PIs outside the root), like
    /// lxml.
    pub fn getparent(&self) -> Option<XmlNode<'d>> {
        let element_parent = match *self {
            XmlNode::Element(e) => e.parent().and_then(|p| p.element()),
            XmlNode::Text(t) => t.parent(),
            XmlNode::Comment(c) => c.parent().and_then(|p| p.element()),
            XmlNode::ProcessingInstruction(pi) => pi.parent().and_then(|p| p.element()),
        };
        element_parent.map(XmlNode::Element)
    }

    /// `node.getprevious()`: nearest preceding element/comment/PI sibling.
    pub fn getprevious(&self) -> Option<XmlNode<'d>> {
        self.preceding_siblings().into_iter().next()
    }

    /// `node.getnext()`: nearest following element/comment/PI sibling.
    pub fn getnext(&self) -> Option<XmlNode<'d>> {
        self.following_siblings().into_iter().next()
    }

    /// `node.itersiblings(preceding=True)`: all preceding lxml siblings,
    /// nearest first.
    pub fn preceding_siblings(&self) -> Vec<XmlNode<'d>> {
        let mut sibs: Vec<XmlNode<'d>> = match *self {
            XmlNode::Element(e) => e.preceding_siblings(),
            XmlNode::Text(t) => t.preceding_siblings(),
            XmlNode::Comment(c) => c.preceding_siblings(),
            XmlNode::ProcessingInstruction(pi) => pi.preceding_siblings(),
        }
        .into_iter()
        .filter_map(XmlNode::from_child)
        .filter(|n| !n.is_text())
        .collect();
        sibs.reverse();
        sibs
    }

    /// `node.itersiblings()`: all following lxml siblings.
    pub fn following_siblings(&self) -> Vec<XmlNode<'d>> {
        match *self {
            XmlNode::Element(e) => e.following_siblings(),
            XmlNode::Text(t) => t.following_siblings(),
            XmlNode::Comment(c) => c.following_siblings(),
            XmlNode::ProcessingInstruction(pi) => pi.following_siblings(),
        }
        .into_iter()
        .filter_map(XmlNode::from_child)
        .filter(|n| !n.is_text())
        .collect()
    }

    fn is_text(&self) -> bool {
        matches!(self, XmlNode::Text(_))
    }

    /// The text siblings following this node, as node handles (text included).
    fn siblings_after_raw(&self) -> Vec<XmlNode<'d>> {
        match *self {
            XmlNode::Element(e) => e.following_siblings(),
            XmlNode::Text(t) => t.following_siblings(),
            XmlNode::Comment(c) => c.following_siblings(),
            XmlNode::ProcessingInstruction(pi) => pi.following_siblings(),
        }
        .into_iter()
        .filter_map(XmlNode::from_child)
        .collect()
    }

    // -- attributes ---------------------------------------------------------

    /// `node.get(name)`. `name` is a plain name or lxml's Clark notation
    /// `{namespace-uri}local`.
    pub fn get(&self, name: &str) -> Option<&'d str> {
        let (uri, local) = split_clark_name(name);
        self.as_element()?.attribute_value(qname(uri, &local))
    }

    /// `node.set(name, value)`: creates or replaces the attribute.
    pub fn set(&self, name: &str, value: &str) {
        if let Some(e) = self.as_element() {
            let (uri, local) = split_clark_name(name);
            e.remove_attribute(qname(uri, &local));
            e.set_attribute_value(qname(uri, &local), value);
        }
    }

    /// `node.attrib`: the attributes as `(name, value)` pairs, names in Clark
    /// notation when namespaced, in tree order.
    pub fn attrib(&self) -> Vec<(String, String)> {
        match self.as_element() {
            Some(e) => e
                .attributes()
                .into_iter()
                .map(|a| (qualified_name_string(a.name()), a.value().to_string()))
                .collect(),
            None => Vec::new(),
        }
    }

    /// `node.attrib.pop(name, None)`: remove the attribute when present.
    pub fn remove_attribute(&self, name: &str) {
        if let Some(e) = self.as_element() {
            let (uri, local) = split_clark_name(name);
            e.remove_attribute(qname(uri, &local));
        }
    }

    // -- text / tail --------------------------------------------------------

    /// `node.text`: the text before the first child, or `None` when the node
    /// has no text. (`Some("")` means an explicit empty text, which
    /// serializes as `<a></a>` instead of `<a/>`.)
    pub fn text(&self) -> Option<String> {
        let e = self.as_element()?;
        let mut result: Option<String> = None;
        for child in e.children() {
            match child {
                dom::ChildOfElement::Text(t) => {
                    result.get_or_insert_with(String::new).push_str(t.text());
                }
                _ => break,
            }
        }
        result
    }

    /// `node.text = value`. `None` removes the text.
    pub fn set_text(&self, value: Option<&str>) {
        let Some(e) = self.as_element() else { return };
        let children = e.children();
        let leading_text = children
            .iter()
            .take_while(|c| matches!(c, dom::ChildOfElement::Text(_)))
            .count();
        let mut new_children: Vec<dom::ChildOfElement<'d>> = Vec::new();
        if let Some(text) = value {
            new_children.push(dom::ChildOfElement::Text(e.document().create_text(text)));
        }
        new_children.extend_from_slice(&children[leading_text..]);
        e.replace_children(new_children);
    }

    /// `node.tail`: the text immediately after this node (before the next
    /// element/comment/PI), or `None`.
    pub fn tail(&self) -> Option<String> {
        let mut result: Option<String> = None;
        for sib in self.siblings_after_raw() {
            match sib {
                XmlNode::Text(t) => {
                    result.get_or_insert_with(String::new).push_str(t.text());
                }
                _ => break,
            }
        }
        result
    }

    /// `node.tail = value`. `None` removes the tail.
    pub fn set_tail(&self, value: Option<&str>) {
        // Tails only exist under an element parent (document-level nodes have
        // no text siblings in sxd-document).
        let Some(parent) = self.getparent() else { return };
        let Some(element) = parent.as_element() else { return };
        let siblings = element.children();
        let Some(position) = siblings.iter().position(|c| node_matches(c, self)) else {
            return;
        };
        let mut tail_len = 0;
        for child in &siblings[position + 1..] {
            if matches!(child, dom::ChildOfElement::Text(_)) {
                tail_len += 1;
            } else {
                break;
            }
        }
        let mut new_children: Vec<dom::ChildOfElement<'d>> = Vec::new();
        new_children.extend_from_slice(&siblings[..position + 1]);
        if let Some(text) = value {
            new_children.push(dom::ChildOfElement::Text(
                element.document().create_text(text),
            ));
        }
        new_children.extend_from_slice(&siblings[position + 1 + tail_len..]);
        element.replace_children(new_children);
    }

    // -- tree surgery -------------------------------------------------------

    /// `node.append(child)`: move `child` (and its tail) at the end of `node`.
    /// Like lxml, `child` is detached from its current parent first, and may
    /// come from another tree.
    pub fn append(&self, child: XmlNode<'d>) {
        let Some(e) = self.as_element() else { return };
        for node in detach_with_tail(child) {
            e.append_child(to_child_of_element(node));
        }
    }

    /// `parent.insert(index, child)`: move `child` at `index` among the lxml
    /// children (text nodes do not count, like lxml).
    pub fn insert(&self, index: usize, child: XmlNode<'d>) {
        let Some(e) = self.as_element() else { return };
        let taken = detach_with_tail(child);
        let mut new_children: Vec<dom::ChildOfElement<'d>> = Vec::new();
        let mut lxml_index = 0usize;
        let mut inserted = false;
        for c in e.children() {
            if lxml_index == index && !inserted {
                for node in &taken {
                    new_children.push(to_child_of_element(*node));
                }
                inserted = true;
            }
            if !matches!(c, dom::ChildOfElement::Text(_)) {
                lxml_index += 1;
            }
            new_children.push(c);
        }
        if !inserted {
            for node in &taken {
                new_children.push(to_child_of_element(*node));
            }
        }
        e.replace_children(new_children);
    }

    /// `node.addprevious(other)`: move `other` (and its tail) right before
    /// `node`. `node` must have an element parent.
    pub fn addprevious(&self, other: XmlNode<'d>) {
        self.insert_sibling(other, false);
    }

    /// `node.addnext(other)`: move `other` (and its tail) right after `node`,
    /// after `node`'s tail text (the tail stays attached to `node`, like
    /// lxml).
    pub fn addnext(&self, other: XmlNode<'d>) {
        self.insert_sibling(other, true);
    }

    fn insert_sibling(&self, other: XmlNode<'d>, after: bool) {
        let Some(parent) = self.getparent() else { return };
        let Some(element) = parent.as_element() else { return };
        let taken = detach_with_tail(other);
        let siblings = element.children();
        let position = siblings
            .iter()
            .position(|c| node_matches(c, self))
            .unwrap_or_else(|| panic!("sibling node not found in its parent"));
        let insert_at = if after {
            // skip the tail text of `self`: the new sibling goes after it
            let mut tail_len = 0;
            for child in &siblings[position + 1..] {
                if matches!(child, dom::ChildOfElement::Text(_)) {
                    tail_len += 1;
                } else {
                    break;
                }
            }
            position + 1 + tail_len
        } else {
            position
        };
        let mut new_children: Vec<dom::ChildOfElement<'d>> = Vec::new();
        new_children.extend_from_slice(&siblings[..insert_at]);
        for node in &taken {
            new_children.push(to_child_of_element(*node));
        }
        new_children.extend_from_slice(&siblings[insert_at..]);
        element.replace_children(new_children);
    }

    /// `parent.remove(child)`: detach `child` and its tail from the tree,
    /// like lxml (`remove()` takes the tail away with the node).
    pub fn remove(&self, child: &XmlNode<'d>) {
        detach_with_tail(*child);
    }

    /// `tree.getroot()`: the root element of the document this node belongs
    /// to. `None` when the document has no element.
    pub fn getroot(&self) -> Option<XmlNode<'d>> {
        self.document()
            .root()
            .children()
            .into_iter()
            .find_map(|c| match c {
                dom::ChildOfRoot::Element(e) => Some(XmlNode::Element(e)),
                _ => None,
            })
    }

    /// Detach this node from its parent, keeping the tail attached to it (the
    /// tail belongs to the node in lxml). The caller re-inserts the node.
    pub fn detach(&self) {
        detach_with_tail(*self);
    }

    // -- iteration ----------------------------------------------------------

    /// `node.iter(tag)`: `node` itself (when matching) then all descendants,
    /// document order, lxml children only (no text). `tag=None` matches
    /// everything.
    pub fn iter(&self, tag: Option<&str>) -> Vec<XmlNode<'d>> {
        let mut result = Vec::new();
        collect_iter(*self, tag, &mut result);
        result
    }

    /// `node.iter(tag)` for elements only (`arch.iter('field')`).
    pub fn iter_tag(&self, tag: &str) -> Vec<XmlNode<'d>> {
        self.iter(Some(tag))
    }

    /// `node.iterfind('.//{*}local')`: all descendants with that local name,
    /// whatever their namespace (not including `node` itself).
    pub fn iterfind_any_namespace(&self, local_name: &str) -> Vec<XmlNode<'d>> {
        let mut result = Vec::new();
        self.walk_descendants(&mut |n| {
            if n.local_name() == local_name {
                result.push(*n);
            }
        });
        result
    }

    /// All element descendants (not self), document order.
    pub fn descendants(&self) -> Vec<XmlNode<'d>> {
        let mut result = Vec::new();
        self.walk_descendants(&mut |n| result.push(*n));
        result
    }

    /// Apply `f` to every element descendant (document order).
    fn walk_descendants(&self, f: &mut dyn FnMut(&XmlNode<'d>)) {
        for child in self.element_children() {
            f(&child);
            child.walk_descendants(f);
        }
    }

    /// `node.index(child)`: position of `child` among the lxml children.
    pub fn index(&self, child: &XmlNode<'d>) -> Option<usize> {
        self.element_children().iter().position(|c| c == child)
    }

    // -- copy ---------------------------------------------------------------

    /// `copy.deepcopy(node)` into another document: rebuild this node (and
    /// everything under it, text included) with freshly created nodes of
    /// `dest_document`, and return the copy, detached. The tail is not copied
    /// (call sites here only use the copy's text/children); set it explicitly
    /// with `set_tail` if needed.
    pub fn deepcopy_into(&self, dest_document: dom::Document<'d>) -> XmlNode<'d> {
        deepcopy_node(*self, dest_document)
    }

    /// `copy.deepcopy(node)` inside the node's own document.
    pub fn deepcopy(&self) -> XmlNode<'d> {
        deepcopy_node(*self, self.document())
    }
}

impl<'d> std::fmt::Debug for XmlNode<'d> {
    /// lxml-ish debug shape.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            XmlNode::Element(e) => write!(f, "<Element {}>", element_tag(&e)),
            XmlNode::Text(t) => write!(f, "<Text {:?}>", t.text()),
            XmlNode::Comment(c) => write!(f, "<Comment {:?}>", c.text()),
            XmlNode::ProcessingInstruction(pi) => write!(f, "<PI {}>", pi.target()),
        }
    }
}

// ---------------------------------------------------------------------------
// helpers on the raw types
// ---------------------------------------------------------------------------

impl<'d> XmlNode<'d> {
    fn from_child(child: dom::ChildOfElement<'d>) -> Option<XmlNode<'d>> {
        Some(match child {
            dom::ChildOfElement::Element(e) => XmlNode::Element(e),
            dom::ChildOfElement::Text(t) => XmlNode::Text(t),
            dom::ChildOfElement::Comment(c) => XmlNode::Comment(c),
            dom::ChildOfElement::ProcessingInstruction(pi) => XmlNode::ProcessingInstruction(pi),
        })
    }
}

fn node_matches<'d>(child: &dom::ChildOfElement<'d>, node: &XmlNode<'d>) -> bool {
    let as_node: Option<XmlNode<'d>> = match child {
        dom::ChildOfElement::Element(e) => Some(XmlNode::Element(*e)),
        dom::ChildOfElement::Text(t) => Some(XmlNode::Text(*t)),
        dom::ChildOfElement::Comment(c) => Some(XmlNode::Comment(*c)),
        dom::ChildOfElement::ProcessingInstruction(pi) => Some(XmlNode::ProcessingInstruction(*pi)),
    };
    as_node == Some(*node)
}

fn to_child_of_element<'d>(node: XmlNode<'d>) -> dom::ChildOfElement<'d> {
    match node {
        XmlNode::Element(e) => dom::ChildOfElement::Element(e),
        XmlNode::Text(t) => dom::ChildOfElement::Text(t),
        XmlNode::Comment(c) => dom::ChildOfElement::Comment(c),
        XmlNode::ProcessingInstruction(pi) => dom::ChildOfElement::ProcessingInstruction(pi),
    }
}

/// Split a Clark-notation name `{uri}local` (or plain `local`).
fn split_clark_name(name: &str) -> (Option<&str>, String) {
    if let Some(rest) = name.strip_prefix('{') {
        if let Some(end) = rest.find('}') {
            let uri = &name[1..1 + end];
            let local = rest[end + 1..].to_string();
            return (Some(uri), local);
        }
    }
    (None, name.to_string())
}

fn qname<'s>(uri: Option<&'s str>, local: &'s str) -> sxd_document::QName<'s> {
    match uri {
        Some(uri) => sxd_document::QName::with_namespace_uri(Some(uri), local),
        None => sxd_document::QName::new(local),
    }
}

/// `{uri}local` for a qualified name — lxml's Clark notation for attribs.
fn qualified_name_string(name: sxd_document::QName<'_>) -> String {
    match name.namespace_uri() {
        Some(uri) => format!("{{{}}}{}", uri, name.local_part()),
        None => name.local_part().to_string(),
    }
}

/// lxml's `node.tag` for an element: `prefix:local`, prefix resolved in scope.
pub fn element_tag<'d>(element: &dom::Element<'d>) -> String {
    let name = element.name();
    match name.namespace_uri() {
        None => name.local_part().to_string(),
        Some(uri) => {
            let preferred = element.preferred_prefix();
            match element.prefix_for_namespace_uri(uri, preferred) {
                Some(prefix) => format!("{}:{}", prefix, name.local_part()),
                None => format!("{{{}}}{}", uri, name.local_part()),
            }
        }
    }
}

/// Detach `node` from its parent together with its tail text nodes (the tail
/// travels with the node in lxml). Returns the detached nodes in order.
fn detach_with_tail<'d>(node: XmlNode<'d>) -> Vec<XmlNode<'d>> {
    let Some(parent) = node.getparent() else {
        // detached or document-level node
        if let Some(e) = node.as_element() {
            e.remove_from_parent();
        }
        return vec![node];
    };
    let Some(element) = parent.as_element() else {
        return vec![node];
    };
    let siblings = element.children();
    let Some(position) = siblings.iter().position(|c| node_matches(c, &node)) else {
        return vec![node];
    };
    let mut tail_len = 0;
    for child in &siblings[position + 1..] {
        if matches!(child, dom::ChildOfElement::Text(_)) {
            tail_len += 1;
        } else {
            break;
        }
    }
    let taken: Vec<dom::ChildOfElement<'d>> = siblings[position..position + 1 + tail_len].to_vec();
    let mut new_children: Vec<dom::ChildOfElement<'d>> = Vec::new();
    new_children.extend_from_slice(&siblings[..position]);
    new_children.extend_from_slice(&siblings[position + 1 + tail_len..]);
    element.replace_children(new_children);
    taken.into_iter().filter_map(XmlNode::from_child).collect()
}

fn collect_iter<'d>(node: XmlNode<'d>, tag: Option<&str>, out: &mut Vec<XmlNode<'d>>) {
    // lxml's iter(tag) matches elements only when a tag is given; iter(None)
    // yields every child node (elements, comments, PIs)
    let matches = match tag {
        None => true,
        Some(tag) => node.is_element() && node.tag().as_deref() == Some(tag),
    };
    if matches {
        out.push(node);
    }
    for child in node.element_children() {
        collect_iter(child, tag, out);
    }
}

fn deepcopy_node<'d>(node: XmlNode<'d>, dest: dom::Document<'d>) -> XmlNode<'d> {
    match node {
        XmlNode::Element(e) => {
            let name = e.name();
            let copy = dest.create_element(match name.namespace_uri() {
                Some(uri) => sxd_document::QName::with_namespace_uri(Some(uri), name.local_part()),
                None => sxd_document::QName::new(name.local_part()),
            });
            if let Some(default_ns) = e.default_namespace_uri() {
                copy.set_default_namespace_uri(Some(default_ns));
            }
            let copy_node = XmlNode::Element(copy);
            for attr in e.attributes() {
                let attr_name = attr.name();
                match attr_name.namespace_uri() {
                    Some(uri) => copy_node.set(
                        &format!("{{{}}}{}", uri, attr_name.local_part()),
                        attr.value(),
                    ),
                    None => copy_node.set(attr_name.local_part(), attr.value()),
                }
            }
            let mut children: Vec<dom::ChildOfElement<'d>> = Vec::new();
            for child in e.children() {
                let child_node: XmlNode<'_> = match child {
                    dom::ChildOfElement::Element(el) => XmlNode::Element(el),
                    dom::ChildOfElement::Text(t) => XmlNode::Text(t),
                    dom::ChildOfElement::Comment(c) => XmlNode::Comment(c),
                    dom::ChildOfElement::ProcessingInstruction(pi) => {
                        XmlNode::ProcessingInstruction(pi)
                    }
                };
                children.push(to_child_of_element(deepcopy_node(child_node, dest)));
            }
            copy.append_children(children);
            XmlNode::Element(copy)
        }
        XmlNode::Text(t) => XmlNode::Text(dest.create_text(t.text())),
        XmlNode::Comment(c) => XmlNode::Comment(dest.create_comment(c.text())),
        XmlNode::ProcessingInstruction(pi) => XmlNode::ProcessingInstruction(
            dest.create_processing_instruction(pi.target(), pi.value()),
        ),
    }
}

// ---------------------------------------------------------------------------
// Tree (owns the package)
// ---------------------------------------------------------------------------

/// A parsed XML document: owns the `sxd-document` package (the arena holding
/// every node) — the equivalent of holding an lxml `ElementTree`.
///
/// Nodes ([`XmlNode`]) borrow from this value; keep the tree alive while its
/// nodes are used.
pub struct XmlTree {
    package: Package,
}

impl Default for XmlTree {
    fn default() -> Self {
        XmlTree::new()
    }
}

impl XmlTree {
    /// An empty tree (no root element), to build documents from scratch.
    pub fn new() -> XmlTree {
        XmlTree { package: Package::new() }
    }

    /// `etree.fromstring(text)` for a `str`.
    pub fn parse_str(text: &str) -> OdooResult<XmlTree> {
        Self::from_package(parser::parse(text))
    }

    /// `etree.fromstring(bytes)`: reads the encoding from the XML declaration
    /// like lxml when the bytes are not UTF-8.
    pub fn parse_bytes(bytes: &[u8]) -> OdooResult<XmlTree> {
        let text = decode_xml_bytes(bytes)?;
        Self::parse_str(&text)
    }

    fn from_package(result: Result<Package, parser::Error>) -> OdooResult<XmlTree> {
        match result {
            Ok(package) => Ok(XmlTree { package }),
            Err(e) => Err(OdooError::internal(format!("XML syntax error: {e}"))),
        }
    }

    /// The sxd document — create nodes in this package with
    /// `tree.as_document().create_element(...)`.
    pub fn as_document(&self) -> dom::Document<'_> {
        self.package.as_document()
    }

    /// `tree.getroot()`: the first element of the document, or `None` for an
    /// empty tree.
    pub fn root_element(&self) -> Option<XmlNode<'_>> {
        self.package
            .as_document()
            .root()
            .children()
            .into_iter()
            .find_map(|c| match c {
                dom::ChildOfRoot::Element(e) => Some(XmlNode::Element(e)),
                _ => None,
            })
    }

    /// Create a detached element in this tree (`lxml.builder.E.<tag>()`).
    pub fn create_element(&self, name: &str) -> XmlNode<'_> {
        XmlNode::Element(self.package.as_document().create_element(name))
    }

    /// Create a detached comment in this tree (`etree.Comment(text)`).
    pub fn create_comment(&self, text: &str) -> XmlNode<'_> {
        XmlNode::Comment(self.package.as_document().create_comment(text))
    }

    /// Create a detached processing instruction in this tree.
    pub fn create_processing_instruction(&self, target: &str, value: Option<&str>) -> XmlNode<'_> {
        XmlNode::ProcessingInstruction(
            self.package.as_document().create_processing_instruction(target, value),
        )
    }

    /// `etree.tostring(self.getroot())`.
    pub fn tostring(&self) -> OdooResult<String> {
        match self.root_element() {
            Some(root) => super::serialize::tostring(&root),
            None => Ok(String::new()),
        }
    }
}

/// Decode XML bytes to a `str`, honouring the XML declaration's `encoding`
/// (lxml reads the declaration). UTF-8 (with or without BOM) needs no
/// declaration; other encodings are looked up with `encoding_rs`.
pub fn decode_xml_bytes(bytes: &[u8]) -> OdooResult<String> {
    let stripped = bytes.strip_prefix([0xEF, 0xBB, 0xBF].as_slice()).unwrap_or(bytes);
    if let Ok(text) = std::str::from_utf8(stripped) {
        return Ok(text.to_string());
    }
    // sniff the encoding from the declaration
    let head = String::from_utf8_lossy(&stripped[..stripped.len().min(200)]);
    let encoding = head
        .split("encoding=")
        .nth(1)
        .and_then(|rest| {
            rest.trim_start_matches(|c: char| c == '"' || c == '\'')
                .split(|c: char| c == '"' || c == '\'')
                .next()
        })
        .map(|s| s.to_string());
    let Some(encoding) = encoding else {
        return Err(OdooError::internal(
            "XML bytes are not valid UTF-8 and declare no encoding",
        ));
    };
    // the codecs lookup with the aliases of `odoo/_monkeypatches/site.py`
    let Some(encoder) = crate::_monkeypatches::site::lookup_encoding(&encoding) else {
        return Err(OdooError::internal(format!("unknown XML encoding: {encoding}")));
    };
    let (text, _encoding, had_errors) = encoder.decode(stripped);
    if had_errors {
        return Err(OdooError::internal(format!("invalid {encoding} content in XML")));
    }
    Ok(text.into_owned())
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_basic_access() {
        let tree = XmlTree::parse_str(
            r#"<form string="X"><field name="a"/><field name="b">text</field><!-- note --></form>"#,
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(root.tag().as_deref(), Some("form"));
        assert_eq!(root.get("string"), Some("X"));
        assert_eq!(root.len(), 3); // field, field, comment
        let fields = root.iter_tag("field");
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].get("name"), Some("a"));
        assert_eq!(fields[1].text().as_deref(), Some("text"));
        let comment = root.element_children()[2];
        assert!(comment.is_comment());
        assert_eq!(root.text(), None);
    }

    #[test]
    fn text_tail_semantics() {
        let tree = XmlTree::parse_str(r#"<a>hello<b/>mid<c/>end</a>"#).unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(root.text().as_deref(), Some("hello"));
        let children = root.element_children();
        let (b, c) = (children[0], children[1]);
        assert_eq!(b.tail().as_deref(), Some("mid"));
        assert_eq!(c.tail().as_deref(), Some("end"));
        b.set_tail(Some("MID"));
        assert_eq!(b.tail().as_deref(), Some("MID"));
        assert_eq!(c.tail().as_deref(), Some("end"));
        // removing the tail
        b.set_tail(None);
        assert_eq!(b.tail(), None);
    }

    #[test]
    fn set_text_and_tail() {
        let tree = XmlTree::parse_str("<a><b/></a>").unwrap();
        let root = tree.root_element().unwrap();
        let b = root.element_children()[0];
        root.set_text(Some("t"));
        assert_eq!(root.text().as_deref(), Some("t"));
        b.set_tail(Some("u"));
        assert_eq!(b.tail().as_deref(), Some("u"));
        root.set_text(None);
        assert_eq!(root.text(), None);
    }

    #[test]
    fn attributes() {
        let tree = XmlTree::parse_str(r#"<a x="1" y="2"/>"#).unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(
            root.attrib(),
            vec![("x".to_string(), "1".to_string()), ("y".to_string(), "2".to_string())]
        );
        root.set("x", "10");
        root.set("z", "3");
        assert_eq!(root.get("x"), Some("10"));
        assert_eq!(root.attrib().len(), 3);
        root.remove_attribute("y");
        assert_eq!(root.get("y"), None);
        assert_eq!(root.attrib().len(), 2);
    }

    #[test]
    fn parent_siblings_and_removal() {
        let tree = XmlTree::parse_str("<a><b/><c/><d/></a>").unwrap();
        let root = tree.root_element().unwrap();
        let kids = root.element_children();
        assert_eq!(root.getparent(), None);
        assert_eq!(kids[1].getparent(), Some(root));
        assert!(kids[1].getprevious().unwrap() == kids[0]);
        assert!(kids[1].getnext().unwrap() == kids[2]);
        assert_eq!(kids[0].preceding_siblings().len(), 0);
        assert_eq!(kids[0].following_siblings().len(), 2);
        root.remove(&kids[1]);
        assert_eq!(root.len(), 2);
        assert!(kids[1].getparent().is_none());
    }

    #[test]
    fn move_nodes_addprevious_addnext() {
        let tree = XmlTree::parse_str("<a><b/><c/></a>").unwrap();
        let root = tree.root_element().unwrap();
        let kids = root.element_children();
        let (b, c) = (kids[0], kids[1]);
        b.set_tail(Some("bt"));
        // move c before b: order becomes c, b
        b.addprevious(c);
        let kids = root.element_children();
        assert!(kids[0] == c);
        assert!(kids[1] == b);
        assert_eq!(b.tail().as_deref(), Some("bt")); // tail travelled with b
    }

    #[test]
    fn insert_and_append() {
        let tree = XmlTree::parse_str("<a><b/><d/></a>").unwrap();
        let root = tree.root_element().unwrap();
        let c = tree.create_element("c");
        root.insert(1, c);
        let tags: Vec<String> = root.element_children().iter().map(|n| n.tag().unwrap()).collect();
        assert_eq!(tags, vec!["b", "c", "d"]);
        let e = tree.create_element("e");
        root.append(e);
        assert_eq!(root.element_children().last().unwrap().tag().as_deref(), Some("e"));
    }

    #[test]
    fn deepcopy_into_other_tree() {
        let source = XmlTree::parse_str("<form><field name='a'/></form>").unwrap();
        let specs = XmlTree::parse_str(
            "<xpath expr='//field[@name=&quot;a&quot;]'><label for='x'/></xpath>",
        )
        .unwrap();
        let root = source.root_element().unwrap();
        let spec = specs.root_element().unwrap();
        let label = spec.element_children()[0];
        let copy = label.deepcopy_into(source.as_document());
        root.append(copy);
        assert_eq!(root.len(), 2);
        assert_eq!(root.element_children()[1].tag().as_deref(), Some("label"));
        // original untouched
        assert_eq!(spec.len(), 1);
    }

    #[test]
    fn cross_tree_move_with_addprevious() {
        let source = XmlTree::parse_str("<form><field name='a'/></form>").unwrap();
        let specs = XmlTree::parse_str("<data><label for='x'/></data>").unwrap();
        let doc = source.as_document();
        let root = source.root_element().unwrap();
        let spec = specs.root_element().unwrap();
        let label = spec.element_children()[0];
        label.set_tail(Some("tail"));
        root.append(label); // lxml-style move between trees
        assert_eq!(root.len(), 2);
        let moved = root.element_children()[1];
        assert_eq!(moved.tail().as_deref(), Some("tail"));
        let _ = doc;
    }

    #[test]
    fn iter_orders() {
        let tree = XmlTree::parse_str("<a><b><f name='1'/></b><f name='2'/></a>").unwrap();
        let root = tree.root_element().unwrap();
        let fields = root.iter_tag("f");
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0].get("name"), Some("1"));
        assert_eq!(root.iterfind_any_namespace("f").len(), 2);
        assert_eq!(root.descendants().len(), 3);
        // iter includes self when matching
        assert_eq!(root.iter(Some("a")).len(), 1);
        assert_eq!(root.iter(None).len(), 4);
    }

    #[test]
    fn parse_bytes_with_encoding() {
        // latin-1 declaration
        let mut bytes = b"<?xml version='1.0' encoding='iso-8859-1'?><a>caf".to_vec();
        bytes.push(0xE9);
        bytes.extend_from_slice(b"</a>");
        let tree = XmlTree::parse_bytes(&bytes).unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(root.text().as_deref(), Some("caf\u{e9}"));
    }

    #[test]
    fn parse_error() {
        assert!(XmlTree::parse_str("<a><b></a>").is_err());
    }

    #[test]
    fn create_pi_and_comment() {
        let tree = XmlTree::new();
        let pi = tree.create_processing_instruction("target", Some("value"));
        assert_eq!(pi.tag().as_deref(), Some("target"));
        assert!(pi.is_processing_instruction());
        let comment = tree.create_comment("note");
        assert!(comment.is_comment());
        assert!(comment.is_skipped_element_type());
        assert!(pi.is_skipped_element_type());
        assert_eq!(comment.tag(), None);
    }

    #[test]
    fn getroot_works_from_nested_node() {
        let tree = XmlTree::parse_str("<a><b><c/></b></a>").unwrap();
        let c = tree.root_element().unwrap().descendants()[0];
        assert!(c.getroot() == Some(tree.root_element().unwrap()));
    }
}
