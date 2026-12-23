//! Port of `odoo/addons/mail/tools/attachment.py` (unit
//! mail-tls-attachment).
//!
//! `re.findall` → `regex::Regex` compiled once; the Python `set` becomes an
//! ordered `BTreeSet<i64>` (the ids are only browsed, never iterated in a
//! meaningful order).

use std::collections::BTreeSet;
use std::sync::LazyLock;

// every ported file starts with the prelude, even this pure-logic one that
// touches no `Value`
#[allow(unused_imports)]
use odoo::prelude::*;
use regex::Regex;

/// `/web/(?:content|image)/([0-9]+)`: the attachment links of the html.
static ATTACHMENT_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/web/(?:content|image)/([0-9]+)").expect("valid regex"));

/// `extract_attachment_ids_from_html(html)`: Return the set of attachments
/// ids present as link in the html.
pub fn extract_attachment_ids_from_html(html: &str) -> BTreeSet<i64> {
    ATTACHMENT_LINK
        .captures_iter(html)
        .filter_map(|captures| captures[1].parse::<i64>().ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The content and image links of a mail body are collected, deduplicated.
    #[test]
    fn collects_content_and_image_ids() {
        let html = r#"<p>Hello
            <img src="/web/image/42">
            <a href="/web/content/42?download=true">attachment</a>
            <img src="/web/image/7"/>
            <a href="/web/content/123456789012345">big id</a>
        </p>"#;
        let ids = extract_attachment_ids_from_html(html);
        assert_eq!(ids, BTreeSet::from([42, 7, 123456789012345]));

        // the same id twice is one entry (a set)
        let ids = extract_attachment_ids_from_html("/web/content/3 /web/image/3");
        assert_eq!(ids, BTreeSet::from([3]));

        assert!(extract_attachment_ids_from_html("<p>no links here</p>").is_empty());
        assert!(extract_attachment_ids_from_html("").is_empty());
    }

    /// Only `/web/content` and `/web/image` count; other url shapes are not
    /// attachment links.
    #[test]
    fn only_attachment_links() {
        let ids = extract_attachment_ids_from_html(
            r#"/web/image/website/1/logo /web/content/ /web/image/ 9 /other/content/12 /web/attachment/5"#,
        );
        assert!(ids.is_empty(), "{ids:?}");
    }
}
