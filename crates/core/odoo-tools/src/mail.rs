//! Port of `odoo/tools/mail.py` (unit: tools-e).
//!
//! HTML and email-address helpers (not mail sending). The lxml-based tree
//! operations are driven by the private [`dom::Dom`] (parsed with
//! `scraper`/html5ever, serialized like lxml); `email.utils.getaddresses`
//! (CPython) is ported in [`parseaddr`]; the `lxml_html_clean.Cleaner`
//! algorithm is ported in [`cleaner`].
//!
//! Known deviations are listed in `porting/status/tools-e.md`; the most
//! notable one is the HTML parser itself (html5ever vs libxml2 — e.g. bare
//! text is not wrapped into `<p>` on normalization).

#[path = "mail/dom.rs"]
pub mod dom;
#[path = "mail/cleaner.rs"]
pub(crate) mod cleaner;
#[path = "mail/parseaddr.rs"]
pub(crate) mod parseaddr;

pub use dom::{serialize as dom_serialize, Dom};

use std::collections::HashSet;
use std::fmt::Write as _;

use base64::Engine as _;
use html_escape::decode_html_entities;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

/// `email.utils.getaddresses` (CPython) with mail.py's non-strict behavior.
pub fn getaddresses(fieldvalues: &[&str]) -> Vec<(String, String)> {
    parseaddr::getaddresses(fieldvalues)
}

// ----------------------------------------------------------
// HTML Sanitizer
// ----------------------------------------------------------

/// `safe_attrs = defs.safe_attrs | frozenset([...])` (mail.py lines 68-87).
pub static SAFE_ATTRS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    cleaner::DEFS_SAFE_ATTRS
        .iter()
        .copied()
        .chain([
            "style",
            "data-o-mail-quote", "data-o-mail-quote-node", // quote detection
            "data-o-mail-full-composer", // body composed with the full composer
            "data-oe-model", "data-oe-id", "data-oe-field", "data-oe-type", "data-oe-expression",
            "data-oe-translation-source-sha", "data-oe-nodeid",
            "data-last-history-commits", "data-oe-protected", "data-embedded", "data-embedded-editable",
            "data-embedded-props", "data-oe-version",
            "data-oe-transient-content", "data-behavior-props", "data-prop-name", "data-width",
            "data-height", "data-scale-x", "data-scale-y", "data-x", "data-y", // legacy editor
            "data-oe-role", "data-oe-aria-label", "data-o-datetime",
            "data-publish", "data-id", "data-res_id", "data-interval", "data-member_id",
            "data-scroll-background-ratio", "data-view-id",
            "data-class", "data-mimetype", "data-original-src", "data-original-id", "data-gl-filter",
            "data-quality", "data-resize-width",
            "data-shape", "data-shape-colors", "data-file-name", "data-original-mimetype",
            "data-attachment-id", "data-format-mimetype",
            "data-ai-field", "data-ai-record-id",
            "data-heading-link-id",
            "data-mimetype-before-conversion",
            "data-language-id",
            "data-oe-zws-empty-inline",
            "data-bs-toggle", // support nav-tabs
            "data-icon",
        ])
        .collect()
});

/// `unsafe_attrs = ('data-tooltip-template', 'data-tooltip-info')`.
pub static UNSAFE_ATTRS: Lazy<Vec<&'static str>> =
    Lazy::new(|| vec!["data-tooltip-template", "data-tooltip-info"]);

/// `SANITIZE_TAGS`: the tag configuration of `html_sanitize(sanitize_tags=True)`.
/// `allow_tags = defs.tags | frozenset('article bdi section header footer
/// hgroup nav aside figure main'.split() + [etree.Comment])` — the Comment
/// pseudo-tag is handled by the cleaner's `comments` flag.
pub static SANITIZE_ALLOW_TAGS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    cleaner::DEFS_TAGS
        .iter()
        .copied()
        .chain(["article", "bdi", "section", "header", "footer", "hgroup", "nav", "aside", "figure", "main"])
        .collect()
});
pub static SANITIZE_KILL_TAGS: Lazy<Vec<&'static str>> = Lazy::new(|| {
    vec![
        "base", "embed", "frame", "head", "iframe", "link", "meta", "noscript", "object",
        "script", "style", "title",
    ]
});
pub static SANITIZE_REMOVE_TAGS: Lazy<Vec<&'static str>> = Lazy::new(|| vec!["html", "body"]);

/// `html_escape` stand-in: `odoo.tools.misc.html_escape` is
/// `markupsafe.escape`, whose exact semantics are replicated here
/// (`&`, `<`, `>`, `"`, `'`). For the integrator: switch call sites to
/// `odoo_tools::misc`'s `html_escape` once unit tools-a lands it.
pub(crate) fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// `_Cleaner._style_re` — handled in [`cleaner`].
///
/// The Odoo `_Cleaner` class itself (`strip_classes`, `sanitize_style`,
/// `conditional_comments`, `parse_style`) lives in [`cleaner::Cleaner`].

/// `tag_quote(el)`: decorate an element (and its context) with
/// `data-o-mail-quote` attributes so the mail reader can hide quoted parts.
pub fn tag_quote(dom: &mut Dom, el: usize) {
    let el_class = dom.attr(el, "class").unwrap_or("").to_string();
    let el_id = dom.attr(el, "id").unwrap_or("").to_string();

    // gmail or yahoo // # outlook, html // # msoffice
    if el_class.contains("gmail_extra")
        || (el_class.contains("SkyDrivePlaceholder") || el_class.contains("SkyDrivePlaceholder"))
    {
        if dom.tag(el) != Some("t") {
            dom.set_attr(el, "data-o-mail-quote", Some("1"));
        }
        if let Some(parent) = dom.parent(el) {
            if dom.tag(parent) != Some("t") {
                dom.set_attr(parent, "data-o-mail-quote-container", Some("1"));
            }
        }
    }

    // stopSpelling / yahoo_quoted
    if (dom.tag(el) == Some("hr")
        && (el_class.contains("stopSpelling") || el_id.contains("stopSpelling")))
        || el_class.contains("yahoo_quoted")
    {
        // Quote all elements after this one
        if dom.tag(el) != Some("t") {
            dom.set_attr(el, "data-o-mail-quote", Some("1"));
        }
        for sibling in dom.next_siblings(el) {
            dom.set_attr(sibling, "data-o-mail-quote", Some("1"));
        }
    }

    // odoo, gmail and outlook automatic signature wrapper
    let is_signature_wrapper = el_class.contains("odoo_signature_wrapper")
        // gmail
        || el_class.contains("gmail_signature")
        || el_id == "Signature"
        || dom.attr(el, "data-smartmail").is_some();
    let is_outlook_auto_message = el_id.contains("appendonsend");
    // gmail and outlook reply quote
    let is_outlook_reply_quote = el_id.contains("divRplyFwdMsg");
    let is_gmail_quote = el_class.contains("gmail_quote");
    let is_quote_wrapper = is_signature_wrapper || is_gmail_quote || is_outlook_reply_quote;
    if is_quote_wrapper && dom.tag(el) != Some("t") {
        dom.set_attr(el, "data-o-mail-quote-container", Some("1"));
        dom.set_attr(el, "data-o-mail-quote", Some("1"));
    }

    // outlook reply wrapper is preceded with <hr> and a div containing recipient info
    if is_outlook_reply_quote {
        let hr = dom.previous_sibling(el);
        let reply_quote = dom.next_sibling(el);
        if let Some(hr) = hr {
            if dom.tag(hr) == Some("hr") {
                dom.set_attr(hr, "data-o-mail-quote", Some("1"));
            }
        }
        if let Some(reply_quote) = reply_quote {
            if dom.tag(reply_quote) != Some("t") {
                dom.set_attr(reply_quote, "data-o-mail-quote-container", Some("1"));
                dom.set_attr(reply_quote, "data-o-mail-quote", Some("1"));
            }
        }
    }

    if is_outlook_auto_message && dom.tag(el) != Some("t") {
        let text = dom.text(el).unwrap_or_default();
        if text.trim().is_empty() {
            dom.set_attr(el, "data-o-mail-quote-container", Some("1"));
            dom.set_attr(el, "data-o-mail-quote", Some("1"));
        }
    }

    // html signature (-- <br />blah)
    let has_text = matches!(dom.text(el), Some(ref t) if !t.is_empty());
    if has_text
        && dom.find_element_child(el, "br").is_some()
        && SIGNATURE_BEGIN_RE.is_match(&dom.text(el).unwrap_or_default())
    {
        if dom.tag(el) != Some("t") {
            dom.set_attr(el, "data-o-mail-quote", Some("1"));
        }
        if let Some(parent) = dom.parent(el) {
            if dom.tag(parent) != Some("t") {
                dom.set_attr(parent, "data-o-mail-quote-container", Some("1"));
            }
        }
    }

    // text-based quotes (>, >>) and signatures (-- Signature)
    let has_quote_attr = dom.attr(el, "data-o-mail-quote").map(|v| !v.is_empty()).unwrap_or(false);
    if !has_quote_attr {
        tag_matching_regex_in_text(dom, el, &TEXT_COMPLETE_RE, &[("data-o-mail-quote", "1")]);
    }

    if dom.tag(el) == Some("blockquote") {
        // remove single node
        dom.set_attr(el, "data-o-mail-quote-node", Some("1"));
        dom.set_attr(el, "data-o-mail-quote", Some("1"));
    }
    if let Some(parent) = dom.parent(el) {
        let parent_has_quote_node =
            dom.attr(parent, "data-o-mail-quote-node").map(|v| !v.is_empty()).unwrap_or(false);
        if !parent_has_quote_node {
            let parent_quoted =
                dom.attr(parent, "data-o-mail-quote").map(|v| !v.is_empty()).unwrap_or(false);
            if parent_quoted && dom.tag(el) != Some("t") {
                dom.set_attr(el, "data-o-mail-quote", Some("1"));
            } else {
                let parent_is_container = dom
                    .attr(parent, "data-o-mail-quote-container")
                    .map(|v| !v.is_empty())
                    .unwrap_or(false);
                // only quoting the elements following the first quote in the
                // container avoids issues with repeated calls to html_normalize
                if parent_is_container {
                    if let Some(first_sibling_quote) = dom.find_child_with_attr(parent, "data-o-mail-quote") {
                        let siblings = dom.structure_children(parent);
                        if let (Some(quote_index), Some(element_index)) = (
                            siblings.iter().position(|&c| c == first_sibling_quote),
                            siblings.iter().position(|&c| c == el),
                        ) {
                            if quote_index < element_index && dom.tag(el) != Some("t") {
                                dom.set_attr(el, "data-o-mail-quote", Some("1"));
                            }
                        }
                    }
                }
            }
        }
    }
    if let Some(previous) = dom.previous_sibling(el) {
        let previous_quoted = dom.attr(previous, "data-o-mail-quote").map(|v| !v.is_empty()).unwrap_or(false);
        if previous_quoted
            && dom.text_content(el).trim().is_empty()
            && dom.tag(el) != Some("t")
        {
            dom.set_attr(el, "data-o-mail-quote", Some("1"));
        }
    }
}

/// `_tag_matching_regex_in_text(regex, node, tag='span', attrs=None)`: split
/// the leading text of `node` on `regex` matches, wrapping each match into a
/// new span carrying `attrs`. Each span's tail holds the text gap that
/// follows it (`node.text` keeps the text before the first match).
fn tag_matching_regex_in_text(dom: &mut Dom, node: usize, regex: &Regex, attrs: &[(&str, &str)]) {
    let text = dom.text(node).unwrap_or_default();
    let matches: Vec<(usize, usize)> = regex.find_iter(&text).map(|m| (m.start(), m.end())).collect();
    if matches.is_empty() {
        return;
    }
    let mut spans: Vec<(String, String, Vec<(String, String)>)> = Vec::new();
    for (i, (start, end)) in matches.iter().enumerate() {
        let span_text = text[*start..*end].to_string();
        let tail = text[*end..].to_string();
        // child_node.tail = text[idx:item.start()] — overwrite the previous
        // span tail with the gap between the matches (no-op for the first
        // span: its gap goes into node.text).
        spans.push((
            span_text,
            tail,
            attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        ));
        if i > 0 {
            let gap = text[matches[i - 1].1..*start].to_string();
            spans[i - 1].1 = gap;
        }
    }
    let pre_text = text[..matches[0].0].to_string();
    dom.replace_leading_text_with_spans(node, &pre_text, &spans);
}

static SIGNATURE_BEGIN_RE: Lazy<Regex> =
    // Python: r"((?:(?:^|\n)[-]{2}[\s]?$))" — `$` also matches just before a
    // trailing newline, spelled `(\n?\z)` here.
    Lazy::new(|| Regex::new(r"(?:(?:^|\n)[-]{2}[\s]?(?:\n?\z))").unwrap());
static TEXT_COMPLETE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"((?:\n[>]+[^\n\r]*)+|(?:(?:^|\n)[-]{2}[\s]?[\r\n]{1,2}[\s\S]+))").unwrap()
});

/// `fromstring(html_)`: mimics `lxml.html.fromstring`; returns the parsed
/// document plus a flag telling whether the input is a single body element.
///
/// `base_url`/`parser`/`**kw` of the Python signature are dropped (unused in
/// mail.py); `Buffer` inputs are not ported (callers decode first).
pub fn fromstring(html_: &str) -> OdooResult<(Dom, usize, bool)> {
    let is_full_html = LOOKS_LIKE_FULL_HTML_RE.is_match(html_);
    let mut dom = Dom::parse_html(html_, true);

    // Python raises `etree.ParserError("Document is empty")` on comment-only /
    // whitespace-only input; html5ever always builds html/head/body, so the
    // emptiness is checked on their content instead.
    let html_el = dom
        .structure_children(dom.root())
        .into_iter()
        .find(|&c| dom.is_element(c) && dom.tag(c) == Some("html"))
        .expect("html5ever always creates the html element");
    let parts: Vec<usize> = dom
        .structure_children(html_el)
        .into_iter()
        .filter(|&c| dom.is_element(c) && (dom.tag(c) == Some("head") || dom.tag(c) == Some("body")))
        .collect();
    if !parts.is_empty() && parts.iter().all(|&part| !part_has_content(&dom, part)) {
        return Err(OdooError::internal("Document is empty"));
    }

    if is_full_html {
        return Ok((dom, html_el, false));
    }

    // otherwise, lets parse it out...
    let mut bodies: Vec<usize> = dom
        .structure_children(html_el)
        .into_iter()
        .filter(|&c| dom.tag(c) == Some("body"))
        .collect();
    let body = if !bodies.is_empty() {
        let body = bodies.remove(0);
        if !bodies.is_empty() {
            // Somehow there are multiple bodies, which is bad, but just
            // smash them into one body
            for other_body in bodies {
                let other_text = dom.text(other_body).unwrap_or_default();
                if !other_text.is_empty() {
                    match dom.last_structure_child(body) {
                        Some(last) => {
                            let tail = dom.tail(last).unwrap_or_default();
                            dom.set_tail(last, Some(&format!("{tail}{other_text}")));
                        }
                        None => {
                            let text = dom.text(body).unwrap_or_default();
                            dom.set_text(body, Some(&format!("{text}{other_text}")));
                        }
                    }
                }
                // body.extend(other_body) — the tail is ignored, attributes too
                dom.move_structure_children(other_body, body);
                // other_body.drop_tree()
                dom.drop_tree(other_body);
            }
        }
        Some(body)
    } else {
        None
    };
    let heads: Vec<usize> = dom
        .structure_children(html_el)
        .into_iter()
        .filter(|&c| dom.tag(c) == Some("head") && part_has_content(&dom, c))
        .collect();
    if !heads.is_empty() {
        // Well, we have some sort of structure, so lets keep it all
        let head = heads[0];
        if heads.len() > 1 {
            for other_head in heads.into_iter().skip(1) {
                // head.extend(other_head); we don't care about text or tail
                dom.move_structure_children(other_head, head);
                dom.drop_tree(other_head);
            }
        }
        return Ok((dom, html_el, false));
    }
    let Some(body) = body else {
        return Ok((dom, html_el, false));
    };
    let structure_count = dom.structure_child_count(body);
    let body_text_blank = dom.text(body).map(|t| t.trim().is_empty()).unwrap_or(true);
    let last_tail_blank = dom
        .last_structure_child(body)
        .and_then(|last| dom.tail(last))
        .map(|t| t.trim().is_empty())
        .unwrap_or(true);
    if structure_count == 1 && body_text_blank && last_tail_blank {
        // The body has just one element, so it was probably a single
        // element passed in
        let single = dom.structure_children(body)[0];
        return Ok((dom, single, true));
    }
    // Now we have a body which represents a bunch of tags which have the
    // content that was passed in. We will create a fake container, which
    // is the body tag, except <body> implies too much structure.
    let contains_block = dom
        .descendants(body)
        .into_iter()
        .chain(std::iter::once(body))
        .any(|id| cleaner::BLOCK_TAGS.contains(dom.tag(id).unwrap_or("")));
    if contains_block {
        dom.set_tag(body, "div");
    } else {
        dom.set_tag(body, "span");
    }
    Ok((dom, body, false))
}

/// lxml only creates a head/body carrying content; an empty head/body (or
/// one holding only comments) counts as absent when the input was a fragment.
fn part_has_content(dom: &Dom, part: usize) -> bool {
    dom.structure_children(part).iter().any(|&c| dom.is_element(c))
        || dom.text(part).map(|t| !t.trim().is_empty()).unwrap_or(false)
}

static LOOKS_LIKE_FULL_HTML_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^\s*<(?:html|!doctype)").unwrap());

// html: remove encoding attribute inside tags (the Python regex has a
// lookahead the `regex` crate does not support; the char classes of the
// pattern make it redundant).
static REMOVE_ENCODING_ATTR: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(<[^<>]*\s)encoding=(["'][^"'<>]*?["']|[^\s\n\r<>]+)(\s[^<>]*|/)?>"#).unwrap());
// html: remove charset declarations from meta tags, the source is already decoded
static REMOVE_META_CHARSET: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?i)(<meta\b[^<>]*?)\bcharset\s*=\s*(?:"[^"<>]*"|'[^'<>]*'|[^\s"'<>;]+)"#).unwrap());
// On the specific case of Outlook desktop it adds unnecessary '<o:.*></o:.*>' tags
static REMOVE_OUTLOOK_TAGS: Lazy<Regex> = Lazy::new(|| Regex::new(r"</?o:[^<>\n]*?>").unwrap());
static FIX_EMPTY_COMMENTS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(<!-->|<!--->)").unwrap());

/// Normalize `src` for storage as an html field value.
///
/// The string is parsed as an html tag soup, made valid, then decorated for
/// "email quote" detection, and prepared for an optional filtering.
/// The filtering step (e.g. sanitization) should be performed by the
/// `filter_callback` function (to avoid multiple parsing operations, and
/// normalize the result).
///
/// The Python `filter_callback` receives a live `etree._Element` document;
/// here it receives the parsed [`Dom`] and the document node (the cleaner
/// mutates in place).
///
/// :param src: the html string to normalize
/// :param filter_callback: optional callable taking the parsed document, to
///     be called during normalization in order to filter the output document
/// :param output_method: defines the output method ('html' or 'xml')
pub fn html_normalize(
    src: Option<&str>,
    filter_callback: Option<&dyn Fn(&mut Dom, usize)>,
    output_method: &str,
) -> OdooResult<Option<String>> {
    let Some(src) = src else { return Ok(None) };
    if src.is_empty() {
        return Ok(Some(String::new()));
    }

    // html: remove encoding attribute inside tags
    let mut src = REMOVE_ENCODING_ATTR.replace_all(src, "").into_owned();
    // html: remove charset declarations from meta tags, the source is already decoded
    src = REMOVE_META_CHARSET.replace_all(&src, "${1}").into_owned();
    // On the specific case of Outlook desktop it adds unnecessary '<o:.*></o:.*>'
    // tags which are parsed in '<p></p>' which may alter the appearance
    // (eg. spacing) of the mail body
    src = REMOVE_OUTLOOK_TAGS.replace_all(&src, "").into_owned();
    src = src.replace("--!>", "-->");
    src = FIX_EMPTY_COMMENTS.replace_all(&src, "<!-- -->").into_owned();

    let (mut dom, mut doc, single_body_element) = match fromstring(&src) {
        Ok(result) => result,
        // HTML comment only string, whitespace only..
        Err(_) => return Ok(Some(String::new())),
    };

    // perform quote detection before cleaning and class removal
    for el in dom.iter_elements(doc) {
        tag_quote(&mut dom, el);
    }

    let mut serialized = dom::serialize(&dom, doc, output_method);
    serialized = serialized.replace("--!>", "-->");
    serialized = FIX_EMPTY_COMMENTS.replace_all(&serialized, "<!-- -->").into_owned();
    // doc = html.fromstring(serialized) (lxml.html.fromstring: same body
    // handling as mail.py's fromstring; the single-element flag is ignored)
    let (dom2, doc2, _single) = fromstring(&serialized)?;
    dom = dom2;
    doc = doc2;

    if let Some(filter_callback) = filter_callback {
        filter_callback(&mut dom, doc);
    }

    let mut src = dom::serialize(&dom, doc, output_method);

    if !single_body_element && src.starts_with("<div>") && src.ends_with("</div>") {
        // the <div></div> may come from 2 places
        // 1. the src is parsed as multiple body elements
        //    <div></div> wraps all elements.
        // 2. the src is parsed as not only body elements
        //    <html></html> wraps all elements.
        //    then the Cleaner as the filter_callback which has 'html' in its
        //    'remove_tags' will write <html></html> to <div></div> since it
        //    cannot directly drop the parent-most tag
        src = src[5..src.len() - 6].to_string();
    }

    // html considerations so real html content match database value
    src = src.replace('\u{a0}', "&nbsp;");

    Ok(Some(src))
}

/// Sanitize html. Returns `None` for `None` input (Python `False`/`None`);
/// an empty string is returned unchanged.
///
/// On a sanitization error with `silent=True` (the default in Python) the
/// `'Unknown error when sanitizing'` placeholder is returned; with
/// `silent=False` the error is raised. Parse errors never reach this point:
/// `html_normalize` translates "Document is empty" into an empty string.
#[allow(clippy::too_many_arguments)]
pub fn html_sanitize(
    src: Option<&str>,
    silent: bool,
    sanitize_tags: bool,
    sanitize_attributes: bool,
    sanitize_style: bool,
    sanitize_form: bool,
    sanitize_conditional_comments: bool,
    strip_style: bool,
    strip_classes: bool,
    output_method: &str,
) -> OdooResult<Option<String>> {
    if src.map(str::is_empty).unwrap_or(true) {
        return Ok(src.map(String::from));
    }

    let sanitize_handler = |dom: &mut Dom, doc: usize| {
        let mut allow_tags: Option<HashSet<String>> = None;
        let mut kill_tags: HashSet<String> = HashSet::new();
        let mut remove_tags: HashSet<String> = HashSet::new();
        if sanitize_tags {
            allow_tags = Some(SANITIZE_ALLOW_TAGS.iter().map(|s| s.to_string()).collect());
            kill_tags = SANITIZE_KILL_TAGS.iter().map(|s| s.to_string()).collect();
            remove_tags = SANITIZE_REMOVE_TAGS.iter().map(|s| s.to_string()).collect();
        }

        let safe_attrs: HashSet<String> = if sanitize_attributes {
            // We keep all attributes in order to keep "style"
            let current: HashSet<&str> = if strip_classes {
                SAFE_ATTRS.iter().copied().filter(|a| *a != "class").collect()
            } else {
                SAFE_ATTRS.iter().copied().collect()
            };
            current.into_iter().map(String::from).collect()
        } else {
            // safe_attrs_only=False: keep oe-data attributes + style
            HashSet::new()
        };

        let cleaner = cleaner::Cleaner {
            javascript: true,
            style: strip_style,             // True = remove style tags/attrs
            inline_style: strip_style,
            links: true,
            meta: true,
            page_structure: true,
            processing_instructions: false,
            embedded: true,
            frames: true,
            forms: sanitize_form, // True = remove form tags
            annoying_tags: true,
            kill_tags,
            remove_tags,
            allow_tags,
            safe_attrs_only: sanitize_attributes,
            safe_attrs,
            comments: false,
            conditional_comments: sanitize_conditional_comments,
            strip_classes,
            sanitize_style,
        };
        cleaner.call(dom, doc);
    };

    match html_normalize(src, Some(&sanitize_handler), output_method) {
        Ok(res) => Ok(res),
        Err(err) => {
            if !silent {
                return Err(err);
            }
            // Python first catches etree.ParserError ('<p>ParserError when
            // sanitizing</p>') — unreachable here, html_normalize already
            // translates empty documents — then any other error:
            log::warn!("unknown error obtained when sanitizing {:?}: {err}", src.unwrap_or(""));
            Ok(Some("<p>Unknown error when sanitizing</p>".to_string()))
        }
    }
}

// ----------------------------------------------------------
// lxml manipulation helpers
// ----------------------------------------------------------

/// Remove an lxml-like element, mutating its parent tree and preserving its
/// tail. `tail_separator` defaults to `'\n'` in Python.
pub fn lxml_remove_element_preserve_tail(dom: &mut Dom, element: usize, tail_separator: &str) -> bool {
    let Some(parent_element) = dom.parent(element) else {
        return false;
    };
    // combine element tail with sibling tail or parent text
    // this is safe as both are escaped xml text and will again be serialized as such
    if let Some(element_tail) = dom.tail(element) {
        let tail = element_tail.trim();
        if !tail.is_empty() {
            if let Some(previous_sibling) = dom.previous_sibling(element) {
                let previous_tail = dom.tail(previous_sibling).unwrap_or_default();
                dom.set_tail(previous_sibling, Some(&format!("{previous_tail}{tail_separator}{tail}")));
            } else {
                let parent_text = dom.text(parent_element).unwrap_or_default();
                dom.set_text(parent_element, Some(&format!("{parent_text}{tail_separator}{tail}")));
            }
        }
    }
    dom.remove_with_tail(element);
    true
}

// ----------------------------------------------------------
// HTML/Text management
// ----------------------------------------------------------

pub const URL_SKIP_PROTOCOL_REGEX: &str = r"mailto:|tel:|sms:";
pub const URL_REGEX: &str = r#"(\bhref=['"](?!mailto:|tel:|sms:)([^'"]+)['"])"#;
/// Defines what characters can be inside a URL.
pub const TEXT_URL_ALLOWED_GROUP: &str = r"[\w@:%+&~#=/-]|[.,][^\s](?!$)";
pub const TEXT_URL_REGEX: &str = "https?://(?:[\\w@:%+&~#=/-]|[.,][^\\s](?!$))+\
                                  (?:\\?(?:[^\\s.,]|[.,][^\\s](?!$))+)?";
pub const HTML_TAG_URL_REGEX: &str = r#"(\bhref=['"](?!mailto:|tel:|sms:)([^'"]+)['"])([^<>]*>([^<>]+)<\/)?"#;

static HTML_TAGS_REGEX_COMPILED: Lazy<Regex> = Lazy::new(|| Regex::new("<.*?>").unwrap());
static HTML_NEWLINES_REGEX_COMPILED: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"<(div|p|br|tr)[^>]*>|\n").unwrap());
/// Python exposes `HTML_TAGS_REGEX` / `HTML_NEWLINES_REGEX` as compiled
/// patterns; they are re-exported here under their Python names.
pub static HTML_TAGS_REGEX: Lazy<Regex> = Lazy::new(|| Regex::new("<.*?>").unwrap());
pub static HTML_NEWLINES_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"<(div|p|br|tr)[^>]*>|\n").unwrap());

/// `validate_url`: prepend the scheme when it is not a web/ftp one.
///
/// The Python uses `urls.url_parse` (werkzeug, unit tools-?); the `url` crate
/// is used here because the other unit's module is not available to this one.
pub fn validate_url(url: &str) -> String {
    let scheme = url::Url::parse(url).ok().map(|parsed| parsed.scheme().to_string());
    if !matches!(scheme.as_deref(), Some("http") | Some("https") | Some("ftp") | Some("ftps")) {
        return format!("http://{url}");
    }
    url.to_string()
}

/// Check if a html content is empty. If there are only formatting tags with
/// style attributes or a void content return true. Famous use case if a
/// `'<p style="..."><br></p>'` added by some web editor.
///
/// :param html_content: html content, coming from example from an HTML field
/// :returns: true if no content found or if containing only void formatting tags
pub fn is_html_empty(html_content: Option<&str>) -> bool {
    let Some(html_content) = html_content else { return true };
    if html_content.is_empty() {
        return true;
    }
    static ICON_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(
            r#"<\s*(i|span)\b(\s+[A-Za-z_-][A-Za-z0-9-_]*(\s*=\s*['"][^"']*['"])?)*\s*\bclass\s*=\s*["'][^"']*\b(fa|fab|fad|far|oi)\b"#,
        )
        .unwrap()
    });
    static TAG_RE: Lazy<Regex> = Lazy::new(|| {
        Regex::new(
            r#"<\s*/?(?:p|div|section|span|br|b|i|font)\b(?:(\s+[A-Za-z_-][A-Za-z0-9-_]*(\s*=\s*['"][^"']*['"]))*)(?:\s*>|\s*/\s*>)"#,
        )
        .unwrap()
    });
    let stripped = TAG_RE.replace_all(html_content, "");
    let text_content = decode_html_entities(&stripped);
    text_content.trim().is_empty() && !ICON_RE.is_match(html_content)
}

/// Core URL pattern of `html_keep_url` without the lookarounds (the `regex`
/// crate has none); the `(?<!["'])` lookbehind and the
/// `(?!...["']|...</a>)` lookahead are validated manually in
/// [`link_boundary_ok`].
static LINK_TAGS_CORE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"(?:ftp|https?)://(?:\w+:?\w*@)?[^\s<"']+(?::[0-9]+)?"#).unwrap());

fn link_boundary_ok(text: &str, start: usize, end: usize) -> bool {
    // (?<!["'])
    if start > 0 {
        let prev = text[..start].chars().next_back().unwrap();
        if prev == '"' || prev == '\'' {
            return false;
        }
    }
    // (?![^\s<"']*["']|[^\s<"']*</a>)
    let rest = &text[end..];
    let mut k = 0;
    for c in rest.chars() {
        if c.is_whitespace() || c == '<' || c == '"' || c == '\'' {
            break;
        }
        k += c.len_utf8();
    }
    let after = &rest[k..];
    if after.starts_with('"') || after.starts_with('\'') {
        return false;
    }
    if after.starts_with("</a>") {
        return false;
    }
    true
}

/// Transform the url into clickable link with `<a/>` tag.
pub fn html_keep_url(text: &str) -> String {
    let mut idx = 0;
    let mut final_str = String::new();
    let mut scan = 0;
    while let Some(item) = LINK_TAGS_CORE.find_at(text, scan) {
        if link_boundary_ok(text, item.start(), item.end()) {
            final_str.push_str(&text[idx..item.start()]);
            let url = item.as_str();
            final_str.push_str(&create_link(url, url));
            idx = item.end();
            scan = item.end();
        } else {
            // the engine retries the match at the next position
            let advance = text[item.start()..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            scan = item.start() + advance;
        }
    }
    final_str.push_str(&text[idx..]);
    final_str
}

/// Replace every ``<a>`` by its text content followed by its target.
///
/// ``<a href="https://odoo.com">Odoo</a>`` becomes ``Odoo (https://odoo.com)``.
///
/// Intended for content displayed inertly (e.g. sandboxed previews of files
/// uploaded by users). The Markup-vs-str return type distinction of Python is
/// dropped: a `String` is always returned.
pub fn html_remove_links(body: Option<&str>) -> Option<String> {
    let body = body?;
    if body.trim().is_empty() {
        return Some(body.to_string());
    }
    let mut dom = Dom::parse_html(body, false);
    // root = html.fragment_fromstring(body, create_parent='div')
    let root = dom.append_element(dom.root(), "div");
    dom.move_all_children_except(dom.root(), root, root);
    for link in dom.iter_elements_tagged(root, "a") {
        let href = dom.attr(link, "href").unwrap_or("").trim().to_string();
        if !href.is_empty() && !href.starts_with('#') {
            let tail = dom.tail(link).unwrap_or_default();
            dom.set_tail(link, Some(&format!(" ({href}){tail}")));
        }
        // link.drop_tag()
        dom.drop_tag(link);
    }
    let result = dom::serialize(&dom, root, "html");
    Some(result[5..result.len() - 6].to_string())
}

/// Remove all elements matching some xpath.
///
/// Only a practical XPath subset is supported (see [`xpath_select`]);
/// anything else is a `todo!()`.
pub fn html_remove_xpath(body: &str, xpath_expression: &str) -> String {
    let mut dom = Dom::parse_html(body, false);
    let parsed_body_root = dom.append_element(dom.root(), "div");
    dom.move_all_children_except(dom.root(), parsed_body_root, parsed_body_root);
    let xpath_elements = xpath_select(&dom, parsed_body_root, xpath_expression);
    for element in xpath_elements {
        if element != parsed_body_root {
            lxml_remove_element_preserve_tail(&mut dom, element, "\n");
        }
    }
    // if the input body was already a single node with no trailing string,
    // avoid adding wrapper div
    let root_children = dom.structure_children(parsed_body_root);
    let mut parsed_body_root = parsed_body_root;
    if root_children.len() == 1 && dom.tail(root_children[0]).is_none() {
        parsed_body_root = root_children[0];
    }
    dom::serialize(&dom, parsed_body_root, "html")
}

/// Minimal XPath subset for `html_remove_xpath`:
/// alternatives `//tag`, `.//tag`, `tag`, with `*` or a tag name and at most
/// one predicate among `[@attr]`, `[@attr="v"]`, `[@attr='v']` and
/// `hasclass('a'[, 'b'...])` (lxml's HTML `hasclass` extension). Matches are
/// returned in document order like an XPath node-set.
fn xpath_select(dom: &Dom, root: usize, expression: &str) -> Vec<usize> {
    let mut matched: HashSet<usize> = HashSet::new();
    for alternative in expression.split('|') {
        let alternative = alternative.trim();
        match xpath_select_one(dom, root, alternative) {
            Some(nodes) => matched.extend(nodes),
            None => todo!(
                "TODO(port): mail.py:591 html_remove_xpath supports only a subset of XPath \
                 (//tag | .//tag | tag, '*', [@attr], [@attr=\"v\"], hasclass('c')); got {alternative:?}"
            ),
        }
    }
    if matched.is_empty() {
        return Vec::new();
    }
    // XPath node-set semantics: document order, no duplicates.
    let mut result = Vec::new();
    for el in dom.iter_elements(root) {
        if matched.contains(&el) {
            result.push(el);
        }
    }
    result
}

#[derive(Clone, Copy, PartialEq)]
enum XPathAxis {
    /// `//tag`: root included, all descendants.
    DescendantOrSelf,
    /// `.//tag`: all descendants.
    Descendant,
    /// `tag`: direct children.
    Child,
}

fn xpath_select_one(dom: &Dom, root: usize, expression: &str) -> Option<Vec<usize>> {
    let mut rest = expression;
    let axis = if let Some(stripped) = rest.strip_prefix("//") {
        rest = stripped;
        XPathAxis::DescendantOrSelf
    } else if let Some(stripped) = rest.strip_prefix(".//") {
        rest = stripped;
        XPathAxis::Descendant
    } else {
        XPathAxis::Child
    };
    // node test
    let (node_test, predicate) = match rest.find('[') {
        Some(open) => {
            let close = rest.rfind(']')?;
            if close < open {
                return None;
            }
            (&rest[..open], Some(&rest[open + 1..close]))
        }
        None => (rest, None),
    };
    let matches_name = |id: usize| -> bool {
        match node_test {
            "*" => true,
            name => dom.tag(id) == Some(name),
        }
    };
    let node_test_non_wildcard = if node_test == "*" { None } else { Some(node_test) };
    let matches_predicate = |id: usize| -> bool {
        match predicate {
            None => true,
            Some(pred) => {
                let pred = pred.trim();
                if let Some(attr_test) = pred.strip_prefix('@') {
                    // @attr or @attr="value" / @attr='value'
                    return match attr_test.split_once('=') {
                        Some((name, value)) => {
                            let name = name.trim();
                            let value = value.trim();
                            let value = value
                                .strip_prefix('"')
                                .and_then(|v| v.strip_suffix('"'))
                                .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
                                .unwrap_or(value);
                            dom.attr(id, name) == Some(value)
                        }
                        None => dom.attr(id, attr_test.trim()).is_some(),
                    };
                }
                if let Some(args_str) = pred.strip_prefix("hasclass") {
                    // hasclass('a', "b"): every class must be present
                    let args_str = args_str.trim();
                    let Some(inner) = args_str.strip_prefix('(').and_then(|s| s.strip_suffix(')')) else {
                        return false;
                    };
                    let classes: Vec<String> = inner
                        .split(',')
                        .map(|arg| {
                            let arg = arg.trim();
                            arg.strip_prefix('\'')
                                .and_then(|s| s.strip_suffix('\''))
                                .or_else(|| arg.strip_prefix('"').and_then(|s| s.strip_suffix('"')))
                                .unwrap_or(arg)
                                .to_string()
                        })
                        .collect();
                    if classes.is_empty() {
                        return false;
                    }
                    let element_classes: Vec<&str> =
                        dom.attr(id, "class").unwrap_or("").split_ascii_whitespace().collect();
                    return classes.iter().all(|class| element_classes.contains(&class.as_str()));
                }
                false
            }
        }
    };
    let mut nodes = Vec::new();
    match axis {
        XPathAxis::Child => {
            for child in dom.structure_children(root) {
                if dom.is_element(child) && matches_name(child) && matches_predicate(child) {
                    nodes.push(child);
                }
            }
        }
        XPathAxis::Descendant => {
            for el in dom.find_descendants_tagged_or_all(root, node_test_non_wildcard) {
                if matches_predicate(el) {
                    nodes.push(el);
                }
            }
        }
        XPathAxis::DescendantOrSelf => {
            if dom.is_element(root) && matches_name(root) && matches_predicate(root) {
                nodes.push(root);
            }
            for el in dom.find_descendants_tagged_or_all(root, node_test_non_wildcard) {
                if matches_predicate(el) {
                    nodes.push(el);
                }
            }
        }
    }
    Some(nodes)
}

/// Returns unformatted text after removing html tags and excessive whitespace
/// from a string. Passed strings will first be sanitized.
///
/// Python skips the sanitization when the input is a `markupsafe.Markup`
/// (already trusted); the Rust port has no Markup type and always sanitizes.
pub fn html_to_inner_content(html: Option<&str>) -> String {
    if is_html_empty(html) {
        return String::new();
    }
    let html = html.expect("is_html_empty returned false");
    let sanitized = html_sanitize(Some(html), true, true, false, false, true, true, false, false, "html")
        .ok()
        .flatten()
        .unwrap_or_default();
    let processed = HTML_NEWLINES_REGEX_COMPILED.replace_all(&sanitized, " ");
    let processed = HTML_TAGS_REGEX_COMPILED.replace_all(&processed, "");
    let processed = Regex::new(r" {2,}|\t").unwrap().replace_all(&processed, " ");
    let processed = processed.replace('\u{a0}', " ");
    let processed = decode_html_entities(&processed);
    processed.trim().to_string()
}

/// `create_link(url, label)`.
pub fn create_link(url: &str, label: &str) -> String {
    format!("<a href=\"{url}\" target=\"_blank\" rel=\"noreferrer noopener\">{label}</a>")
}

/// From an HTML text, convert the HTML to plain text.
/// If `body_id` is provided then this is the tag where the
/// body (not necessarily `<body>`) starts.
///
/// :param include_references: if false, numbered references and
///     URLs for links and images will not be included.
///
/// The Python `encoding` parameter only applies to `bytes` inputs, which this
/// port does not accept (callers decode first).
pub fn html2plaintext(html: Option<&str>, body_id: Option<&str>, include_references: bool) -> String {
    // ## (c) Fry-IT, www.fry-it.com, 2007
    // ## <peter@fry-it.com>
    // ## download here: http://www.peterbe.com/plog/html2plaintext
    let Some(html) = html else { return String::new() };
    if html.trim().is_empty() {
        return String::new();
    }

    let mut dom = Dom::parse_html(html, true);
    let html_el = dom
        .structure_children(dom.root())
        .into_iter()
        .find(|&c| dom.is_element(c) && dom.tag(c) == Some("html"))
        .expect("html5ever always creates the html element");

    // if body_id is not None: source = tree.xpath('//*[@id=...]') — an
    // attribute id match; else source = tree.xpath('//body')
    let source = match body_id {
        Some(body_id) => dom.find_element_by_attr(dom.root(), "id", body_id),
        None => dom
            .structure_children(html_el)
            .into_iter()
            .find(|&c| dom.tag(c) == Some("body")),
    };
    let tree = source.unwrap_or(html_el);

    let mut url_index: Vec<String> = Vec::new();
    let mut linkrefs: u32 = 1;
    if include_references {
        for link in dom.find_descendants_tagged(tree, "a") {
            if let Some(url) = dom.attr(link, "href") {
                let url = url.to_string();
                // link.tag = 'span'; link.text = f'{link.text} [{next(linkrefs)}]'
                // (link.text is None when the link starts with a tag — Python
                // formats it as the string 'None')
                dom.set_tag(link, "span");
                let new_text = match dom.text(link) {
                    Some(text) => format!("{text} [{linkrefs}]"),
                    None => format!("None [{linkrefs}]"),
                };
                dom.set_text(link, Some(&new_text));
                url_index.push(url);
                linkrefs += 1;
            }
        }

        for img in dom.find_descendants_tagged(tree, "img") {
            if let Some(src) = dom.attr(img, "src") {
                let src = src.to_string();
                // img.tag = 'span'
                dom.set_tag(img, "span");
                let img_name = if src.starts_with("data:") {
                    None // base64 image
                } else {
                    image_name_from_src(&src)
                };
                let label = img_name.unwrap_or_else(|| "Image".to_string());
                dom.set_text(img, Some(&format!("{label} [{linkrefs}]")));
                url_index.push(src);
                linkrefs += 1;
            }
        }
    }

    let mut out = dom::serialize(&dom, tree, "html");
    // \r char is converted into &#13;, must remove it
    out = out.replace("&#13;", "");

    for (pattern, replacement) in [
        ("<strong>", "*"),
        ("</strong>", "*"),
        ("<b>", "*"),
        ("</b>", "*"),
        ("<h3>", "*"),
        ("</h3>", "*"),
        ("<h2>", "**"),
        ("</h2>", "**"),
        ("<h1>", "**"),
        ("</h1>", "**"),
        ("<em>", "/"),
        ("</em>", "/"),
        ("<tr>", "\n"),
        ("</p>", "\n"),
    ] {
        out = out.replace(pattern, replacement);
    }
    static BR_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"<br\s*/?>").unwrap());
    out = BR_RE.replace_all(&out, "\n").into_owned();
    out = HTML_TAGS_REGEX_COMPILED.replace_all(&out, " ").into_owned();
    out = out.replace("  ", " ");
    out = out.replace("&gt;", ">");
    out = out.replace("&lt;", "<");
    out = out.replace("&amp;", "&");
    out = out.replace("&nbsp;", "\u{00a0}");

    // strip all lines
    out = out.lines().map(|line| line.trim()).collect::<Vec<_>>().join("\n");
    out = out.replace("\n\n", "\n");

    if !url_index.is_empty() {
        out.push_str("\n\n");
        for (i, url) in url_index.iter().enumerate() {
            let _ = write!(out, "[{}] {url}\n", i + 1);
        }
    }

    out.trim().to_string()
}

/// `re.search(r'[^/]+(?=\.[a-zA-Z]+(?:\?|$))', src)` — the lookahead is
/// emulated: leftmost run of non-`/` characters, then the latest dot inside
/// that run followed by `[a-zA-Z]+` and `?` or the end of the string.
fn image_name_from_src(src: &str) -> Option<String> {
    let chars: Vec<char> = src.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '/' {
            let mut j = i;
            while j < chars.len() && chars[j] != '/' {
                j += 1;
            }
            // candidate dots, from the latest position (greedy backtracking)
            let mut m = j;
            while m > i {
                m -= 1;
                if chars[m] != '.' {
                    continue;
                }
                let mut k = m + 1;
                while k < chars.len() && chars[k].is_ascii_alphabetic() {
                    k += 1;
                }
                if k > m + 1 && (k == chars.len() || chars[k] == '?') {
                    return Some(chars[i..m].iter().collect());
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }
    None
}

/// Convert plaintext into html. Content of the text is escaped to manage
/// html entities (using the markupsafe-compatible [`html_escape`]).
///
/// - all ``\n``, ``\r`` are replaced by ``<br/>``
/// - convert url into clickable link
///
/// :param text: plaintext to convert
/// :param container_tag: container of the html; by default the content is
///     not embedded (Python embeds into a ``<div>`` when given)
/// :param with_paragraph: whether or not considering 2 or more consecutive
///     ``<br/>`` as paragraph breaks and enclosing content in ``<p>``
pub fn plaintext2html(text: &str, container_tag: Option<&str>, with_paragraph: bool) -> String {
    let mut text = html_escape(text);

    // 1. replace \n and \r
    static NEWLINE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(\r\n|\r|\n)").unwrap());
    text = NEWLINE_RE.replace_all(&text, "<br/>").into_owned();

    // 2. clickable links
    text = html_keep_url(&text);

    // 3-4: form paragraphs
    let mut final_str = text.clone();
    if with_paragraph {
        static BR_TAGS_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"(([<]\s*[bB][rR]\s*/?[>]\s*){2,})").unwrap());
        let mut idx = 0;
        final_str = "<p>".to_string();
        for item in BR_TAGS_RE.find_iter(&text) {
            final_str.push_str(&text[idx..item.start()]);
            final_str.push_str("</p><p>");
            idx = item.end();
        }
        final_str.push_str(&text[idx..]);
        final_str.push_str("</p>");
    }

    // 5. container
    if let Some(container_tag) = container_tag {
        // FIXME: validate that container_tag is just a simple tag?
        final_str = format!("<{container_tag}>{final_str}</{container_tag}>");
    }
    final_str
}

/// Append extra content at the end of an HTML snippet, trying to locate the
/// end of the HTML document (`</body>`, `</html>`, or EOF), and converting
/// the provided content in html unless `plaintext` is false.
///
/// Content conversion can be done in two ways:
///
/// - wrapping it into a pre (`preserve=true`)
/// - use plaintext2html (`preserve=false`, using `container_tag` to wrap the
///   whole content)
///
/// A side-effect of this method is to coerce all HTML tags to lowercase in
/// `html`, and strip enclosing <html> or <body> tags in content if
/// `plaintext` is false.
///
/// :param html: html tagsoup (doesn't have to be XHTML)
/// :param content: extra content to append
/// :param plaintext: whether content is plaintext and should be wrapped in a
///     `<pre/>` tag
/// :param preserve: if content is plaintext, wrap it into a `<pre>` instead
///     of converting it into html
/// :param container_tag: tag to wrap the content into, defaults to `div`
/// :param add_line_breaks: content is surrounded by \n, one before and one after
pub fn append_content_to_html(
    html: &str,
    content: &str,
    plaintext: bool,
    preserve: bool,
    container_tag: Option<&str>,
    add_line_breaks: bool,
) -> String {
    let mut content = content.to_string();
    if plaintext && preserve {
        content = format!("<pre>{}</pre>", html_escape(&content));
    } else if plaintext {
        content = plaintext2html(&content, container_tag, true);
    } else {
        static STRUCTURAL_RE: Lazy<Regex> =
            Lazy::new(|| Regex::new(r"(?i)(</?(?:html|body|head|!\s*DOCTYPE)[^>]*>)").unwrap());
        content = STRUCTURAL_RE.replace_all(&content, "").into_owned();
    }
    if add_line_breaks {
        content = format!("\n{content}\n");
    }
    // Force all tags to lowercase
    static LOWERCASE_TAG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(</?)(\w+)([ >])").unwrap());
    let html = LOWERCASE_TAG_RE
        .replace_all(html, |caps: &regex::Captures| {
            format!(
                "{}{}{}",
                caps.get(1).map(|m| m.as_str()).unwrap_or(""),
                caps.get(2).map(|m| m.as_str().to_lowercase()).unwrap_or_default(),
                caps.get(3).map(|m| m.as_str()).unwrap_or(""),
            )
        })
        .into_owned();
    // insert_location = html.find('</body>') else html.find('</html>')
    match html.find("</body>").or_else(|| html.find("</html>")) {
        Some(insert_location) => format!("{}{}{}", &html[..insert_location], content, &html[insert_location..]),
        None => format!("{html}{content}"),
    }
}

/// Prepend some HTML content at the beginning of an other HTML content.
pub fn prepend_html_content(html_body: &str, html_content: &str) -> String {
    static STRUCTURAL_RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"(?i)(</?(?:html|body|head|!\s*DOCTYPE)[^>]*>)").unwrap());
    let replacement = STRUCTURAL_RE.replace_all(html_content, "").into_owned();
    let html_content = replacement.trim();

    static BODY_TAG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"<body[^>]*>").unwrap());
    static HTML_TAG_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"<html[^>]*>").unwrap());
    let body_match = BODY_TAG_RE.find(html_body).or_else(|| HTML_TAG_RE.find(html_body));
    let insert_index = body_match.map(|m| m.end()).unwrap_or(0);

    format!("{}{}{}", &html_body[..insert_index], html_content, &html_body[insert_index..])
}

// ----------------------------------------------------------
// Emails
// ----------------------------------------------------------

/// Matches any email in a body of text (`email_re.findall`).
pub fn email_re_findall(text: &str) -> Vec<String> {
    static EMAIL_RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"([a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,63})").unwrap());
    EMAIL_RE.find_iter(text).map(|m| m.as_str().to_string()).collect()
}

/// Matches a string containing only one email (`single_email_re.match`).
pub fn single_email_re_is_match(text: &str) -> bool {
    static SINGLE_EMAIL_RE: Lazy<Regex> =
        Lazy::new(|| Regex::new(r"^[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,63}$").unwrap());
    SINGLE_EMAIL_RE.is_match(text)
}

static MAIL_HEADER_MSGID_RE: Lazy<Regex> = Lazy::new(|| Regex::new("<[^<>]+>").unwrap());
static EMAIL_ADDR_ESCAPES_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r#"[\\"]"#).unwrap());

/// Returns a string that can be used in the Message-ID RFC822 header field.
///
/// Used to track the replies related to a given object thanks to the
/// "In-Reply-To" or "References" fields that Mail User Agents will set.
#[allow(deprecated)] // whoami::hostname mirrors socket.gethostname()
pub fn generate_tracking_message_id(res_id: impl std::fmt::Display) -> String {
    // random.SystemRandom().random() — uniform float in [0, 1)
    let rnd: f64 = rand::random::<f64>();
    let rndstr = format!("{rnd:.15}")[2..].to_string();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    // socket.gethostname()
    format!("<{rndstr}.{now:.15}-openerp-{res_id}@{}>", whoami::hostname())
}

/// `_parse_based_on_spaces(pair)`: with input 'name email@domain.com' (missing
/// quotes for a formatting) getaddresses returns ('', 'name
/// email@domain.com'). When having no name and an email, a fallback to
/// enhance parsing is to redo a getaddresses by replacing spaces by commas.
/// The new email will be split into sub pairs allowing to find the email and
/// name parts, allowing to make a new name / email pair. Emails should not
/// contain spaces thus this is coherent with email formation.
fn parse_based_on_spaces(pair: (String, String)) -> (String, String) {
    let (name, email) = pair;
    if name.is_empty() && !email.is_empty() && email.contains(' ') {
        let inside_pairs = getaddresses(&[&email.replace(' ', ",")]);
        let mut name_parts: Vec<String> = Vec::new();
        let mut found_email = String::new();
        for (_, pair_email) in inside_pairs {
            // the two Python conditions are mutually exclusive ('@' in it or
            // not), so one value ends up in at most one place
            if !pair_email.is_empty() && pair_email.contains('@') {
                found_email = pair_email;
            } else if !pair_email.is_empty() {
                name_parts.push(pair_email);
            }
        }
        if !found_email.is_empty() {
            return (name_parts.join(" "), found_email);
        }
    }
    (name, email)
}

/// Return a list of (name, email) address tuples found in `text`. Note that
/// text should be an email header or a stringified email list as it may give
/// broader results than expected on actual text.
pub fn email_split_tuples(text: &str) -> Vec<(String, String)> {
    if text.is_empty() {
        return Vec::new();
    }

    // found valid pairs, filtering out failed parsing
    // getaddresses() returns '' when email parsing fails, and sometimes
    // returns emails without at least '@'. The '@' is strictly required in
    // RFC2822's `addr-spec`.
    let mut valid_pairs: Vec<(String, String)> = getaddresses(&[text])
        .into_iter()
        .filter(|(_, email)| !email.is_empty() && email.contains('@'))
        .collect();
    // corner case: returning '@gmail.com'-like email (see test_email_split)
    if valid_pairs.iter().any(|(_, email)| email.starts_with('@')) {
        let filtered: Vec<String> = email_re_findall(text)
            .into_iter()
            .filter(|found_email| !found_email.is_empty() && !found_email.starts_with('@'))
            .collect();
        if !filtered.is_empty() {
            valid_pairs = filtered.into_iter().map(|found_email| (String::new(), found_email)).collect();
        }
    }

    valid_pairs.into_iter().map(parse_based_on_spaces).collect()
}

/// Return a list of the email addresses found in `text`.
pub fn email_split(text: &str) -> Vec<String> {
    email_split_tuples(text).into_iter().map(|(_, email)| email).collect()
}

/// Return a list of email addresses found in `text`, formatted using
/// formataddr.
pub fn email_split_and_format(text: &str) -> Vec<String> {
    email_split_tuples(text)
        .into_iter()
        // charset='utf-8': formataddr cannot fail (no IDNA encoding)
        .map(|(name, email)| formataddr((&name, &email), "utf-8").unwrap_or_default())
        .collect()
}

/// Same as 'email_split' but normalized email.
pub fn email_split_and_normalize(text: &str) -> Vec<(String, String)> {
    email_split_tuples(text)
        .into_iter()
        .map(|(name, email)| (name, _normalize_email(&email)))
        .collect()
}

/// Same as 'email_split_and_format' but normalizing email.
pub fn email_split_and_format_normalize(text: &str) -> Vec<String> {
    email_split_tuples(text)
        .into_iter()
        .map(|(name, email)| {
            let normalized = _normalize_email(&email);
            // charset='utf-8': formataddr cannot fail (no IDNA encoding)
            formataddr((&name, &normalized), "utf-8").unwrap_or_default()
        })
        .collect()
}

/// Sanitize and standardize email address entries. As of rfc5322 section
/// 3.4.1 local-part is case-sensitive. However most main providers do consider
/// the local-part as case insensitive. With the introduction of smtp-utf8
/// within odoo, this assumption is certain to fall short for international
/// emails. We now consider that
///
///   * if local part is ascii: normalize still 'lower' ;
///   * else: use as it, SMTP-UF8 is made for non-ascii local parts;
///
/// Concerning domain part of the address, as of v14 international domain
/// (IDNA) are handled fine. The domain is always lowercase, lowering it is
/// fine as it is probably an error.
///
/// :param strict: if true, text should contain a single email (default
///   behavior in stable 14+). If more than one email is found no normalized
///   email is returned. If false the first found candidate is used e.g. if
///   email is 'tony@e.com, "Tony2" <tony2@e.com>', result is either None
///   (strict=true), either 'tony@e.com' (strict=false).
///
/// :return: None if no email found (or if more than 1 email found when being
///   in strict mode); normalized email otherwise (Python returns `False`);
pub fn email_normalize(text: &str, strict: bool) -> Option<String> {
    let emails = email_split(text);
    if emails.is_empty() || (strict && emails.len() != 1) {
        return None;
    }
    Some(_normalize_email(&emails[0]))
}

/// Tool method allowing to extract email addresses from a text input and
/// returning normalized version of all found emails. If no email is found, a
/// void list is returned.
///
/// e.g. if email is 'tony@e.com, "Tony2" <tony2@e.com' returned result is
/// ['tony@e.com, tony2@e.com']
///
/// :return list: list of normalized emails found in text
pub fn email_normalize_all(text: &str) -> Vec<String> {
    let emails = email_split(text);
    emails
        .into_iter()
        .map(|email| _normalize_email(&email))
        .filter(|normalized| !normalized.is_empty())
        .collect()
}

/// As of rfc5322 section 3.4.1 local-part is case-sensitive. However most
/// main providers do consider the local-part as case insensitive. With the
/// introduction of smtp-utf8 within odoo, this assumption is certain to fall
/// short for international emails. We now consider that
///
///   * if local part is ascii: normalize still 'lower' ;
///   * else: use as it, SMTP-UF8 is made for non-ascii local parts;
///
/// Concerning domain part of the address, as of v14 international domain
/// (IDNA) are handled fine. The domain is always lowercase, lowering it is
/// fine as it is probably an error.
pub(crate) fn _normalize_email(email: &str) -> String {
    let (local_part, at, domain) = rpartition(email, '@');
    // Python: try local_part.encode('ascii') — lowercase only when ascii.
    let local_part = if local_part.is_ascii() { local_part.to_lowercase() } else { local_part.to_string() };
    format!("{local_part}{at}{}", domain.to_lowercase())
}

/// `str.rpartition(sep)`.
fn rpartition(s: &str, sep: char) -> (&str, &str, &str) {
    match s.rfind(sep) {
        Some(idx) => (&s[..idx], &s[idx..idx + sep.len_utf8()], &s[idx + sep.len_utf8()..]),
        None => ("", "", s),
    }
}

/// `str.partition(sep)`.
fn partition(s: &str, sep: char) -> (&str, &str, &str) {
    match s.find(sep) {
        Some(idx) => (&s[..idx], &s[idx..idx + sep.len_utf8()], &s[idx + sep.len_utf8()..]),
        None => (s, "", ""),
    }
}

/// Replace most characters in the local part of the email address with
/// '*' to hide the recipient, but keep enough characters for debugging
/// purpose.
///
/// The email address must be normalized already.
///
/// ```text
/// email_anonymize("admin@example.com")            == "a****@example.com"
/// email_anonymize("portal@example.com")           == "p***al@example.com"
/// email_anonymize("portal@example.com", redact_domain=true) == "p***al@e******.com"
/// ```
/// (asserted in the `tests` module; doctests cannot name the crate here).
pub fn email_anonymize(normalized_email: &str, redact_domain: bool) -> String {
    if normalized_email.is_empty() {
        return normalized_email.to_string();
    }

    let (local, at, domain) = partition(normalized_email, '@');
    let local_chars: Vec<char> = local.chars().collect();
    let first_char = local_chars.first().map(|c| c.to_string()).unwrap_or_default();
    let anon_local = if local_chars.len() <= 5 {
        let stars = "*".repeat(local_chars.len().saturating_sub(1));
        format!("{first_char}{stars}")
    } else {
        format!(
            "{first_char}{}{}",
            "*".repeat(local_chars.len() - 3),
            local_chars[local_chars.len() - 2..].iter().collect::<String>()
        )
    };

    let (host, dot, tld) = rpartition(domain, '.');
    let anon_host = if redact_domain
        && !domain.starts_with('[')
        && !host.is_empty()
        && !dot.is_empty()
        && !tld.is_empty()
    {
        let host_chars: Vec<char> = host.chars().collect();
        format!("{}{}", host_chars[0], "*".repeat(host_chars.len() - 1))
    } else {
        host.to_string()
    };

    format!("{anon_local}{at}{anon_host}{dot}{tld}")
}

/// Extract the company domain to be used by IAP services notably. Domain is
/// extracted from email information e.g:
///
/// - info@proximus.be -> proximus.be
///
/// Python returns `False` when there is no email; `None` here.
pub fn email_domain_extract(email: &str) -> Option<String> {
    let normalized_email = email_normalize(email, true)?;
    normalized_email.split('@').nth(1).map(String::from)
}

/// Return the domain normalized or `None` if the domain is invalid (Python
/// returns `False`).
pub fn email_domain_normalize(domain: &str) -> Option<String> {
    if domain.is_empty() || domain.contains('@') {
        return None;
    }
    Some(domain.to_lowercase())
}

/// Extract the company domain to be used by IAP services notably. Domain is
/// extracted from an URL e.g:
///
/// - www.info.proximus.be -> proximus.be
///
/// The `url` crate is used for parsing (deviation: unicode hosts are
/// punycoded by the `url` crate, `urlparse.hostname` keeps them unicode).
pub fn url_domain_extract(url: &str) -> Option<String> {
    let parser_results = url::Url::parse(url).ok()?;
    let company_hostname = parser_results.host_str()?;
    if company_hostname.contains('.') {
        let labels: Vec<&str> = company_hostname.split('.').collect();
        return Some(labels[labels.len() - 2..].join(".")); // remove subdomains
    }
    None
}

/// Replace an url with another inside some arbitrary text. Avoids matching
/// sub-urls.
///
/// The Python regex uses a negative lookahead which the `regex` crate does
/// not support; the boundary is checked manually.
pub fn text_url_replace(original_url: &str, new_url: &str, text: &str) -> String {
    if original_url.is_empty() {
        return text.to_string();
    }
    fn rejected_at(text: &str, end: usize) -> bool {
        // (?!TEXT_URL_ALLOWED_GROUP) — reject when the following text matches
        // [\w@:%+&~#=/-] or [.,][^\s](?!$).
        let after = &text[end..];
        let Some(c) = after.chars().next() else {
            return false; // end of text: lookahead succeeds
        };
        if c.is_alphanumeric() || c == '_' || "@:%+&~#=/-".contains(c) {
            return true;
        }
        if c == '.' || c == ',' {
            let rest = &after[c.len_utf8()..];
            if let Some(d) = rest.chars().next() {
                if !d.is_whitespace() && end + c.len_utf8() + d.len_utf8() < text.len() {
                    // [.,][^\s](?!$) matched -> lookahead fails
                    return true;
                }
            }
        }
        false
    }
    let mut out = String::new();
    let mut copy_from = 0;
    let mut search_from = 0;
    while let Some(rel) = text[search_from..].find(original_url) {
        let start = search_from + rel;
        let end = start + original_url.len();
        if !rejected_at(text, end) {
            out.push_str(&text[copy_from..start]);
            out.push_str(new_url);
            copy_from = end;
            search_from = end;
        } else {
            let advance = text[start..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
            search_from = start + advance;
        }
    }
    out.push_str(&text[copy_from..]);
    out
}

/// Escape problematic characters in the given email address string.
pub fn email_escape_char(email_address: &str) -> String {
    email_address
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// `mail_thread.decode_header()`: join every (truthy) value of a message
/// header with `separator`.
///
/// The Python receives an `email.message.Message` and calls
/// `message.get_all(header, [])`; here the header block of the parsed
/// `mail_parser::Message` raw bytes is scanned directly, unfolding the fields
/// like `get_all` does (each field value keeps its folding whitespace, so
/// 'a@x\\n b@y' becomes 'a@x b@y').
pub fn decode_message_header(message: &mail_parser::Message<'_>, header: &str, separator: &str) -> String {
    let raw = String::from_utf8_lossy(&message.raw_message);
    // The header block ends at the first blank line.
    let header_block = raw.split("\n\n").next().unwrap_or("");
    let mut values: Vec<String> = Vec::new();
    let mut current: Option<String> = None;
    for line in header_block.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.starts_with(' ') || line.starts_with('\t') {
            if let Some(value) = current.as_mut() {
                // unfold: the line break is dropped, the leading WSP kept
                value.push_str(line);
            }
            continue;
        }
        if let Some(value) = current.take() {
            if !value.is_empty() {
                values.push(value);
            }
        }
        current = match line.find(':') {
            Some(colon) if line[..colon].eq_ignore_ascii_case(header) => {
                Some(line[colon + 1..].trim_start().to_string())
            }
            _ => None,
        };
    }
    if let Some(value) = current {
        if !value.is_empty() {
            values.push(value);
        }
    }
    values.join(separator)
}

/// Pretty format a 2-tuple of the form (realname, email_address).
///
/// If the first element of pair is falsy then only the email address
/// is returned.
///
/// Set the charset to ascii to get a RFC-2822 compliant email. The
/// realname will be base64 encoded (if necessary) and the domain part
/// of the email will be punycode encoded (if necessary). The local part
/// is left unchanged thus require the SMTPUTF8 extension when there are
/// non-ascii characters. Only the 'utf-8' and 'ascii' charsets are
/// supported (any other charset behaves like 'ascii').
///
/// ```text
/// formataddr(("John Doe", "johndoe@example.com")) == '"John Doe" <johndoe@example.com>'
/// formataddr(("", "johndoe@example.com"))         == 'johndoe@example.com'
/// ```
/// (asserted in the `tests` module; doctests cannot name the crate here).
pub fn formataddr(pair: (&str, &str), charset: &str) -> OdooResult<String> {
    let (name, address) = pair;
    let (local, _, domain) = rpartition(address, '@');
    let utf8 = charset.eq_ignore_ascii_case("utf-8");
    let mut domain = domain.to_string();

    if !domain.is_ascii() && !utf8 {
        // rfc5890 - Internationalized Domain Names for Applications (IDNA)
        domain = idna_encode(&domain)?;
    }

    if !name.is_empty() {
        if !name.is_ascii() && !utf8 {
            // charset mismatch, encode as utf-8/base64
            // rfc2047 - MIME Message Header Extensions for Non-ASCII Text
            let name_b64 = base64::engine::general_purpose::STANDARD.encode(name.as_bytes());
            return Ok(format!("=?utf-8?b?{name_b64}?= <{local}@{domain}>"));
        }
        // ascii name, escape it if needed
        // rfc2822 - Internet Message Format
        //   #section-3.4 - Address Specification
        let name = EMAIL_ADDR_ESCAPES_RE.replace_all(name, r"\$0").into_owned();
        return Ok(format!("\"{name}\" <{local}@{domain}>"));
    }
    Ok(format!("{local}@{domain}"))
}

/// `idna.encode(domain).decode('ascii')` via the `url` crate (UTS 46).
fn idna_encode(domain: &str) -> OdooResult<String> {
    match url::Host::parse(domain) {
        Ok(url::Host::Domain(ascii)) => Ok(ascii),
        Ok(_) => Err(OdooError::internal(format!("invalid domain for IDNA: {domain}"))),
        Err(err) => Err(OdooError::internal(format!("invalid IDNA domain {domain}: {err}"))),
    }
}

/// Change the FROM of the message and use the old one as name.
///
/// e.g.
/// * Old From: "Admin" <admin@gmail.com>
/// * New From: notifications@odoo.com
/// * Output: "Admin" <notifications@odoo.com>
///
/// Python returns `None` when the new email cannot be parsed; `Option<String>`
/// here. (The `not old_email_split[0]` Python condition is dead code — a
/// non-empty tuple is always truthy — so only the empty-result case is
/// checked.)
pub fn encapsulate_email(old_email: &str, new_email: &str) -> Option<String> {
    let old_email_split = getaddresses(&[old_email]);
    if old_email_split.is_empty() {
        return Some(old_email.to_string());
    }

    let new_email_split = getaddresses(&[new_email]);
    if new_email_split.is_empty() {
        return None;
    }

    let (old_name, old_email) = &old_email_split[0];
    let name_part = if !old_name.is_empty() {
        old_name.clone()
    } else {
        old_email.split('@').next().unwrap_or("").to_string()
    };

    // charset='utf-8': formataddr cannot fail (no IDNA encoding)
    Some(formataddr((&name_part, &new_email_split[0].1), "utf-8").unwrap_or_default())
}

/// Parse contact name and email (given by text) in order to find contact
/// information, able to populate records like partners, leads, ...
/// Supported syntax:
///
///   * Raoul <raoul@grosbedon.fr>
///   * "Raoul le Grand" <raoul@grosbedon.fr>
///   * Raoul raoul@grosbedon.fr (strange fault tolerant support from
///     df40926d2a57c101a3e2d221ecfd08fbb4fea30e now supported directly
///     in 'email_split_tuples';
///
/// Otherwise: default, text is set as name.
///
/// :return: name, email (normalized if possible)
pub fn parse_contact_from_email(text: Option<&str>) -> (String, String) {
    let Some(text) = text else { return (String::new(), String::new()) };
    if text.trim().is_empty() {
        return (String::new(), String::new());
    }
    let split_results = email_split_tuples(text);
    let (name, email) = match split_results.first() {
        Some(pair) => pair.clone(),
        None => (String::new(), String::new()),
    };

    if !email.is_empty() {
        let email_normalized = email_normalize(&email, false).unwrap_or_else(|| email.clone());
        (name, email_normalized)
    } else {
        (text.to_string(), String::new())
    }
}

/// As it declared in [RFC2822] long header bodies can be "folded" using
/// CRLF+WSP. Some mail clients split References header body which contains
/// Message Ids by "\n ".
///
/// RFC2882: https://tools.ietf.org/html/rfc2822#section-2.2.3
pub fn unfold_references(msg_references: &str) -> Vec<String> {
    static CONTROL_WS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\r\n\t ]+").unwrap());
    MAIL_HEADER_MSGID_RE
        .find_iter(msg_references)
        .map(|m| CONTROL_WS_RE.replace_all(m.as_str(), "").into_owned()) // "Unfold" buggy references
        .collect()
}

#[cfg(test)]
#[path = "mail/tests.rs"]
mod tests;
