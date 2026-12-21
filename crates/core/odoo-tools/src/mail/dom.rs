//! Mutable HTML DOM used by the mail helpers (private to `odoo_tools::mail`).
//!
//! The Python code drives an lxml tree with the classic `element.text` /
//! `element.tail` model: text is a property of elements, children lists only
//! contain elements (and comments/PIs), and sibling navigation skips text.
//! This DOM mirrors that model on an arena tree so the ported algorithms
//! (`tag_quote`, the `Cleaner`, `drop_tag`/`drop_tree`, ...) keep their exact
//! structure:
//!
//! * the children list interleaves text runs with element/comment/PI nodes;
//! * `text(id)` is the run(s) before the first non-text child (lxml's `None`
//!   is represented by `None` here), `tail(id)` the run(s) after the node
//!   inside its parent;
//! * `drop_tag`/`drop_tree` reproduce lxml's `HtmlElement` methods — with the
//!   interleaved model they are simply a splice of the children and an unlink
//!   (the tail text naturally stays in place).
//!
//! Parsing goes through `scraper` (html5ever); serialization reproduces the
//! lxml HTML/XML serializers (void elements without end tag, `&`/`<`/`>`
//! escaped in text, `&quot;` in attribute values, raw text for
//! `script`/`style`). Note that scraper sorts the parsed attributes
//! alphabetically (lxml keeps the source order) — a documented deviation.

use std::fmt::Write as _;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;
use scraper::node::Node as ScraperNode;

/// Kind of an arena node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    /// The root of a parsed document/fragment.
    Document,
    /// An HTML element.
    Element(ElementData),
    /// A text run (lxml `text`/`tail` data).
    Text(String),
    /// An HTML comment (`<!-- ... -->`).
    Comment(String),
    /// A processing instruction.
    ProcessingInstruction(String),
}

/// Tag name and attributes of an element, in insertion order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ElementData {
    pub tag: String,
    pub attrs: IndexMap<String, String>,
}

/// Handle to a node in a [`Dom`] (the arena index).
pub type NodeId = usize;

#[derive(Debug)]
struct DomNode {
    parent: Option<usize>,
    children: Vec<usize>,
    kind: NodeKind,
}

/// An arena-based HTML tree.
#[derive(Debug, Default)]
pub struct Dom {
    nodes: Vec<Option<DomNode>>,
}

impl Dom {
    /// An empty document (root node only).
    pub fn new_document() -> Dom {
        let mut dom = Dom { nodes: Vec::new() };
        dom.nodes.push(Some(DomNode {
            parent: None,
            children: Vec::new(),
            kind: NodeKind::Document,
        }));
        dom
    }

    /// Parse HTML into a DOM. With `document = true` this parses a full
    /// document (html/head/body created as needed), otherwise a fragment.
    pub fn parse_html(src: &str, document: bool) -> Dom {
        // libxml2's HTML parser honors XML-style self-closing start tags for
        // non-void elements (`<span/>` is an empty span); html5ever ignores
        // the slash and nests the following content inside the element.
        // Rewrite non-void self-closed tags into explicit open+close pairs so
        // the ported algorithms see the same tree as with lxml.
        static SELF_CLOSING_RE: Lazy<Regex> = Lazy::new(|| {
            Regex::new(
                r#"<([a-zA-Z][a-zA-Z0-9:_-]*)((?:\s+[^\s=/>"']+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'>]+))?)*)\s*/>"#,
            )
            .unwrap()
        });
        let src = SELF_CLOSING_RE.replace_all(src, |caps: &regex::Captures| {
            let tag = caps[1].to_lowercase();
            if VOID_TAGS.contains(&tag.as_str()) {
                caps[0].to_string()
            } else {
                format!("<{}{}></{}>", &caps[1], &caps[2], &caps[1])
            }
        });
        let html = if document {
            scraper::Html::parse_document(&src)
        } else {
            scraper::Html::parse_fragment(&src)
        };
        // Mirror the scraper/html5ever tree into the arena. ego_tree types are
        // not directly importable (transitive dependency), so the tree is
        // flattened into value + parent-index vectors first.
        let all: Vec<_> = html.tree.nodes().collect();
        let n = all.len();
        let values: Vec<&ScraperNode> = all.iter().map(|node| node.value()).collect();
        let mut parent_idx: Vec<Option<usize>> = vec![None; n];
        let mut child_idxs: Vec<Vec<usize>> = vec![Vec::new(); n];
        for i in 0..n {
            for j in 0..n {
                if i != j && all[i].parent() == Some(all[j]) {
                    parent_idx[i] = Some(j);
                    break;
                }
            }
        }
        for (idx, parent) in parent_idx.iter().enumerate() {
            if let Some(parent) = parent {
                child_idxs[*parent].push(idx);
            }
        }

        let mut dom = Dom::new_document();
        // Iterative pre-order DFS: (my node, scraper node index).
        let mut stack: Vec<(usize, usize)> = vec![(dom.root(), 0)];
        while let Some((my_parent, sidx)) = stack.pop() {
            match values[sidx] {
                ScraperNode::Document | ScraperNode::Fragment => {
                    for &child in child_idxs[sidx].iter().rev() {
                        stack.push((my_parent, child));
                    }
                }
                // Doctypes are dropped (deviation from lxml, which keeps them
                // on the document node; none of the ported helpers serialize
                // the doctype).
                ScraperNode::Doctype(_) => {}
                ScraperNode::Comment(comment) => {
                    dom.alloc(my_parent, NodeKind::Comment(comment.to_string()));
                }
                ScraperNode::Text(text) => {
                    if !text.is_empty() {
                        dom.alloc(my_parent, NodeKind::Text(text.to_string()));
                    }
                }
                ScraperNode::ProcessingInstruction(pi) => {
                    let data = if pi.data.is_empty() {
                        pi.target.to_string()
                    } else {
                        format!("{} {}", pi.target, pi.data)
                    };
                    dom.alloc(my_parent, NodeKind::ProcessingInstruction(data));
                }
                ScraperNode::Element(element) => {
                    let attrs: IndexMap<String, String> = element
                        .attrs()
                        .map(|(name, value)| (name.to_string(), value.to_string()))
                        .collect();
                    let id = dom.alloc(my_parent, NodeKind::Element(ElementData {
                        tag: element.name().to_string(),
                        attrs,
                    }));
                    for &child in child_idxs[sidx].iter().rev() {
                        stack.push((id, child));
                    }
                }
            }
        }
        if !document {
            // html5ever wraps fragment content into an <html> element; unwrap
            // it so the fragment children sit directly on the document root,
            // like lxml's fragment parsing.
            unwrap_fragment_html(&mut dom);
        }
        // scraper sorts the parsed attributes alphabetically; lxml keeps the
        // source order. Restore it (best effort, tag-name aligned).
        let orders = source_attr_orders(&src);
        restore_attr_order(&mut dom, &orders);
        dom
    }

    fn push_node(&mut self, parent: usize, kind: NodeKind) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Some(DomNode { parent: Some(parent), children: Vec::new(), kind }));
        if let Some(node) = self.nodes[parent].as_mut() {
            node.children.push(id);
        }
        id
    }

    fn alloc(&mut self, parent: usize, kind: NodeKind) -> usize {
        self.push_node(parent, kind)
    }

    /// The document root.
    pub fn root(&self) -> usize {
        0
    }

    pub fn parent(&self, id: usize) -> Option<usize> {
        self.nodes.get(id)?.as_ref()?.parent
    }

    pub fn kind(&self, id: usize) -> Option<&NodeKind> {
        self.nodes.get(id)?.as_ref().map(|n| &n.kind)
    }

    fn element_data(&self, id: usize) -> Option<&ElementData> {
        match self.kind(id)? {
            NodeKind::Element(data) => Some(data),
            _ => None,
        }
    }

    fn element_data_mut(&mut self, id: usize) -> Option<&mut ElementData> {
        match self.nodes.get_mut(id)?.as_mut()?.kind {
            NodeKind::Element(ref mut data) => Some(data),
            _ => None,
        }
    }

    /// True when the node is alive in the arena.
    pub fn is_live(&self, id: usize) -> bool {
        self.nodes.get(id).map(|n| n.is_some()).unwrap_or(false)
    }

    /// True when the node is an element (not comment/PI).
    pub fn is_element(&self, id: usize) -> bool {
        matches!(self.kind(id), Some(NodeKind::Element(_)))
    }

    /// True when the node is an element or a comment/PI (both take part in
    /// lxml's sibling navigation and `len()`).
    pub fn is_node_like(&self, id: usize) -> bool {
        matches!(
            self.kind(id),
            Some(NodeKind::Element(_) | NodeKind::Comment(_) | NodeKind::ProcessingInstruction(_))
        )
    }

    /// `el.tag`, or `None` for text/comment/PI nodes.
    pub fn tag(&self, id: usize) -> Option<&str> {
        self.element_data(id).map(|d| d.tag.as_str())
    }

    /// Rename an element (`body.tag = 'div'`).
    pub fn set_tag(&mut self, id: usize, tag: &str) {
        if let Some(data) = self.element_data_mut(id) {
            data.tag = tag.to_string();
        }
    }

    pub fn attrs(&self, id: usize) -> Option<&IndexMap<String, String>> {
        self.element_data(id).map(|d| &d.attrs)
    }

    /// `el.get(name)`.
    pub fn attr(&self, id: usize, name: &str) -> Option<&str> {
        self.element_data(id)?.attrs.get(name).map(String::as_str)
    }

    /// `el.set(name, value)` / `del el.attrib[name]` when `value` is `None`.
    /// Comments and processing instructions cannot hold attributes (lxml
    /// would raise `AttributeError`); setting on them is a no-op here.
    pub fn set_attr(&mut self, id: usize, name: &str, value: Option<&str>) {
        if let Some(data) = self.element_data_mut(id) {
            match value {
                Some(v) => {
                    data.attrs.insert(name.to_string(), v.to_string());
                }
                None => {
                    data.attrs.shift_remove(name);
                }
            }
        }
    }

    /// `el.attrib.clear()`.
    pub fn clear_attrs(&mut self, id: usize) {
        if let Some(data) = self.element_data_mut(id) {
            data.attrs.clear();
        }
    }

    /// The text before the first non-text child (`el.text`; `None` when the
    /// element has no text, i.e. lxml's `None`).
    pub fn text(&self, id: usize) -> Option<String> {
        let children = self.children(id)?;
        let mut result = String::new();
        let mut has_text = false;
        for &child in children {
            match self.kind(child) {
                Some(NodeKind::Text(t)) => {
                    has_text = true;
                    result.push_str(t);
                }
                _ => break,
            }
        }
        if has_text {
            Some(result)
        } else {
            None
        }
    }

    /// `el.text = value` (`None` removes the leading text).
    pub fn set_text(&mut self, id: usize, value: Option<&str>) {
        let children: Vec<usize> = self.children(id).cloned().unwrap_or_default();
        let leading = children
            .iter()
            .position(|&c| self.is_node_like(c))
            .unwrap_or(children.len());
        for &child in children[..leading].iter() {
            self.nodes[child] = None;
        }
        if let Some(node) = self.nodes[id].as_mut() {
            node.children.drain(..leading);
        }
        if let Some(text) = value.filter(|t| !t.is_empty()) {
            let text_id = self.nodes.len();
            self.nodes.push(Some(DomNode {
                parent: Some(id),
                children: Vec::new(),
                kind: NodeKind::Text(text.to_string()),
            }));
            if let Some(node) = self.nodes[id].as_mut() {
                node.children.insert(0, text_id);
            }
        }
    }

    /// The text right after this node inside its parent (`el.tail`; `None`
    /// when the node has no tail text). The node must have a parent.
    pub fn tail(&self, id: usize) -> Option<String> {
        let parent = self.parent(id)?;
        let mut result = String::new();
        let mut has_text = false;
        let children = self.children(parent)?;
        let own = children.iter().position(|&c| c == id)?;
        for &child in children[own + 1..].iter() {
            match self.kind(child) {
                Some(NodeKind::Text(t)) => {
                    has_text = true;
                    result.push_str(t);
                }
                _ => break,
            }
        }
        if has_text {
            Some(result)
        } else {
            None
        }
    }

    /// `el.tail = value` (`None` removes the tail text). The node must have a
    /// parent.
    pub fn set_tail(&mut self, id: usize, value: Option<&str>) {
        let Some(parent) = self.parent(id) else { return };
        let children: Vec<usize> = self.children(parent).cloned().unwrap_or_default();
        let own = children
            .iter()
            .position(|&c| c == id)
            .expect("node is a child of its parent");
        let following = children[own + 1..]
            .iter()
            .position(|&c| self.is_node_like(c))
            .map(|p| own + 1 + p)
            .unwrap_or(children.len());
        for &text in children[own + 1..following].iter() {
            self.nodes[text] = None;
        }
        if let Some(node) = self.nodes[parent].as_mut() {
            node.children.drain(own + 1..following);
        }
        if let Some(text) = value.filter(|t| !t.is_empty()) {
            let text_id = self.nodes.len();
            self.nodes.push(Some(DomNode {
                parent: Some(parent),
                children: Vec::new(),
                kind: NodeKind::Text(text.to_string()),
            }));
            if let Some(node) = self.nodes[parent].as_mut() {
                node.children.insert(own + 1, text_id);
            }
        }
    }

    /// All children, text runs included.
    pub fn children(&self, id: usize) -> Option<&Vec<usize>> {
        self.nodes.get(id)?.as_ref().map(|n| &n.children)
    }

    /// All children of a (possibly dead) node, as a slice; empty when the
    /// node is not alive.
    pub fn children_slice(&self, id: usize) -> &[usize] {
        match self.nodes.get(id).and_then(|n| n.as_ref()) {
            Some(node) => &node.children,
            None => &[],
        }
    }

    /// The element/comment/PI children — lxml's `el[:]` (text runs are
    /// properties in lxml, not children).
    pub fn structure_children(&self, id: usize) -> Vec<usize> {
        self.children(id)
            .map(|children| {
                children
                    .iter()
                    .copied()
                    .filter(|&c| self.is_node_like(c))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// `len(el)`.
    pub fn structure_child_count(&self, id: usize) -> usize {
        self.structure_children(id).len()
    }

    /// `el[-1]`, or `None` when the element is empty.
    pub fn last_structure_child(&self, id: usize) -> Option<usize> {
        self.structure_children(id).pop()
    }

    /// `el.find(tag)`: the first element child with that tag.
    pub fn find_element_child(&self, id: usize, tag: &str) -> Option<usize> {
        self.structure_children(id)
            .into_iter()
            .find(|&c| self.tag(c) == Some(tag))
    }

    /// `el.find("*[@attr]")`: the first structure child carrying the
    /// attribute.
    pub fn find_child_with_attr(&self, id: usize, attr: &str) -> Option<usize> {
        self.structure_children(id)
            .into_iter()
            .find(|&c| self.attr(c, attr).is_some())
    }

    /// `el.getprevious()`: the previous element/comment/PI sibling.
    pub fn previous_sibling(&self, id: usize) -> Option<usize> {
        let parent = self.parent(id)?;
        let siblings = self.structure_children(parent);
        let own = siblings.iter().copied().position(|c| c == id)?;
        if own == 0 { None } else { Some(siblings[own - 1]) }
    }

    /// `el.getnext()`.
    pub fn next_sibling(&self, id: usize) -> Option<usize> {
        self.next_siblings(id).into_iter().next()
    }

    /// `el.itersiblings(preceding=False)`.
    pub fn next_siblings(&self, id: usize) -> Vec<usize> {
        let Some(parent) = self.parent(id) else { return Vec::new() };
        let siblings = self.structure_children(parent);
        let own = siblings.iter().copied().position(|c| c == id);
        match own {
            Some(pos) => siblings[pos + 1..].to_vec(),
            None => Vec::new(),
        }
    }

    /// `parent.index(el)`: position among the non-text children.
    pub fn structure_index(&self, id: usize) -> Option<usize> {
        let parent = self.parent(id)?;
        self.structure_children(parent).iter().copied().position(|c| c == id)
    }

    /// `el.iter(tag=etree.Element)`: pre-order elements, `el` included.
    pub fn iter_elements(&self, root: usize) -> Vec<usize> {
        let mut result = Vec::new();
        self.collect_elements(root, &mut result, &|_| true);
        result
    }

    /// `el.iter(tag)`: pre-order elements with the given tag, `el` included.
    pub fn iter_elements_tagged(&self, root: usize, tag: &str) -> Vec<usize> {
        let mut result = Vec::new();
        self.collect_elements(root, &mut result, &|id| self.tag(id) == Some(tag));
        result
    }

    /// `el.findall('.//tag')`: descendant elements with the tag (not `el`).
    pub fn find_descendants_tagged(&self, root: usize, tag: &str) -> Vec<usize> {
        self.find_descendants_tagged_or_all(root, Some(tag))
    }

    /// Descendant elements (not `root` itself), pre-order; `None` matches
    /// every element (XPath `*`).
    pub fn find_descendants_tagged_or_all(&self, root: usize, tag: Option<&str>) -> Vec<usize> {
        let mut result = Vec::new();
        let pred = |id: usize| tag.map(|t| self.tag(id) == Some(t)).unwrap_or(true);
        for &child in self.structure_children(root).iter() {
            self.collect_elements(child, &mut result, &pred);
        }
        result
    }

    /// All descendant elements (not `root` itself), pre-order.
    pub fn descendants(&self, root: usize) -> Vec<usize> {
        let mut result = Vec::new();
        for &child in self.structure_children(root).iter() {
            self.collect_elements(child, &mut result, &|_| true);
        }
        result
    }

    fn collect_elements(&self, id: usize, out: &mut Vec<usize>, pred: &dyn Fn(usize) -> bool) {
        if self.is_element(id) && pred(id) {
            out.push(id);
        }
        for &child in self.children_slice(id).iter() {
            self.collect_elements(child, out, pred);
        }
    }

    /// First descendant (or self) element whose `attr` equals `value`.
    pub fn find_element_by_attr(&self, root: usize, attr: &str, value: &str) -> Option<usize> {
        let mut result = None;
        self.search_by_attr(root, attr, value, &mut result);
        result
    }

    fn search_by_attr(&self, id: usize, attr: &str, value: &str, out: &mut Option<usize>) {
        if out.is_some() {
            return;
        }
        if self.is_element(id) && self.attr(id, attr) == Some(value) {
            *out = Some(id);
            return;
        }
        for &child in self.children_slice(id).iter() {
            self.search_by_attr(child, attr, value, out);
            if out.is_some() {
                return;
            }
        }
    }

    /// `el.text_content()`: all the text inside the element.
    pub fn text_content(&self, id: usize) -> String {
        let mut result = String::new();
        self.collect_text(id, &mut result);
        result
    }

    fn collect_text(&self, id: usize, out: &mut String) {
        if let Some(NodeKind::Text(t)) = self.kind(id) {
            out.push_str(t);
        }
        for &child in self.children_slice(id).iter() {
            self.collect_text(child, out);
        }
    }

    /// lxml `drop_tag()`: the tag disappears, its children (and their text)
    /// are spliced into the parent at the same position. The tail text stays
    /// in place, like lxml merging it into the last child's tail.
    pub fn drop_tag(&mut self, id: usize) {
        let Some(parent) = self.parent(id) else {
            panic!("drop_tag: element has no parent");
        };
        let own = self
            .children(parent)
            .cloned()
            .unwrap_or_default()
            .iter()
            .position(|&c| c == id)
            .expect("child of parent");
        let node = self.nodes[id].take().expect("live node");
        for &child in node.children.iter() {
            if let Some(c) = self.nodes[child].as_mut() {
                c.parent = Some(parent);
            }
        }
        if let Some(p) = self.nodes[parent].as_mut() {
            p.children.splice(own..own + 1, node.children);
        }
    }

    /// lxml `drop_tree()`: the element and its subtree are removed, the tail
    /// text is preserved.
    pub fn drop_tree(&mut self, id: usize) {
        self.unlink(id);
    }

    /// lxml `parent.remove(child)`: the element (and its tail text!) is
    /// removed; callers that need the tail preserved merge it manually first
    /// (`lxml_remove_element_preserve_tail`).
    pub fn remove_with_tail(&mut self, id: usize) {
        if let Some(parent) = self.parent(id) {
            let children: Vec<usize> = self.children(parent).cloned().unwrap_or_default();
            let own = children
                .iter()
                .position(|&c| c == id)
                .expect("child of parent");
            let following = children[own + 1..]
                .iter()
                .position(|&c| self.is_node_like(c))
                .map(|p| own + 1 + p)
                .unwrap_or(children.len());
            for &text in children[own + 1..following].iter() {
                self.nodes[text] = None;
            }
        }
        self.unlink(id);
    }

    fn unlink(&mut self, id: usize) {
        if let Some(parent) = self.parent(id) {
            if let Some(node) = self.nodes[parent].as_mut() {
                node.children.retain(|&c| c != id);
            }
        }
        if let Some(node) = self.nodes[id].as_mut() {
            node.parent = None;
        }
        self.discard_subtree(id);
    }

    /// Discard a whole detached subtree from the arena (its nodes cannot be
    /// referenced anymore).
    fn discard_subtree(&mut self, id: usize) {
        let children: Vec<usize> = self.children(id).cloned().unwrap_or_default();
        for child in children {
            self.discard_subtree(child);
        }
        self.nodes[id] = None;
    }

    /// `_tag_matching_regex_in_text` splice: the leading text of `node`
    /// becomes `pre_text`, then each span (with its attributes and text) is
    /// inserted followed by its tail text, before the remaining children.
    pub fn replace_leading_text_with_spans(
        &mut self,
        node: usize,
        pre_text: &str,
        spans: &[(String, String, Vec<(String, String)>)], // (text, tail, attrs)
    ) {
        self.set_text(node, Some(pre_text));
        let children: Vec<usize> = self.children(node).cloned().unwrap_or_default();
        let insert_at = children
            .iter()
            .position(|&c| self.is_node_like(c))
            .unwrap_or(children.len());
        let mut new_nodes: Vec<usize> = Vec::new();
        for (text, tail, attrs) in spans {
            let span_id = self.nodes.len();
            self.nodes.push(Some(DomNode {
                parent: Some(node),
                children: Vec::new(),
                kind: NodeKind::Element(ElementData {
                    tag: "span".to_string(),
                    attrs: attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
                }),
            }));
            if !text.is_empty() {
                let text_id = self.nodes.len();
                self.nodes.push(Some(DomNode {
                    parent: Some(span_id),
                    children: Vec::new(),
                    kind: NodeKind::Text(text.clone()),
                }));
                if let Some(span) = self.nodes[span_id].as_mut() {
                    span.children.push(text_id);
                }
            }
            new_nodes.push(span_id);
            if !tail.is_empty() {
                let tail_id = self.nodes.len();
                self.nodes.push(Some(DomNode {
                    parent: Some(node),
                    children: Vec::new(),
                    kind: NodeKind::Text(tail.clone()),
                }));
                new_nodes.push(tail_id);
            }
        }
        if let Some(n) = self.nodes[node].as_mut() {
            n.children.splice(insert_at..insert_at, new_nodes);
        }
    }

    /// Append an element child (used when building wrapper elements).
    pub fn append_element(&mut self, parent: usize, tag: &str) -> usize {
        self.push_node(parent, NodeKind::Element(ElementData {
            tag: tag.to_string(),
            attrs: IndexMap::new(),
        }))
    }

    /// lxml `el.clear()`: drop all children (and their subtrees), the text
    /// and the attributes; the tag itself is kept.
    pub fn clear(&mut self, id: usize) {
        let children: Vec<usize> = self.children(id).cloned().unwrap_or_default();
        for child in children {
            self.unlink(child);
        }
        self.set_text(id, None);
        self.clear_attrs(id);
    }

    /// Move the non-text children of `from` to the end of `to` (lxml
    /// `parent.extend(other)`; text runs are properties in lxml and stay
    /// behind).
    pub fn move_structure_children(&mut self, from: usize, to: usize) {
        let children = self.structure_children(from);
        for child in children {
            if let Some(node) = self.nodes[from].as_mut() {
                node.children.retain(|&c| c != child);
            }
            if let Some(c) = self.nodes[child].as_mut() {
                c.parent = Some(to);
            }
            if let Some(node) = self.nodes[to].as_mut() {
                node.children.push(child);
            }
        }
    }

    /// Move all children (text runs included) of `from` to the end of `to`.
    pub fn move_all_children(&mut self, from: usize, to: usize) {
        let children: Vec<usize> = self.children(from).cloned().unwrap_or_default();
        for child in children {
            if let Some(node) = self.nodes[from].as_mut() {
                node.children.retain(|&c| c != child);
            }
            if let Some(c) = self.nodes[child].as_mut() {
                c.parent = Some(to);
            }
            if let Some(node) = self.nodes[to].as_mut() {
                node.children.push(child);
            }
        }
    }

    /// [`move_all_children`] keeping `skip` where it is (used when `to` is
    /// itself a child of `from`, e.g. the fragment wrapper div).
    pub fn move_all_children_except(&mut self, from: usize, to: usize, skip: usize) {
        let children: Vec<usize> = self.children(from).cloned().unwrap_or_default();
        for child in children {
            if child == skip {
                continue;
            }
            if let Some(node) = self.nodes[from].as_mut() {
                node.children.retain(|&c| c != child);
            }
            if let Some(c) = self.nodes[child].as_mut() {
                c.parent = Some(to);
            }
            if let Some(node) = self.nodes[to].as_mut() {
                node.children.push(child);
            }
        }
    }
}

// --------------------------------------------------------------------------
// Source attribute order
// --------------------------------------------------------------------------

/// Scan the source for start tags and record, per tag, the attribute names in
/// source order. Comment, script and style bodies are stripped first so their
/// text cannot produce phantom tags.
fn source_attr_orders(src: &str) -> Vec<(String, Vec<String>)> {
    static COMMENT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
    static SCRIPT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<script\b[^>]*>.*?</script\s*>").unwrap());
    static STYLE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?s)<style\b[^>]*>.*?</style\s*>").unwrap());
    static TAG_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(r#"<([a-zA-Z][a-zA-Z0-9:_-]*)((?:\s+[^\s=/>"']+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'>]+))?)*)\s*/?>"#)
            .unwrap()
    });
    static ATTR_NAME_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r#"[^\s=/>"']+"#).unwrap());

    let stripped = COMMENT_RE.replace_all(src, "");
    let stripped = SCRIPT_RE.replace_all(&stripped, "");
    let stripped = STYLE_RE.replace_all(&stripped, "");
    let mut orders = Vec::new();
    for cap in TAG_RE.captures_iter(&stripped) {
        let tag = cap[1].to_lowercase();
        let names: Vec<String> = ATTR_NAME_RE
            .find_iter(&cap[2])
            .map(|m| m.as_str().to_lowercase())
            .collect();
        orders.push((tag, names));
    }
    orders
}

/// Reorder every element's attributes back to their source order. Elements
/// created by the parser itself (html/head/body wrappers for document parses)
/// have no source tag and keep the parsed (sorted) order.
fn restore_attr_order(dom: &mut Dom, orders: &[(String, Vec<String>)]) {
    let mut cursor = 0;
    for el in dom.iter_elements(dom.root()) {
        if cursor >= orders.len() {
            break;
        }
        let Some(tag) = dom.tag(el).map(str::to_string) else { continue };
        if tag == orders[cursor].0 {
            let (order_tag, order_names) = &orders[cursor];
            let _ = order_tag;
            let attrs = dom.attrs(el).cloned().unwrap_or_default();
            let mut reordered: IndexMap<String, String> = IndexMap::new();
            let mut seen = std::collections::HashSet::new();
            for name in order_names {
                if let Some(value) = attrs.get(name) {
                    seen.insert(name.clone());
                    reordered.insert(name.clone(), value.clone());
                }
            }
            for (name, value) in attrs.iter() {
                if !seen.contains(name) {
                    reordered.insert(name.clone(), value.clone());
                }
            }
            if let Some(data) = dom.element_data_mut(el) {
                data.attrs = reordered;
            }
            cursor += 1;
        }
    }
}

// --------------------------------------------------------------------------
// Fragment unwrapping
// --------------------------------------------------------------------------

/// html5ever wraps fragment content into an `<html>` element (lxml fragment
/// parsing does not); move the html element's children up to the document
/// root and discard the wrapper. No-ops when there is no single html child.
fn unwrap_fragment_html(dom: &mut Dom) {
    let root = dom.root();
    let children: Vec<usize> = dom.children(root).cloned().unwrap_or_default();
    let element_children: Vec<usize> = children
        .into_iter()
        .filter(|&c| dom.is_element(c))
        .collect();
    if element_children.len() == 1 && dom.tag(element_children[0]) == Some("html") {
        let html_el = element_children[0];
        dom.move_all_children(html_el, root);
        dom.unlink(html_el);
    }
}

// --------------------------------------------------------------------------
// Serialization (lxml HTML/XML serializer shapes)
// --------------------------------------------------------------------------

/// HTML void elements: lxml 5.3 `defs.empty_tags`; they are serialized
/// without an end tag (`<br>`, not `<br/>` nor `</br>`).
const VOID_TAGS: &[&str] = &[
    "area", "base", "basefont", "br", "col", "frame", "hr", "img", "input", "isindex", "link",
    "meta", "param", "source", "track",
];

fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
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

/// Serialize `root` (an element) like `lxml.html.tostring(root, method=...)`.
/// The root's own tail is not part of the output; none of the ported helpers
/// serialize an element carrying a tail.
pub fn serialize(dom: &Dom, root: usize, method: &str) -> String {
    let xml = method == "xml";
    let mut out = String::new();
    serialize_node(dom, root, xml, &mut out);
    out
}

fn serialize_node(dom: &Dom, id: usize, xml: bool, out: &mut String) {
    match dom.kind(id) {
        Some(NodeKind::Text(text)) => out.push_str(&escape_text(text)),
        Some(NodeKind::Comment(comment)) => {
            let _ = write!(out, "<!--{comment}-->");
        }
        Some(NodeKind::ProcessingInstruction(data)) => {
            let _ = write!(out, "<?{data}>");
        }
        Some(NodeKind::Element(data)) => {
            let _ = write!(out, "<{}", data.tag);
            for (name, value) in data.attrs.iter() {
                let _ = write!(out, " {}=\"{}\"", name, escape_attr(value));
            }
            let is_void = !xml && VOID_TAGS.contains(&data.tag.as_str());
            let children = dom.children(id).cloned().unwrap_or_default();
            let has_content = !children.is_empty();
            if xml && !has_content {
                let _ = write!(out, "/>");
                return;
            }
            out.push('>');
            if is_void {
                return;
            }
            for child in children {
                match dom.kind(child) {
                    // Raw text inside <script>/<style>; escaped everywhere else.
                    Some(NodeKind::Text(text)) if data.tag == "script" || data.tag == "style" => {
                        out.push_str(text);
                    }
                    _ => serialize_node(dom, child, xml, out),
                }
            }
            let _ = write!(out, "</{}>", data.tag);
        }
        _ => {
            // Document root: serialize the children only.
            for &child in dom.children_slice(id).iter() {
                serialize_node(dom, child, xml, out);
            }
        }
    }
}
