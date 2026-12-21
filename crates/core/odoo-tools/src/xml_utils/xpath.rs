//! XPath 1.0 evaluation over [`XmlNode`] trees, on top of `sxd-xpath`, with
//! the lxml extensions the Odoo code relies on:
//!
//! - the `hasclass(*classes)` function (registered globally on the Python
//!   side in `odoo/addons/base/models/ir_ui_view.py`) — true when the context
//!   node's `class` attribute contains *all* the given classes;
//! - `ETXPath`'s `{namespace-uri}tag` paths — rewritten to `prefix:tag` using
//!   the namespace map before evaluation.
//!
//! lxml's `etree.ETXPath(expr)(arch)` corresponds to
//! [`evaluate`]/[`xpath_elements`] with the arch element as context node:
//! absolute paths (`//field`) are evaluated from the document root, relative
//! paths (`field/x`) from the context node.

use std::collections::HashSet;

use odoo::prelude::*;

use sxd_document::QName;
use sxd_xpath::context::Evaluation;
use sxd_xpath::{Context, Factory, Value};
use sxd_xpath::{nodeset::Node as XPathNode, function};

use super::tree::XmlNode;

/// `hasclass(*classes)`: the context node has all the classes (odoo's
/// `_hasclass` in `ir_ui_view.py`).
struct HasClass;

impl function::Function for HasClass {
    fn evaluate<'c, 'd>(
        &self,
        context: &Evaluation<'c, 'd>,
        args: Vec<Value<'d>>,
    ) -> Result<Value<'d>, function::Error> {
        let classes = match context.node {
            XPathNode::Element(e) => {
                e.attribute_value(QName::new("class")).unwrap_or("").to_string()
            }
            _ => String::new(),
        };
        let tokens: HashSet<&str> = classes.split_whitespace().collect();
        for arg in args {
            let wanted = arg.into_string();
            if !tokens.contains(wanted.as_str()) {
                return Ok(Value::Boolean(false));
            }
        }
        Ok(Value::Boolean(true))
    }
}

/// Build an evaluation context with the given `[(prefix, uri)]` namespaces
/// and lxml's extension functions registered.
pub fn make_context<'d>(namespaces: &[(String, String)]) -> Context<'d> {
    let mut context = Context::new();
    context.set_function("hasclass", HasClass);
    for (prefix, uri) in namespaces {
        context.set_namespace(prefix, uri);
    }
    context
}

/// Rewrite lxml `ETXPath` `{uri}tag` paths into `prefix:tag` using the given
/// namespace map. Standard XPath is left untouched (a `{` is invalid XPath 1.0
/// so this never fires on regular expressions).
fn prepare_etxpath(expr: &str, namespaces: &[(String, String)]) -> String {
    if !expr.contains('{') {
        return expr.to_string();
    }
    let mut out = String::with_capacity(expr.len());
    let mut rest = expr;
    while let Some(start) = rest.find('{') {
        let Some(end_rel) = rest[start..].find('}') else {
            break;
        };
        let uri = &rest[start + 1..start + end_rel];
        out.push_str(&rest[..start]);
        let after = &rest[start + end_rel + 1..];
        let local_len = after
            .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' || c == '.'))
            .unwrap_or(after.len());
        let local = &after[..local_len];
        let prefix = namespaces
            .iter()
            .find(|(_, u)| u == uri)
            .map(|(p, _)| p.as_str())
            .unwrap_or("sxd-no-prefix");
        out.push_str(prefix);
        out.push(':');
        out.push_str(local);
        rest = &after[local_len..];
    }
    out.push_str(rest);
    out
}

/// Compile an XPath expression (`etree.ETXPath(expr)`) — parse errors are
/// reported distinctly from evaluation errors.
pub fn compile_xpath(
    expr: &str,
    namespaces: &[(String, String)],
) -> OdooResult<sxd_xpath::XPath> {
    let expr = prepare_etxpath(expr, namespaces);
    let factory = Factory::new();
    match factory
        .build(&expr)
        .map_err(|e| OdooError::internal(format!("Invalid XPath expression: {e}")))?
    {
        Some(compiled) => Ok(compiled),
        None => Err(OdooError::internal("empty XPath expression")),
    }
}

/// Evaluate an XPath expression with `node` as context node
/// (`etree.ETXPath(expr)(node)`). Returns the raw XPath value.
pub fn evaluate<'d>(
    node: XmlNode<'d>,
    expr: &str,
    namespaces: &[(String, String)],
) -> OdooResult<Value<'d>> {
    let compiled = compile_xpath(expr, namespaces)?;
    evaluate_compiled(&compiled, node, namespaces)
}

/// Evaluate a compiled XPath with `node` as context node.
pub fn evaluate_compiled<'d>(
    compiled: &sxd_xpath::XPath,
    node: XmlNode<'d>,
    namespaces: &[(String, String)],
) -> OdooResult<Value<'d>> {
    let context = make_context(namespaces);
    let context_node: XPathNode<'d> = match node {
        XmlNode::Element(e) => e.into(),
        XmlNode::Text(t) => t.into(),
        XmlNode::Comment(c) => c.into(),
        XmlNode::ProcessingInstruction(pi) => pi.into(),
    };
    compiled
        .evaluate(&context, context_node)
        .map_err(|e| OdooError::internal(format!("XPath evaluation failed: {e}")))
}

/// Evaluate an XPath and return the matching nodes in document order.
pub fn xpath_nodes<'d>(
    node: XmlNode<'d>,
    expr: &str,
    namespaces: &[(String, String)],
) -> OdooResult<Vec<XmlNode<'d>>> {
    match evaluate(node, expr, namespaces)? {
        Value::Nodeset(nodeset) => Ok(nodeset
            .document_order()
            .into_iter()
            .map(|n| match n {
                XPathNode::Root(_) | XPathNode::Attribute(_) | XPathNode::Namespace(_) => None,
                XPathNode::Element(e) => Some(XmlNode::Element(e)),
                XPathNode::Text(t) => Some(XmlNode::Text(t)),
                XPathNode::Comment(c) => Some(XmlNode::Comment(c)),
                XPathNode::ProcessingInstruction(pi) => Some(XmlNode::ProcessingInstruction(pi)),
            })
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default()),
        _ => Ok(Vec::new()),
    }
}

/// Evaluate an XPath and return the matching elements in document order
/// (non-element results — attributes, text — are filtered out, matching how
/// the ported code consumes the result).
pub fn xpath_elements<'d>(
    node: XmlNode<'d>,
    expr: &str,
    namespaces: &[(String, String)],
) -> OdooResult<Vec<XmlNode<'d>>> {
    Ok(xpath_nodes(node, expr, namespaces)?
        .into_iter()
        .filter(|n| n.is_element())
        .collect())
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml_utils::tree::XmlTree;

    fn ns(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(p, u)| (p.to_string(), u.to_string()))
            .collect()
    }

    #[test]
    fn basic_xpath() {
        let tree = XmlTree::parse_str("<form><field name='a'/><group><field name='b'/></group></form>")
            .unwrap();
        let root = tree.root_element().unwrap();
        let fields = xpath_elements(root, "//field[@name='b']", &[]).unwrap();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].get("name"), Some("b"));
        // relative path from the context node
        let group = xpath_elements(root, "//group", &[]).unwrap().remove(0);
        let inner = xpath_elements(group, "field", &[]).unwrap();
        assert_eq!(inner.len(), 1);
    }

    #[test]
    fn namespaces_in_xpath() {
        let tree = XmlTree::parse_str(
            "<root xmlns:t='urn:test'><t:item/><item/></root>",
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let found = xpath_elements(root, "//t:item", &ns(&[("t", "urn:test")])).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].local_name(), "item");
    }

    #[test]
    fn hasclass_matches_all_classes() {
        let tree = XmlTree::parse_str(
            "<div><p class='a b c'/><p class='a'/><p class='b a extra'/></div>",
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let found = xpath_elements(root, "//p[hasclass('a', 'b')]", &[]).unwrap();
        assert_eq!(found.len(), 2);
        let found = xpath_elements(root, "//p[hasclass('c')]", &[]).unwrap();
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn etxpath_clark_notation() {
        let namespaces = ns(&[("t", "urn:test")]);
        let tree = XmlTree::parse_str("<root xmlns:t='urn:test'><t:item/></root>").unwrap();
        let root = tree.root_element().unwrap();
        let found = xpath_elements(root, "//{urn:test}item", &namespaces).unwrap();
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn invalid_expression_is_error() {
        let tree = XmlTree::parse_str("<a/>").unwrap();
        let root = tree.root_element().unwrap();
        assert!(xpath_elements(root, "//[", &[]).is_err());
    }

    #[test]
    fn string_and_bool_values() {
        let tree = XmlTree::parse_str("<a x='1'>text</a>").unwrap();
        let root = tree.root_element().unwrap();
        assert_eq!(evaluate(root, "string(@x)", &[]).unwrap().into_string(), "1");
        assert!(evaluate(root, "@x = '1'", &[]).unwrap().boolean());
        assert_eq!(evaluate(root, "count(*)", &[]).unwrap().number(), 0.0);
    }
}
