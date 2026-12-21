//! Port of `lxml_html_clean.Cleaner` (`lxml.html.clean`) plus the Odoo
//! `_Cleaner` subclass of `odoo/tools/mail.py`, driving the private [`Dom`]
//! instead of an lxml tree (private to `odoo_tools::mail`).
//!
//! The Odoo `html_sanitize` calls the cleaner through
//! `html_normalize(filter_callback=...)`; the [`Cleaner`] here reproduces the
//! configuration built by `sanitize_handler` and the `_Cleaner` class
//! overrides (`strip_classes`, `sanitize_style`, `conditional_comments`,
//! `unsafe_attrs` stripping). The lxml security hardenings that rely on
//! libxml2 serialization quirks (attributes breaking out of raw-text
//! ancestors, processing-instruction breakout) are not applicable to this
//! serializer and are not ported (deviation listed in the status file).

use std::collections::HashSet;

use once_cell::sync::Lazy;
use regex::Regex;

use super::dom::{Dom, NodeKind};

// --------------------------------------------------------------------------
// lxml.html.defs constants (lxml 5.3.1)
// --------------------------------------------------------------------------

/// `defs.link_attrs | {'xlink:href'}` (the `|=` happens in mail.py).
pub static LINK_ATTRS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    [
        "action", "archive", "background", "cite", "classid", "codebase", "data", "href",
        "longdesc", "profile", "src", "usemap",
        // Not standard:
        "dynsrc", "lowsrc",
        // HTML5 formaction
        "formaction",
        // mail.py: defs.link_attrs |= {'xlink:href'}
        "xlink:href",
    ]
    .into_iter()
    .collect()
});

/// `defs.frame_tags`.
static FRAME_TAGS: Lazy<HashSet<&'static str>> =
    Lazy::new(|| ["frameset", "frame", "noframes"].into_iter().collect());

/// `defs.block_tags` (source of `_contains_block_level_tag` in lxml.html).
pub static BLOCK_TAGS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    let general_block = [
        "address", "blockquote", "center", "del", "div", "h1", "h2", "h3", "h4", "h5", "h6", "hr",
        "ins", "isindex", "noscript", "p", "pre",
    ];
    let list_tags = ["dir", "dl", "dt", "dd", "li", "menu", "ol", "ul"];
    let table_tags = [
        "table", "caption", "colgroup", "col", "thead", "tfoot", "tbody", "tr", "td", "th",
    ];
    let partial_form = ["fieldset", "form", "legend", "optgroup", "option"];
    general_block
        .into_iter()
        .chain(list_tags)
        .chain(table_tags)
        .chain(partial_form)
        .collect()
});

/// `defs.tags`: every known HTML tag (the `allow_tags` base of SANITIZE_TAGS).
pub static DEFS_TAGS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    let top_level = ["html", "head", "body", "frameset"];
    let head_tags = ["base", "isindex", "link", "meta", "script", "style", "title"];
    let general_block = [
        "address", "blockquote", "center", "del", "div", "h1", "h2", "h3", "h4", "h5", "h6", "hr",
        "ins", "isindex", "noscript", "p", "pre",
    ];
    let list_tags = ["dir", "dl", "dt", "dd", "li", "menu", "ol", "ul"];
    let table_tags = [
        "table", "caption", "colgroup", "col", "thead", "tfoot", "tbody", "tr", "td", "th",
    ];
    let form_tags = [
        "form", "button", "fieldset", "legend", "input", "label", "select", "optgroup", "option",
        "textarea",
    ];
    let special_inline = [
        "a", "applet", "basefont", "bdo", "br", "embed", "font", "iframe", "img", "map", "area",
        "object", "param", "q", "script", "span", "sub", "sup",
    ];
    let phrase_tags = [
        "abbr", "acronym", "cite", "code", "del", "dfn", "em", "ins", "kbd", "samp", "strong",
        "var",
    ];
    let font_style = ["b", "big", "i", "s", "small", "strike", "tt", "u"];
    let nonstandard = ["blink", "marquee"];
    let html5 = [
        "article", "aside", "audio", "canvas", "command", "datalist", "details", "embed",
        "figcaption", "figure", "footer", "header", "hgroup", "keygen", "mark", "math", "meter",
        "nav", "output", "progress", "rp", "rt", "ruby", "section", "source", "summary", "svg",
        "time", "track", "video", "wbr",
    ];
    top_level
        .into_iter()
        .chain(head_tags)
        .chain(general_block)
        .chain(list_tags)
        .chain(table_tags)
        .chain(form_tags)
        .chain(special_inline)
        .chain(phrase_tags)
        .chain(font_style)
        .chain(nonstandard)
        .chain(html5)
        .collect()
});

/// `defs.safe_attrs` (lxml 5.3.1).
pub static DEFS_SAFE_ATTRS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    [
        "abbr", "accept", "accept-charset", "accesskey", "action", "align", "alt", "axis",
        "border", "cellpadding", "cellspacing", "char", "charoff", "charset", "checked", "cite",
        "class", "clear", "cols", "colspan", "color", "compact", "coords", "datetime", "dir",
        "disabled", "enctype", "for", "frame", "headers", "height", "href", "hreflang", "hspace",
        "id", "ismap", "label", "lang", "longdesc", "maxlength", "media", "method", "multiple",
        "name", "nohref", "noshade", "nowrap", "prompt", "readonly", "rel", "rev", "rows",
        "rowspan", "rules", "scope", "selected", "shape", "size", "span", "src", "start",
        "summary", "tabindex", "target", "title", "type", "usemap", "valign", "value", "vspace",
        "width",
    ]
    .into_iter()
    .collect()
});

// --------------------------------------------------------------------------
// lxml_html_clean module-level helpers
// --------------------------------------------------------------------------

/// `_replace_css_javascript`: `re.compile(r'expression\s*\(.{0,1024}?\)', re.S|re.I).sub`.
static REPLACE_CSS_JAVASCRIPT: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?is)expression\s*\(.{0,1024}?\)").unwrap());

/// `_replace_css_import`: `re.compile(r'@\s*import', re.I).sub`.
static REPLACE_CSS_IMPORT: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)@\s*import").unwrap());

/// `_looks_like_tag_content`: `re.compile(r'</?[a-zA-Z]+|\son[a-zA-Z]+\s*=', re.ASCII)`.
static LOOKS_LIKE_TAG_CONTENT: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?-u)</?[a-zA-Z]+|\son[a-zA-Z]+\s*=").unwrap());

/// `_find_image_dataurls`: `re.compile(r'data:image/(.{1,255}?);base64,', re.I)`.
static FIND_IMAGE_DATAURLS: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)data:image/(.{1,255}?);base64,").unwrap());

/// `_possibly_malicious_schemes`: `re.compile(r'(javascript|jscript|livescript|vbscript|data|about|mocha):', re.I)`.
static POSSIBLY_MALICIOUS_SCHEMES: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)(javascript|jscript|livescript|vbscript|data|about|mocha):").unwrap());

/// `_is_unsafe_image_type`: `re.compile(r"(xml|svg)", re.I).search`.
static IS_UNSAFE_IMAGE_TYPE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)(xml|svg)").unwrap());

/// `_substitute_whitespace`: `re.compile(r'[\s\x00-\x08\x0B\x0C\x0E-\x19]+').sub`.
static SUBSTITUTE_WHITESPACE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[\s\x00-\x08\x0B\x0C\x0E-\x19]+").unwrap());

/// `_conditional_comment_open_re`: `re.compile(r'\[if\s', re.I)`.
static CONDITIONAL_COMMENT_OPEN: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\[if\s").unwrap());

/// `_css_unicode_escape_re`: `r'\\([0-9a-fA-F]{1,6})\s?'`.
static CSS_UNICODE_ESCAPE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\\([0-9a-fA-F]{1,6})\s?").unwrap());

/// `_css_comment_or_string_re`: `r'/\*|"|\''`.
static CSS_COMMENT_OR_STRING: Lazy<Regex> = Lazy::new(|| Regex::new(r#"/\*|"|'"#).unwrap());

/// `_has_conditional_comment(text)`: an `[if ...]>` opening.
fn has_conditional_comment(text: &str) -> bool {
    // The single lazy pattern r'\[if\s+.*?]\s*>' is quadratic; lxml uses two
    // cheap searches: `\[if\s` then `](?=\s*>` after it. The `regex` crate has
    // no lookahead, so the `]` followed by optional whitespace and `>` is
    // checked manually.
    let Some(opening) = CONDITIONAL_COMMENT_OPEN.find(text) else {
        return false;
    };
    let rest = &text[opening.end()..];
    for (idx, c) in rest.char_indices() {
        if c == ']' {
            let after = &rest[idx + 1..];
            let trimmed = after.trim_start_matches([' ', '\t', '\n', '\x0B', '\x0C', '\r']);
            if trimmed.starts_with('>') {
                return true;
            }
        }
    }
    false
}

/// `_has_javascript_scheme(s)`.
fn has_javascript_scheme(s: &str) -> bool {
    let mut safe_image_urls = 0;
    for image_type in FIND_IMAGE_DATAURLS.captures_iter(s) {
        if IS_UNSAFE_IMAGE_TYPE.is_match(&image_type[1]) {
            return true;
        }
        safe_image_urls += 1;
    }
    POSSIBLY_MALICIOUS_SCHEMES.find_iter(s).count() > safe_image_urls
}

/// `_remove_javascript_link(link)`: links like `j a v a s c r i p t:` might be
/// interpreted in IE.
fn remove_javascript_link(link: &str) -> String {
    // unquote_plus: '+' becomes a space, %XX escapes are decoded.
    let unquoted = link.replace('+', " ");
    let unquoted = percent_decode(&unquoted);
    let new = SUBSTITUTE_WHITESPACE.replace_all(&unquoted, "");
    if has_javascript_scheme(&new) {
        // FIXME: should this be None to delete?
        return String::new();
    }
    link.to_string()
}

fn percent_decode(s: &str) -> String {
    let mut bytes: Vec<u8> = Vec::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '%' && i + 2 < chars.len() {
            let hi = chars[i + 1].to_digit(16);
            let lo = chars[i + 2].to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                bytes.push(((hi << 4) | lo) as u8);
                i += 3;
                continue;
            }
        }
        let mut buf = [0u8; 4];
        bytes.extend_from_slice(chars[i].encode_utf8(&mut buf).as_bytes());
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `_decode_css_unicode_escapes`.
fn decode_css_unicode_escapes(style: &str) -> String {
    CSS_UNICODE_ESCAPE
        .replace_all(style, |caps: &regex::Captures| {
            let hex_value = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            match u32::from_str_radix(hex_value, 16).ok().and_then(char::from_u32) {
                Some(c) => c.to_string(),
                None => caps.get(0).map(|m| m.as_str().to_string()).unwrap_or_default(),
            }
        })
        .into_owned()
}

/// `_normalize_css_text`: decode CSS escapes, drop backslashes and
/// whitespace, lower-case.
fn normalize_css_text(text: &str) -> String {
    let text = decode_css_unicode_escapes(text);
    let text = text.replace('\\', "");
    let text = SUBSTITUTE_WHITESPACE.replace_all(&text, "");
    text.to_lowercase()
}

/// `_iter_css_comment_spans`: positions of real CSS `/* */` comments,
/// skipping string literals.
fn css_comment_spans(style: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let n = style.len();
    let mut pos = 0;
    while let Some(m) = CSS_COMMENT_OR_STRING.find_at(style, pos) {
        let token = m.as_str();
        let start = m.start();
        if token == "/*" {
            match style[start + 2..].find("*/") {
                Some(offset) => {
                    let end = start + 2 + offset + 2;
                    spans.push((start, end));
                    pos = end;
                }
                None => {
                    // unclosed comment runs to the end
                    spans.push((start, n));
                    return spans;
                }
            }
        } else {
            // Skip over the string literal (token is its opening quote).
            let mut i = start + 1;
            while i < n {
                let c = style[i..].chars().next().unwrap();
                if c == '\\' {
                    i += 2; // escaped character, including an escaped quote
                    continue;
                }
                if c.to_string() == token {
                    i += 1;
                    break;
                }
                i += c.len_utf8();
            }
            pos = i.min(n);
        }
    }
    spans
}

/// `_remove_css_comments`.
fn remove_css_comments(style: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let mut pos = 0;
    for (start, end) in css_comment_spans(style) {
        parts.push(&style[pos..start]);
        pos = end;
    }
    parts.push(&style[pos..]);
    parts.concat()
}

/// `_has_sneaky_javascript(style)`.
fn has_sneaky_javascript(style: &str) -> bool {
    let style = normalize_css_text(&remove_css_comments(style));
    if has_javascript_scheme(&style) {
        return true;
    }
    if style.contains("expression(") {
        return true;
    }
    if style.contains("@import") {
        return true;
    }
    if style.contains("</noscript") {
        return true;
    }
    if LOOKS_LIKE_TAG_CONTENT.is_match(&style) {
        return true;
    }
    false
}

/// `_remove_sneaky_css_comments(style)`: remove suspicious `/* */` comments.
fn remove_sneaky_css_comments(style: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    let mut pos = 0;
    let mut flagged = false;
    for (start, end) in css_comment_spans(style) {
        let comment = &style[start..end];
        let normalized = normalize_css_text(comment);
        if has_javascript_scheme(comment)
            || LOOKS_LIKE_TAG_CONTENT.is_match(comment)
            || has_javascript_scheme(&normalized)
            || normalized.contains("expression(")
            || normalized.contains("@import")
        {
            parts.push(&style[pos..start]);
            parts.push("/* deleted */");
            pos = end;
            flagged = true;
        }
    }
    if !flagged {
        return style.to_string(); // nothing flagged, happy path
    }
    parts.push(&style[pos..]);
    parts.concat()
}

// --------------------------------------------------------------------------
// The Cleaner
// --------------------------------------------------------------------------

/// The configuration Odoo's `sanitize_handler` builds, plus the `_Cleaner`
/// class overrides. Fields are named after the lxml `Cleaner` attributes.
pub(crate) struct Cleaner {
    pub javascript: bool,
    pub style: bool,
    pub inline_style: bool,
    pub links: bool,
    pub meta: bool,
    pub page_structure: bool,
    pub processing_instructions: bool,
    pub embedded: bool,
    pub frames: bool,
    pub forms: bool,
    pub annoying_tags: bool,
    pub kill_tags: HashSet<String>,
    pub remove_tags: HashSet<String>,
    pub allow_tags: Option<HashSet<String>>,
    pub safe_attrs_only: bool,
    pub safe_attrs: HashSet<String>,
    pub comments: bool,
    // _Cleaner overrides
    pub conditional_comments: bool,
    pub strip_classes: bool,
    pub sanitize_style: bool,
}

impl Cleaner {
    /// `_Cleaner(**kwargs)` + `cleaner(doc)`: run the cleaning on the DOM.
    /// `doc` is the node the caller serializes afterwards (lxml's root
    /// element).
    pub fn call(&self, dom: &mut Dom, doc: usize) {
        // lxml: xhtml_to_html, and `<image>` renamed to `<img>` — html5ever
        // already parses both as the HTML forms.

        // if not self.comments: kill conditional comments (Odoo override keeps
        // them unless `conditional_comments` is set).
        if !self.comments && self.conditional_comments {
            self.kill_conditional_comments(dom, doc);
        }

        let mut kill_tags: HashSet<String> = self.kill_tags.clone();
        let mut remove_tags: HashSet<String> = self.remove_tags.clone();

        if self.safe_attrs_only {
            let safe_attrs = self.safe_attrs.clone();
            for el in dom.iter_elements(doc) {
                let names: Vec<String> = dom.attrs(el).map(|a| a.keys().cloned().collect()).unwrap_or_default();
                for name in names {
                    if !safe_attrs.contains(&name) {
                        dom.set_attr(el, &name, None);
                    }
                }
            }
        }
        if self.javascript {
            // safe_attrs handles event attributes itself when it is the
            // default set; otherwise strip them explicitly (local names,
            // case-insensitive; html5ever lower-cases attribute names).
            if !(self.safe_attrs_only && same_set(&self.safe_attrs, &DEFS_SAFE_ATTRS)) {
                for el in dom.iter_elements(doc) {
                    let names: Vec<String> = dom.attrs(el).map(|a| a.keys().cloned().collect()).unwrap_or_default();
                    for name in names {
                        if name.to_lowercase().starts_with("on") {
                            dom.set_attr(el, &name, None);
                        }
                    }
                }
            }
            // rewrite_links(self._remove_javascript_link) over the link attrs.
            for el in dom.iter_elements(doc) {
                let names: Vec<String> = dom.attrs(el).map(|a| a.keys().cloned().collect()).unwrap_or_default();
                for name in names {
                    let local = name.rsplit([':', '}']).next().unwrap_or(&name).to_lowercase();
                    if LINK_ATTRS.contains(local.as_str()) {
                        if let Some(value) = dom.attr(el, &name) {
                            let new = remove_javascript_link(value);
                            if new != value {
                                dom.set_attr(el, &name, Some(&new));
                            }
                        }
                    }
                }
            }
            // _remove_attrs_that_bypass_link_cleaning: srcdoc + SVG animation
            // attributes.
            for el in dom.iter_elements(doc) {
                let names: Vec<String> = dom.attrs(el).map(|a| a.keys().cloned().collect()).unwrap_or_default();
                for name in names {
                    let local = name.rsplit([':', '}']).next().unwrap_or(&name).to_lowercase();
                    if local == "srcdoc" {
                        dom.set_attr(el, &name, None);
                    }
                }
                let tag = dom.tag(el).unwrap_or("").to_lowercase();
                if tag == "set" || tag == "animate" || tag == "animatetransform" {
                    let animates_href = dom
                        .attrs(el)
                        .map(|attrs| {
                            attrs.iter().any(|(k, v)| {
                                k.to_lowercase() == "attributename" && v.trim().to_lowercase() == "href"
                            })
                        })
                        .unwrap_or(false);
                    if animates_href {
                        let names: Vec<String> = dom.attrs(el).map(|a| a.keys().cloned().collect()).unwrap_or_default();
                        for name in names {
                            let local = name.to_lowercase();
                            if local == "to" || local == "from" || local == "by" || local == "values" {
                                dom.set_attr(el, &name, None);
                            }
                        }
                    }
                }
            }
            // If we're deleting style then we don't have to remove JS links
            // from styles, otherwise...
            if !self.inline_style {
                for el in dom.iter_elements(doc) {
                    let Some(old) = dom.attr(el, "style").map(str::to_string) else {
                        continue;
                    };
                    let mut new = REPLACE_CSS_JAVASCRIPT.replace_all(&old, "").into_owned();
                    new = REPLACE_CSS_IMPORT.replace_all(&new, "").into_owned();
                    if has_sneaky_javascript(&new) {
                        // Something tricky is going on...
                        dom.set_attr(el, "style", None);
                    } else if new != old {
                        dom.set_attr(el, "style", Some(&new));
                    }
                }
            }
            if !self.style {
                // Match by local name so an upper-case or namespaced <style>
                // is handled too (html5ever lower-cases tag names already).
                // html5ever parses <style> content as raw text, so the
                // element can only have one text child (lxml flattens XML
                // child elements here; that cannot happen in this DOM).
                let mut js_styles: Vec<usize> = Vec::new();
                for el in dom.iter_elements(doc) {
                    if dom.tag(el) != Some("style") {
                        continue;
                    }
                    if dom.attr(el, "type").unwrap_or("").trim().to_lowercase() == "text/javascript" {
                        js_styles.push(el);
                        continue;
                    }
                    let old = dom.text_content(el);
                    let mut new = REPLACE_CSS_JAVASCRIPT.replace_all(&old, "").into_owned();
                    // The imported CSS can do anything; we just can't allow:
                    new = REPLACE_CSS_IMPORT.replace_all(&new, "").into_owned();
                    if has_sneaky_javascript(&new) {
                        // Something tricky is going on...
                        new = "/* deleted */".to_string();
                    } else {
                        new = remove_sneaky_css_comments(&new);
                    }
                    if new != old {
                        dom.set_text(el, Some(&new));
                    }
                }
                // _bulk_drop(doc, js_styles, strip_elements, with_tail=False)
                for el in js_styles {
                    if dom.is_live(el) {
                        dom.drop_tree(el);
                    }
                }
            }
        }
        if self.comments {
            kill_tags.insert(COMMENT_MARKER.to_string());
        }
        if self.processing_instructions {
            kill_tags.insert(COMMENT_MARKER.to_string());
        }
        if self.style {
            kill_tags.insert("style".to_string());
        }
        if self.inline_style {
            for el in dom.iter_elements(doc) {
                if dom.attr(el, "style").is_some() {
                    dom.set_attr(el, "style", None);
                }
            }
        }
        if self.links {
            kill_tags.insert("link".to_string());
        } else if self.style || self.javascript {
            // We must get rid of included stylesheets if Javascript is not
            // allowed, as you can put Javascript in them. Note this kills
            // alternate stylesheets as well.
            let mut stylesheet_links: Vec<usize> = Vec::new();
            for el in dom.iter_elements(doc) {
                if dom.tag(el) == Some("link")
                    && dom.attr(el, "rel").unwrap_or("").to_lowercase().contains("stylesheet")
                {
                    stylesheet_links.push(el);
                }
            }
            for el in stylesheet_links {
                if dom.is_live(el) {
                    dom.drop_tree(el);
                }
            }
        }
        if self.meta {
            kill_tags.insert("meta".to_string());
        }
        if self.page_structure {
            remove_tags.insert("head".to_string());
            remove_tags.insert("html".to_string());
            remove_tags.insert("title".to_string());
        }
        if self.embedded {
            // Get rid of any <param> tags not inside <applet>/<object>.
            let mut stray_params: Vec<usize> = Vec::new();
            for el in dom.iter_elements(doc) {
                if dom.tag(el) == Some("param") {
                    let mut parent = dom.parent(el);
                    let mut stray = true;
                    while let Some(p) = parent {
                        let tag = dom.tag(p).unwrap_or("").to_string();
                        if tag == "applet" || tag == "object" {
                            stray = false;
                            break;
                        }
                        parent = dom.parent(p);
                    }
                    if stray {
                        stray_params.push(el);
                    }
                }
            }
            for el in stray_params {
                if dom.is_live(el) {
                    dom.drop_tree(el);
                }
            }
            kill_tags.insert("applet".to_string());
            // The alternate contents that are in an iframe are a good
            // fallback:
            for tag in ["iframe", "embed", "layer", "object", "param"] {
                remove_tags.insert(tag.to_string());
            }
        }
        if self.frames {
            for tag in FRAME_TAGS.iter() {
                kill_tags.insert(tag.to_string());
            }
        }
        if self.forms {
            remove_tags.insert("form".to_string());
            for tag in ["button", "input", "select", "textarea"] {
                kill_tags.insert(tag.to_string());
            }
        }
        if self.annoying_tags {
            remove_tags.insert("blink".to_string());
            remove_tags.insert("marquee".to_string());
        }

        // Remove <base> tags whenever <head> is being removed. According to
        // HTML spec, <base> must be in <head>, but browsers may interpret it
        // even when misplaced, allowing URL hijacking attacks.
        if kill_tags.contains("head") || remove_tags.contains("head") {
            kill_tags.insert("base".to_string());
        }

        // Collect the elements to kill/remove in document order (lxml's
        // `for el in doc.iter()` pass).
        let mut to_kill: Vec<usize> = Vec::new();
        let mut to_remove: Vec<usize> = Vec::new();
        for el in dom.iter_elements(doc) {
            let Some(tag) = dom.tag(el).map(str::to_string) else { continue };
            if kill_tags.contains(&tag) {
                to_kill.push(el);
            } else if remove_tags.contains(&tag) {
                to_remove.push(el);
            }
        }
        // Comment/PI pseudo-tags in the kill list.
        if self.comments || self.processing_instructions {
            collect_comment_and_pi_nodes(dom, doc, &mut to_kill);
        }

        // We have to drop the parent-most tag/element, which we can't do.
        // Instead we'll rewrite it (tag = 'div', attrib cleared / cleared).
        if let Some((&first, rest)) = to_remove.split_first() {
            if first == doc {
                dom.set_tag(first, "div");
                dom.clear_attrs(first);
                to_remove = rest.to_vec();
            }
        }
        if let Some((&first, rest)) = to_kill.split_first() {
            if first == doc {
                if dom.tag(first) != Some("html") {
                    dom.set_tag(first, "div");
                }
                dom.clear(doc);
                to_kill = rest.to_vec();
            }
        }

        // Drop the collected elements (drop_tree keeps the tail text, like
        // `strip_elements(with_tail=False)`; drop_tag unwraps, like
        // `strip_tags`).
        for el in to_kill {
            if dom.is_live(el) && el != doc {
                dom.drop_tree(el);
            }
        }
        for el in to_remove {
            if dom.is_live(el) && el != doc {
                dom.drop_tag(el);
            }
        }

        if let Some(allow_tags) = self.allow_tags.clone() {
            // Make sure we do not remove comments/PIs when they are wanted
            // (comments=False in Odoo's configuration keeps them). Comment
            // and PI nodes are never part of the element pass below, so
            // nothing more is needed here.
            let mut bad: Vec<usize> = Vec::new();
            for el in dom.iter_elements(doc) {
                match dom.tag(el).map(str::to_string) {
                    Some(tag) if !allow_tags.contains(&tag) => bad.push(el),
                    _ => {}
                }
            }
            if let Some((&first, rest)) = bad.split_first() {
                if first == doc {
                    dom.set_tag(first, "div");
                    dom.clear_attrs(first);
                    bad = rest.to_vec();
                }
            }
            for el in bad {
                if dom.is_live(el) && el != doc {
                    dom.drop_tag(el);
                }
            }
        }

        // Odoo `_Cleaner.__call__` extras (after the lxml cleaner):
        if self.javascript {
            // etree.strip_attributes(doc, *unsafe_attrs)
            for el in dom.iter_elements(doc) {
                dom.set_attr(el, "data-tooltip-template", None);
                dom.set_attr(el, "data-tooltip-info", None);
            }
        }
        // If we keep attributes but still remove classes.
        if !self.safe_attrs_only && self.strip_classes {
            for el in dom.iter_elements(doc) {
                if dom.attr(el, "class").map(|c| !c.is_empty()).unwrap_or(false) {
                    dom.set_attr(el, "class", None);
                }
            }
        }
        // If we keep the style attribute, sanitize them.
        if !self.style && self.sanitize_style {
            for el in dom.iter_elements(doc) {
                parse_style(dom, el);
            }
        }
    }

    /// `kill_conditional_comments` (the lxml method the Odoo `_Cleaner`
    /// conditionally calls): IE conditional comments basically embed HTML
    /// that the parser doesn't normally see.
    fn kill_conditional_comments(&self, dom: &mut Dom, doc: usize) {
        let mut comment_ids: Vec<usize> = Vec::new();
        collect_comment_and_pi_nodes(dom, doc, &mut comment_ids);
        for el in comment_ids {
            let text = match dom.kind(el) {
                Some(NodeKind::Comment(text)) => text.clone(),
                _ => continue,
            };
            if has_conditional_comment(&text) {
                dom.drop_tree(el);
            }
        }
    }
}

/// Marker standing for comment/PI nodes inside the kill logic.
const COMMENT_MARKER: &str = "\u{0}comment";

fn collect_comment_and_pi_nodes(dom: &Dom, id: usize, out: &mut Vec<usize>) {
    for &child in dom.children_slice(id).iter() {
        if matches!(
            dom.kind(child),
            Some(NodeKind::Comment(_) | NodeKind::ProcessingInstruction(_))
        ) {
            out.push(child);
        }
        collect_comment_and_pi_nodes(dom, child, out);
    }
}

/// `_Cleaner._style_re`.
static STYLE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r#"([\w-]+)\s*:\s*((?:[^;"']|"[^";]*"|'[^';']*')+)"#).unwrap());

/// `_Cleaner._style_whitelist` (base list + the `border-%s-%s` extension).
static STYLE_WHITELIST: Lazy<HashSet<String>> = Lazy::new(|| {
    let base = [
        "font-size", "font-family", "font-weight", "font-style", "background-color", "color",
        "text-align", "line-height", "letter-spacing", "text-transform", "text-decoration",
        "opacity", "float", "vertical-align", "display", "object-fit", "direction",
        "padding", "padding-top", "padding-left", "padding-bottom", "padding-right",
        "margin", "margin-top", "margin-left", "margin-bottom", "margin-right",
        "white-space", "list-style",
        // appearance
        "background-image", "background-position", "background-size", "background-repeat",
        "background-origin",
        // box model
        "border", "border-color", "border-radius", "border-style", "border-width", "border-top",
        "border-bottom", "height", "width", "max-width", "min-width", "min-height",
        // tables
        "border-collapse", "border-spacing", "caption-side", "empty-cells", "table-layout",
    ];
    let mut set: HashSet<String> = base.iter().map(|s| s.to_string()).collect();
    for position in ["top", "bottom", "left", "right"] {
        for attribute in ["style", "color", "width", "left-radius", "right-radius"] {
            set.insert(format!("border-{position}-{attribute}"));
        }
    }
    set
});

/// `_Cleaner.parse_style(el)`: keep the whitelisted style properties, in
/// order, dropping everything else.
fn parse_style(dom: &mut Dom, el: usize) {
    let Some(styling) = dom.attr(el, "style").map(str::to_string) else {
        return;
    };
    // collections.OrderedDict keyed by lower-cased property name.
    let mut valid_styles: indexmap::IndexMap<String, String> = indexmap::IndexMap::new();
    for cap in STYLE_RE.captures_iter(&styling) {
        let key = cap.get(1).map(|m| m.as_str().to_lowercase()).unwrap_or_default();
        let value = cap.get(2).map(|m| m.as_str().to_string()).unwrap_or_default();
        if STYLE_WHITELIST.contains(&key) {
            valid_styles.insert(key, value);
        }
    }
    if !valid_styles.is_empty() {
        let new_style = valid_styles
            .iter()
            .map(|(key, value)| format!("{key}:{value}"))
            .collect::<Vec<_>>()
            .join("; ");
        dom.set_attr(el, "style", Some(&new_style));
    } else {
        dom.set_attr(el, "style", None);
    }
}

/// Compare two attribute sets for equality (used to detect the default
/// `safe_attrs`).
fn same_set(a: &HashSet<String>, b: &HashSet<&'static str>) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.contains(x.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_has_conditional_comment() {
        assert!(has_conditional_comment("[if gte IE 4]>"));
        assert!(has_conditional_comment("[if IE]>"));
        assert!(!has_conditional_comment("[endif]--"));
        assert!(!has_conditional_comment("no comment here"));
    }

    #[test]
    fn test_has_javascript_scheme() {
        // NOTE: like in lxml, the whitespace-obfuscated variant is only caught
        // after `_remove_javascript_link` stripped the whitespace.
        assert!(has_javascript_scheme("javascript:alert(1)"));
        assert!(has_javascript_scheme("vbscript:msgbox(\"XSS\")"));
        assert!(!has_javascript_scheme("http://example.com"));
        assert!(!has_javascript_scheme("data:image/png;base64,AAAA"));
        assert!(has_javascript_scheme("data:image/svg+xml;base64,AAAA"));
    }

    #[test]
    fn test_remove_javascript_link() {
        assert_eq!(remove_javascript_link("http://ok.com"), "http://ok.com");
        assert_eq!(remove_javascript_link("javascript:alert(1)"), "");
        assert_eq!(remove_javascript_link("jav\tascript:alert(1)"), "");
        assert_eq!(remove_javascript_link("%6A%61vascript:alert(1)"), "");
    }

    #[test]
    fn test_style_whitelist_parsing() {
        let mut dom = Dom::parse_html(
            r#"<span style="position: fixed; top: 0px; background-color: red;">x</span>"#,
            false,
        );
        let el = dom.iter_elements(dom.root())[0];
        parse_style(&mut dom, el);
        // position and top are not in the whitelist
        assert!(dom.attr(el, "style").unwrap().contains("background-color:red"));
        assert!(!dom.attr(el, "style").unwrap().contains("position"));
        assert!(!dom.attr(el, "style").unwrap().contains("top"));
    }
}
