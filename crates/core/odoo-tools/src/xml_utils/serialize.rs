//! lxml-style serialization (`etree.tostring`) of [`XmlNode`] trees.
//!
//! `etree.tostring(node, encoding='unicode')`:
//! - text escapes `&`, `<`, `>`; attribute values also escape `"`;
//! - an element with no child and no text serializes self-closing (`<a/>`),
//!   an element carrying an explicit empty text as `<a></a>`;
//! - comments serialize as `<!--text-->`, PIs as `<?target value?>`;
//! - no XML declaration.
//!
//! Namespaces: prefixes are resolved from the in-scope declarations (like
//! lxml), re-declared on the serialized subtree root when needed, and
//! generated (`ns0`, `ns1`, ...) when the tree declares none. When
//! serializing a subtree, the ancestor declarations are re-emitted on the
//! first element, like lxml does.
//!
//! `pretty_print=True` is emulated the way lxml does it: whitespace is only
//! added inside elements that contain children but no (meaningful) text,
//! two spaces per level. It mutates nothing: the indentation is computed
//! during serialization.

use std::collections::HashMap;
use std::fmt::Write as _;

use odoo::prelude::*;

use super::tree::XmlNode;
use sxd_document::dom;

/// `etree.tostring(node, encoding='unicode')` — serialize a node and its
/// subtree (without its tail).
pub fn tostring<'d>(node: &XmlNode<'d>) -> OdooResult<String> {
    let mut out = String::new();
    match *node {
        XmlNode::Element(e) => {
            let mut scope = Scope::default();
            write_element(&e, 0, false, &mut scope, &mut out)?;
        }
        XmlNode::Text(t) => out.push_str(&escape_text(t.text())),
        XmlNode::Comment(c) => {
            let _ = write!(out, "<!--{}-->", c.text());
        }
        XmlNode::ProcessingInstruction(pi) => write_pi(&pi, &mut out),
    }
    Ok(out)
}

/// `etree.tostring(node, encoding='unicode', pretty_print=True)`.
pub fn tostring_pretty<'d>(node: &XmlNode<'d>) -> OdooResult<String> {
    let mut out = String::new();
    match *node {
        XmlNode::Element(e) => {
            let mut scope = Scope::default();
            write_element(&e, 0, true, &mut scope, &mut out)?;
        }
        other => return tostring(&other),
    }
    Ok(out)
}

/// `etree.tostring(node, encoding='unicode', with_tail=True)` (lxml's
/// tostring includes the tail by default; `tostring`/`tostring_pretty` above
/// match the call sites in the ported code, which don't need it).
pub fn tostring_with_tail<'d>(node: &XmlNode<'d>) -> OdooResult<String> {
    let mut out = tostring(node)?;
    if let Some(tail) = node.tail() {
        out.push_str(&escape_text(&tail));
    }
    Ok(out)
}

fn write_pi<'d>(pi: &dom::ProcessingInstruction<'d>, out: &mut String) {
    match pi.value() {
        Some(value) => {
            let _ = write!(out, "<?{} {}?>", pi.target(), value);
        }
        None => {
            let _ = write!(out, "<?{}?>", pi.target());
        }
    }
}

/// The prefix declarations emitted so far while serializing.
#[derive(Default)]
struct Scope {
    /// namespace uri -> output prefix (only the declarations already emitted)
    prefixes: HashMap<String, String>,
    /// the default namespace currently in scope
    default_ns: Option<String>,
}

impl Scope {
    /// The output prefix for `uri`, declaring it on the current element if it
    /// is not in scope yet. New declarations are remembered so the caller can
    /// emit the `xmlns:...` attributes and undo them after the element.
    fn prefix_for<'d>(
        &mut self,
        element: &dom::Element<'d>,
        uri: &str,
        added: &mut Vec<(String, String)>,
    ) -> String {
        if let Some(prefix) = self.prefixes.get(uri) {
            return prefix.clone();
        }
        // reuse the in-scope prefix when free (lxml re-declares ancestors'
        // prefixes on the root of a serialized subtree), generate one otherwise
        let mut prefix = element
            .prefix_for_namespace_uri(uri, element.preferred_prefix())
            .unwrap_or("")
            .to_string();
        if prefix.is_empty() || self.prefixes.values().any(|p| p == &prefix) {
            let mut i = 0;
            loop {
                prefix = format!("ns{i}");
                if !self.prefixes.values().any(|p| p == &prefix) {
                    break;
                }
                i += 1;
            }
        }
        self.prefixes.insert(uri.to_string(), prefix.clone());
        added.push((prefix.clone(), uri.to_string()));
        prefix
    }
}

/// The declarations added by one element, to undo when leaving it.
struct ElementScope {
    added: Vec<(String, String)>,
    previous_default: Option<String>,
}

impl ElementScope {
    fn undo(self, scope: &mut Scope) {
        for (_prefix, uri) in self.added {
            scope.prefixes.remove(&uri);
        }
        scope.default_ns = self.previous_default;
    }
}

fn write_element<'d>(
    element: &dom::Element<'d>,
    level: usize,
    pretty: bool,
    scope: &mut Scope,
    out: &mut String,
) -> OdooResult<()> {
    let mut element_scope = ElementScope {
        added: Vec::new(),
        previous_default: scope.default_ns.clone(),
    };

    let name = element.name();
    let tag = match name.namespace_uri() {
        Some(uri) => format!(
            "{}:{}",
            scope.prefix_for(element, uri, &mut element_scope.added),
            name.local_part()
        ),
        None => name.local_part().to_string(),
    };

    // open tag (the parent writes the newline+indent before each child)
    let indent_inner = "  ".repeat(level + 1);
    let indent_close = "  ".repeat(level);
    let _ = write!(out, "<{tag}");

    let own_default_ns = element.default_namespace_uri();
    let default_changed = match (own_default_ns, &scope.default_ns) {
        (Some(uri), Some(previous)) => uri != previous.as_str(),
        (Some(_), None) => true,
        (None, _) => false,
    };
    if default_changed {
        if let Some(uri) = own_default_ns {
            let _ = write!(out, " xmlns=\"{uri}\"");
        }
        // (an empty own default namespace is not representable in sxd)
    }

    for attr in element.attributes() {
        let attr_name = attr.name();
        match attr_name.namespace_uri() {
            Some(uri) => {
                let prefix = scope.prefix_for(element, uri, &mut element_scope.added);
                let _ = write!(
                    out,
                    " {}:{}=\"{}\"",
                    prefix,
                    attr_name.local_part(),
                    escape_attribute(attr.value())
                );
            }
            None => {
                let _ = write!(out, " {}=\"{}\"", attr_name.local_part(), escape_attribute(attr.value()));
            }
        }
    }
    for (prefix, uri) in &element_scope.added {
        let _ = write!(out, " xmlns:{prefix}=\"{uri}\"");
    }
    if default_changed {
        scope.default_ns = own_default_ns.map(|s| s.to_string());
    }

    let children = element.children();
    let leading_text = leading_text_of(element);
    if children.is_empty() {
        match leading_text {
            Some(text) => {
                // explicit (possibly empty) text -> <a>...</a>
                let _ = write!(out, ">{}</{tag}>", escape_text(&text));
            }
            None => out.push_str("/>"),
        }
        element_scope.undo(scope);
        return Ok(());
    }

    let has_meaningful_text = leading_text
        .map(|t| t.chars().any(|c| !c.is_whitespace()))
        .unwrap_or(false);
    let indent_children = pretty && !has_meaningful_text;
    out.push('>');
    for child in children {
        match child {
            dom::ChildOfElement::Text(t) => {
                // in pretty mode whitespace-only text is indentation left over
                // from a previous serialization; skip it
                if !indent_children || t.text().chars().any(|c| !c.is_whitespace()) {
                    out.push_str(&escape_text(t.text()));
                }
            }
            dom::ChildOfElement::Element(e) => {
                if indent_children {
                    let _ = write!(out, "\n{indent_inner}");
                }
                write_element(&e, level + 1, pretty, scope, out)?;
            }
            dom::ChildOfElement::Comment(c) => {
                if indent_children {
                    let _ = write!(out, "\n{indent_inner}");
                }
                let _ = write!(out, "<!--{}-->", c.text());
            }
            dom::ChildOfElement::ProcessingInstruction(pi) => {
                if indent_children {
                    let _ = write!(out, "\n{indent_inner}");
                }
                write_pi(&pi, out);
            }
        }
    }
    if indent_children {
        let _ = write!(out, "\n{indent_close}");
    }
    let _ = write!(out, "</{tag}>");
    element_scope.undo(scope);
    Ok(())
}

/// The leading text of an element (`None` when there is no text child).
fn leading_text_of<'d>(element: &dom::Element<'d>) -> Option<String> {
    let mut result: Option<String> = None;
    for child in element.children() {
        match child {
            dom::ChildOfElement::Text(t) => {
                result.get_or_insert_with(String::new).push_str(t.text());
            }
            _ => break,
        }
    }
    result
}

/// lxml escapes text as `&amp;`, `&lt;`, `&gt;`.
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

/// lxml escapes attribute values as `&amp;`, `&lt;`, `&gt;`, `&quot;`.
fn escape_attribute(text: &str) -> String {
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

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml_utils::tree::XmlTree;

    #[test]
    fn tostring_roundtrip() {
        let tree = XmlTree::parse_str(
            r#"<form string="X"><field name="a"/><note>a &lt; b &amp; c</note><!-- c1 --></form>"#,
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(
            tostring(&root).unwrap(),
            r#"<form string="X"><field name="a"/><note>a &lt; b &amp; c</note><!-- c1 --></form>"#
        );
    }

    #[test]
    fn tostring_escapes_attribute_quotes() {
        let tree = XmlTree::parse_str(r#"<a title='He said "hi" &amp; left'/>"#).unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(tostring(&root).unwrap(), "<a title=\"He said &quot;hi&quot; &amp; left\"/>");
    }

    #[test]
    fn tostring_pi() {
        let tree = XmlTree::parse_str("<a><?render stuff?>x</a>").unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(tostring(&root).unwrap(), "<a><?render stuff?>x</a>");
    }

    #[test]
    fn tostring_subtree() {
        let tree = XmlTree::parse_str("<a><b><c/>t</b>z</a>").unwrap();
        let root = tree.root_element().unwrap();
        let b = root.element_children()[0];
        assert_eq!(tostring(&b).unwrap(), "<b><c/>t</b>");
    }

    #[test]
    fn tostring_mixed_content_order() {
        let tree = XmlTree::parse_str("<a>t1<b/>t2<!--k-->t3</a>").unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(tostring(&root).unwrap(), "<a>t1<b/>t2<!--k-->t3</a>");
    }

    #[test]
    fn pretty_print() {
        let tree = XmlTree::parse_str("<a><b><c/></b><d/></a>").unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(
            tostring_pretty(&root).unwrap(),
            "<a>\n  <b>\n    <c/>\n  </b>\n  <d/>\n</a>"
        );
    }

    #[test]
    fn pretty_print_keeps_text_elements() {
        // elements with text are not indented themselves, but their parents
        // still get the whitespace treatment
        let tree = XmlTree::parse_str("<a><b>text<c/></b></a>").unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(tostring_pretty(&root).unwrap(), "<a>\n  <b>text<c/></b>\n</a>");
    }

    #[test]
    fn namespaces() {
        let tree = XmlTree::parse_str(
            "<root xmlns:ns='urn:x'><ns:a ns:b='1'/><plain/></root>",
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let out = tostring(&root).unwrap();
        assert!(out.contains("<ns:a"), "got {out}");
        assert!(out.contains("xmlns:ns=\"urn:x\""), "got {out}");
        assert!(out.contains("<plain/>"), "got {out}");
    }
}
