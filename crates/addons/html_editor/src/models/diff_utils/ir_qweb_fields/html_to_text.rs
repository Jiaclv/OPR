//! Port of the `html_to_text` helpers of
//! `odoo/addons/html_editor/models/ir_qweb_fields.py:487-590` (unit
//! html_editor-mdl-diff_utils): convert HTML content with HTML-specified line
//! breaks (br, p, div, ...) into roughly equivalent textual content.
//!
//! The Python functions walk an lxml element; the port walks the
//! `odoo_tools::mail::Dom` arena tree (the HTML DOM of the odoo-tools crate,
//! parsed with html5ever — see [`element_from_html`] for the
//! `lxml.html.fromstring` stand-in).

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_tools::mail::Dom;
use regex::Regex;

/// `_PADDED_BLOCK` (ir_qweb_fields.py:530).
const PADDED_BLOCK: &[&str] = &["p", "h1", "h2", "h3", "h4", "h5", "h6"];
/// `_MISC_BLOCK` (ir_qweb_fields.py:532) —
/// https://developer.mozilla.org/en-US/docs/HTML/Block-level_elements minus p.
const MISC_BLOCK: &[&str] = &[
    "address", "article", "aside", "audio", "blockquote", "canvas", "dd", "dl",
    "div", "figcaption", "figure", "footer", "form", "header", "hgroup", "hr",
    "ol", "output", "pre", "section", "tfoot", "ul", "video",
];

/// The collapse-whitespace regex of `html_to_text`
/// (`r'[ \t\r\f]*\n[ \t\r\f]*'`).
static NEWLINE_WHITESPACE_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[ \t\r\f]*\n[ \t\r\f]*").unwrap());

/// `_collapse_whitespace(text)` (ir_qweb_fields.py:538): collapse sequences of
/// whitespace characters in ``text`` to a single space.
pub fn _collapse_whitespace(text: &str) -> String {
    static WHITESPACE_REGEX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s+").unwrap());
    WHITESPACE_REGEX.replace_all(text, " ").into_owned()
}

/// One item of the `output` list: a text piece (`str`) or a padding request
/// (`int`, the minimum number of newlines of padding).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputItem {
    Text(String),
    Padding(usize),
}

/// `_realize_padding(it)` (ir_qweb_fields.py:545): fold and convert padding
/// requests: integers in the output sequence are requests for at least n
/// newlines of padding. Runs thereof can be collapsed into the largest
/// requests and converted to newlines.
pub fn _realize_padding(items: Vec<OutputItem>) -> Vec<String> {
    let mut padding = 0usize;
    let mut result = Vec::new();
    for item in items {
        match item {
            OutputItem::Padding(size) => {
                padding = padding.max(size);
                continue;
            }
            OutputItem::Text(text) => {
                if padding > 0 {
                    result.push("\n".repeat(padding));
                    padding = 0;
                }
                result.push(text);
            }
        }
    }
    // leftover padding irrelevant as the output will be stripped
    result
}

/// `_wrap(element, output, wrapper='')` (ir_qweb_fields.py:564): recursively
/// extract text from ``element`` (via [`_element_to_text`]), and wrap it all
/// in ``wrapper``. Extracted text is added to ``output``.
///
/// The wrapper is a string or a padding request (`basestring | int`).
fn _wrap(dom: &Dom, element: usize, output: &mut Vec<OutputItem>, wrapper: OutputItem) {
    output.push(wrapper.clone());
    // if element.text: output.append(_collapse_whitespace(element.text))
    if let Some(text) = dom.text(element) {
        if !text.is_empty() {
            output.push(OutputItem::Text(_collapse_whitespace(&text)));
        }
    }
    // for child in element: _element_to_text(child, output)
    for child in dom.structure_children(element) {
        _element_to_text(dom, child, output);
    }
    output.push(wrapper);
}

/// `_element_to_text(e, output)` (ir_qweb_fields.py:578).
fn _element_to_text(dom: &Dom, element: usize, output: &mut Vec<OutputItem>) {
    let tag = dom.tag(element);
    if tag == Some("br") {
        output.push(OutputItem::Text("\n".to_string()));
    } else if tag.is_some_and(|tag| PADDED_BLOCK.contains(&tag)) {
        _wrap(dom, element, output, OutputItem::Padding(2));
    } else if tag.is_some_and(|tag| MISC_BLOCK.contains(&tag)) {
        _wrap(dom, element, output, OutputItem::Padding(1));
    } else {
        // inline
        _wrap(dom, element, output, OutputItem::Text(String::new()));
    }

    if let Some(tail) = dom.tail(element) {
        if !tail.is_empty() {
            output.push(OutputItem::Text(_collapse_whitespace(&tail)));
        }
    }
}

/// `lxml.html.fromstring(html)` for a single element: parse the fragment and
/// take its first element (the convention: the rendered field element crosses
/// the dynamic calls as its HTML serialization).
pub fn element_from_html(src: &str) -> OdooResult<(Dom, usize)> {
    let dom = Dom::parse_html(src, false);
    let root = dom.root();
    let element = dom
        .children(root)
        .and_then(|children| children.iter().copied().find(|&child| dom.is_element(child)));
    element
        .map(|element| (dom, element))
        .ok_or_else(|| OdooError::internal("the rendered field element is empty"))
}

/// `html_to_text(element)` (ir_qweb_fields.py:487): converts HTML content
/// with HTML-specified line breaks (br, p, div, ...) in roughly equivalent
/// textual content.
///
/// Used to replace and fixup the roundtripping of text and m2o: when using
/// libxml 2.8.0 (but not 2.9.1) and parsing IrQwebFieldHtml with
/// lxml.html.fromstring whitespace text nodes (text nodes composed *solely* of
/// whitespace) are stripped out with no recourse, and fundamentally relying on
/// newlines being in the text (e.g. inserted during user edition) is probably
/// poor form anyway.
///
/// -> this utility function collapses whitespace sequences and replaces
///    nodes by roughly corresponding linebreaks
///    * p are pre-and post-fixed by 2 newlines
///    * br are replaced by a single newline
///    * block-level elements not already mentioned are pre- and post-fixed by
///      a single newline
///
/// ought be somewhat similar (but much less high-tech) to aaronsw's
/// html2text. the latter produces full-blown markdown, our text -> html
/// converter only replaces newlines by `<br>` elements at this point so we're
/// reverting that, and a few more newline-ish elements in case the user tried
/// to add newlines/paragraphs into the text field
///
/// :param element: lxml.html content
/// :returns: corresponding pure-text output
///
/// The element crosses the dynamic calls as its HTML serialization (see
/// [`element_from_html`]).
pub fn html_to_text(element: &str) -> OdooResult<String> {
    let (dom, element) = element_from_html(element)?;

    // output is a list of str | int. Integers are padding requests (in minimum
    // number of newlines). When multiple padding requests, fold them into the
    // biggest one
    let mut output = Vec::new();
    _wrap(&dom, element, &mut output, OutputItem::Text(String::new()));

    // remove any leading or tailing whitespace, replace sequences of
    // (whitespace)\n(whitespace) by a single newline, where (whitespace) is a
    // non-newline whitespace in this case
    let joined: String = _realize_padding(output).concat();
    Ok(NEWLINE_WHITESPACE_REGEX
        .replace_all(joined.trim(), "\n")
        .into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The doctest-shaped cases of `html_to_text`
    /// (html_editor/tests/test_converter.py:96-114).
    #[test]
    fn test_html_to_text() {
        // html_to_text(E.div("foo\nbar", E.br(), "baz")) == "foo bar\nbaz"
        assert_eq!(html_to_text("<div>foo\nbar<br/>baz</div>").unwrap(), "foo bar\nbaz");
        // html_to_text(E.div(E.div(E.span("foo"), " bar"), "baz")) == "foo bar\nbaz"
        assert_eq!(
            html_to_text("<div><div><span>foo</span> bar</div>baz</div>").unwrap(),
            "foo bar\nbaz"
        );
    }

    /// `p` blocks get two newlines of padding, other block-level elements one
    /// (the docstring of the Python source).
    #[test]
    fn test_padding() {
        assert_eq!(html_to_text("<div><p>a</p><p>b</p></div>").unwrap(), "a\n\nb");
        assert_eq!(html_to_text("<div><ul><li>a</li></ul><p>b</p></div>").unwrap(), "a\n\nb");
        // a br is a single newline
        assert_eq!(html_to_text("<div>a<br/>b</div>").unwrap(), "a\nb");
    }

    /// `_collapse_whitespace` folds whitespace runs (ir_qweb_fields.py:538).
    #[test]
    fn test_collapse_whitespace() {
        assert_eq!(_collapse_whitespace("a \t\r\n b"), "a b");
        assert_eq!(_collapse_whitespace("ab"), "ab");
        assert_eq!(_collapse_whitespace(""), "");
    }

    /// `_realize_padding` folds runs of padding requests into the largest one
    /// (ir_qweb_fields.py:545).
    #[test]
    fn test_realize_padding() {
        assert_eq!(
            _realize_padding(vec![
                OutputItem::Text("a".into()),
                OutputItem::Padding(2),
                OutputItem::Padding(1),
                OutputItem::Text("b".into()),
            ]),
            vec!["a".to_string(), "\n\n".to_string(), "b".to_string()]
        );
        // no padding request: the items pass through
        assert_eq!(
            _realize_padding(vec![OutputItem::Text("a".into()), OutputItem::Text("b".into())]),
            vec!["a".to_string(), "b".to_string()]
        );
        // leftover padding is dropped (the output is stripped)
        assert_eq!(
            _realize_padding(vec![OutputItem::Text("a".into()), OutputItem::Padding(3)]),
            vec!["a".to_string()]
        );
    }

    /// A void/self-closing element and an empty element contribute nothing.
    #[test]
    fn test_empty_elements() {
        assert_eq!(html_to_text("<div><hr/><p></p>x</div>").unwrap(), "x");
        assert_eq!(html_to_text("").unwrap_err().to_string(), "the rendered field element is empty");
    }
}
