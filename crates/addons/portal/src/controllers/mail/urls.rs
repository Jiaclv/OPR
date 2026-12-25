//! The `werkzeug.urls` / `urllib.parse` primitives the portal controllers
//! lean on (`urls.url_quote`, `urls.url_parse` + `URL.replace/decode_query/
//! to_url`, `urls.url_encode`): `odoo_tools::urls` only ports `urljoin`, and
//! `odoo_http::requestlib` only the flat `url_encode`, so the pieces the
//! Python controllers use live here.
//!
//! The encoding matches `odoo_http::requestlib::url_encode` (the
//! `urlencoding` crate, space as `%20`) — the same choice every ported
//! controller makes; werkzeug's default would be `quote_plus` (space as `+`).

/// `werkzeug.urls.url_quote(string, safe='/')`: percent-encode a string for
/// use in an URL. The unreserved characters (`A-Z a-z 0-9 _ . - ~`) and the
/// `safe` set stay as they are, everything else is `%XX`-escaped (UTF-8).
pub fn url_quote(string: &str, safe: &str) -> String {
    let mut out = String::with_capacity(string.len());
    for byte in string.bytes() {
        let keep = byte.is_ascii_alphanumeric()
            || matches!(byte, b'_' | b'.' | b'-' | b'~')
            || safe.as_bytes().contains(&byte);
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `url_quote(s, safe='')` over UTF-8 bytes: the encoding side of the query
/// pairs (`urlencoding::encode`, the `odoo_http::requestlib::url_encode`
/// convention — the crate is not a dependency of this unit, so the same
/// percent-encoding is spelled out here).
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// `werkzeug.urls.url_encode(params, sort=False)`: encode `(key, value)`
/// pairs; `sort=True` sorts by `(key, value)` (mail.py's
/// `urls.url_encode(url_params, sort=True)`).
pub fn url_encode_pairs(pairs: &[(String, String)], sort: bool) -> String {
    let mut pairs: Vec<&(String, String)> = pairs.iter().collect();
    if sort {
        // `sorted(query.items())`: by key, then by value
        pairs.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
    }
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// `werkzeug.urls.url_parse(url)`: the parts of an URL the controllers use
/// (the scheme / netloc / path / query / fragment split of `SplitResult`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedUrl {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

impl ParsedUrl {
    /// Split an URL like `urllib.parse.urlsplit` (the werkzeug `url_parse`
    /// core): the scheme before the first `:` when it looks like one, the
    /// `//netloc`, then the first `#` fragment and the first `?` query.
    pub fn parse(url: &str) -> ParsedUrl {
        let url = url.trim_matches(|c: char| c <= ' ');
        let mut scheme = String::new();
        let mut rest = url;
        if let Some((head, tail)) = url.split_once(':') {
            let is_scheme = !head.is_empty()
                && head.starts_with(|c: char| c.is_ascii_alphabetic())
                && head.chars().all(|c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
            if is_scheme {
                scheme = head.to_lowercase();
                rest = tail;
            }
        }
        let mut netloc = String::new();
        if let Some(stripped) = rest.strip_prefix("//") {
            let end = stripped
                .find(|c| c == '/' || c == '?' || c == '#')
                .unwrap_or(stripped.len());
            netloc = stripped[..end].to_string();
            rest = &stripped[end..];
        }
        let (rest, fragment) = match rest.split_once('#') {
            Some((before, after)) => (before, after.to_string()),
            None => (rest, String::new()),
        };
        let (path, query) = match rest.split_once('?') {
            Some((before, after)) => (before.to_string(), after.to_string()),
            None => (rest.to_string(), String::new()),
        };
        ParsedUrl { scheme, netloc, path, query, fragment }
    }

    /// `url.decode_query()`: the query string as `(key, value)` pairs,
    /// percent-decoded with `+` as space (`parse_qsl(keep_blank_values=True)`,
    /// like the werkzeug `MultiDict`).
    pub fn decode_query(&self) -> Vec<(String, String)> {
        decode_query(&self.query)
    }

    /// `url.replace(query=..)` + `url.to_url()`: rebuild the URL with another
    /// query string (the other parts are kept verbatim).
    pub fn replace_query(&self, query: &str) -> String {
        let mut url = String::new();
        if !self.netloc.is_empty() || self.path.starts_with("//") {
            if !self.path.is_empty() && !self.path.starts_with('/') {
                url.push('/');
            }
            url.push_str("//");
            url.push_str(&self.netloc);
        }
        url.push_str(&self.path);
        if !self.scheme.is_empty() {
            url = format!("{}:{}", self.scheme, url);
        }
        if !query.is_empty() {
            url.push('?');
            url.push_str(query);
        }
        if !self.fragment.is_empty() {
            url.push('#');
            url.push_str(&self.fragment);
        }
        url
    }

    /// `url.to_url()`.
    pub fn to_url(&self) -> String {
        self.replace_query(&self.query)
    }
}

/// `urllib.parse.parse_qsl(query, keep_blank_values=True)`: the
/// percent-decoded `(key, value)` pairs of a raw query string.
pub fn decode_query(query: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for part in query.split('&') {
        if part.is_empty() {
            continue;
        }
        let (key, value) = match part.split_once('=') {
            Some((key, value)) => (key, value),
            None => (part, ""),
        };
        pairs.push((percent_decode(key), percent_decode(value)));
    }
    pairs
}

/// `urllib.parse.unquote_plus`: `%XX` escapes and `+` as space.
fn percent_decode(text: &str) -> String {
    let replaced = text.replace('+', " ");
    let bytes = replaced.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `url_quote`: the safe set, the percent escapes, UTF-8.
    #[test]
    fn test_url_quote() {
        assert_eq!(url_quote("Account deleted!", "/"), "Account%20deleted%21");
        assert_eq!(url_quote("a/b/c", "/"), "a/b/c");
        assert_eq!(url_quote("a/b/c", ""), "a%2Fb%2Fc");
        assert_eq!(url_quote("_-~.", "/"), "_-~.");
        assert_eq!(url_quote("100%", ""), "100%25");
        assert_eq!(url_quote("café", ""), "caf%C3%A9");
    }

    /// `url_parse` + `to_url`: the round trip of a full URL.
    #[test]
    fn test_url_parse() {
        let url = ParsedUrl::parse("https://example.com/shop?page=2&x=a#top");
        assert_eq!(url.scheme, "https");
        assert_eq!(url.netloc, "example.com");
        assert_eq!(url.path, "/shop");
        assert_eq!(url.query, "page=2&x=a");
        assert_eq!(url.fragment, "top");
        assert_eq!(url.to_url(), "https://example.com/shop?page=2&x=a#top");
        // a relative path without scheme/netloc
        let url = ParsedUrl::parse("/my/orders?page=2");
        assert_eq!(url.path, "/my/orders");
        assert_eq!(url.query, "page=2");
        assert_eq!(url.to_url(), "/my/orders?page=2");
    }

    /// `decode_query`: pairs, `+` as space, blank values kept, no-value keys.
    #[test]
    fn test_decode_query() {
        assert_eq!(
            decode_query("a=1&b=hello+world&c=&d"),
            vec![
                ("a".to_string(), "1".to_string()),
                ("b".to_string(), "hello world".to_string()),
                ("c".to_string(), String::new()),
                ("d".to_string(), String::new()),
            ]
        );
        assert_eq!(decode_query("%20x%3D%26"), vec![(" x=&".to_string(), String::new())]);
        // invalid escapes stay verbatim, like unquote's errors='replace'
        assert_eq!(decode_query("a=%ZZ"), vec![("a".to_string(), "%ZZ".to_string())]);
    }

    /// `replace_query`: only the query changes.
    #[test]
    fn test_replace_query() {
        let url = ParsedUrl::parse("https://example.com/shop?old=1#frag");
        assert_eq!(url.replace_query("new=2"), "https://example.com/shop?new=2#frag");
        let url = ParsedUrl::parse("/my");
        assert_eq!(url.replace_query("a=1"), "/my?a=1");
    }

    /// `url_encode_pairs`: the `sort=True` of mail.py, the skipped `None`
    /// values (`url_encode` skips nulls), the escaping.
    #[test]
    fn test_url_encode_pairs() {
        let pairs = vec![
            ("hash".to_string(), "abc".to_string()),
            ("pid".to_string(), "3".to_string()),
        ];
        assert_eq!(url_encode_pairs(&pairs, true), "hash=abc&pid=3");
        let reversed = vec![pairs[1].clone(), pairs[0].clone()];
        assert_eq!(url_encode_pairs(&reversed, true), "hash=abc&pid=3");
        assert_eq!(url_encode_pairs(&reversed, false), "pid=3&hash=abc");
        let escaped = vec![("q".to_string(), "a b&c=d".to_string())];
        assert_eq!(url_encode_pairs(&escaped, false), "q=a%20b%26c%3Dd");
    }
}
