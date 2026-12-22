//! Port of the `urllib.parse` pieces `odoo/tests/common.py` imports (L42):
//! `parse_qsl`, `urlencode`, `urljoin`, `urlsplit`, `urlunsplit`.
//!
//! The crate carries no `url` dependency of its own and the code that uses
//! these helpers compares the *split* results (Python namedtuples), so the
//! functions are ported over strings like the Python originals: no
//! normalization happens here (`urlsplit` does not resolve `..` segments or
//! lowercase the host, unlike a URL parser).

/// The result of `urlsplit` (`urllib.parse.SplitResult`): a plain struct with
/// the five string components, compared field by field like the Python
/// namedtuple in `assertURLEqual`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SplitResult {
    /// `s.scheme`.
    pub scheme: String,
    /// `s.netloc` (`host[:port]`).
    pub netloc: String,
    /// `s.path`.
    pub path: String,
    /// `s.query`.
    pub query: String,
    /// `s.fragment`.
    pub fragment: String,
}

impl std::fmt::Display for SplitResult {
    /// `urlunsplit(s)` — the components joined back (empty separators dropped
    /// like the Python).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&urlunsplit(self))
    }
}

impl SplitResult {
    /// `s.hostname`: the netloc lower-cased, without the userinfo and the
    /// port (`urllib.parse.SplitResult.hostname` — empty for no netloc).
    pub fn hostname(&self) -> String {
        let mut host = self.netloc.as_str();
        // the userinfo runs until the last '@' (an IPv6 host keeps brackets)
        if let Some(at) = host.rfind('@') {
            host = &host[at + 1..];
        }
        // the port runs after the last ':' that is outside brackets
        if !host.starts_with('[') {
            if let Some((before, port)) = host.rsplit_once(':') {
                if port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() {
                    host = before;
                }
            }
        } else if let Some(end) = host.find(']') {
            host = &host[..=end];
        }
        host.to_ascii_lowercase()
    }
}

/// `urllib.parse.urlsplit(url)` (common.py uses it on http(s) URLs only).
pub fn urlsplit(url: &str) -> SplitResult {
    let mut split = SplitResult::default();
    // `url, fragment = url.split('#', 1)` — the fragment splits off first.
    let (rest, fragment) = match url.split_once('#') {
        Some((rest, fragment)) => (rest, fragment),
        None => (url, ""),
    };
    split.fragment = fragment.to_string();

    // the scheme: `[a-zA-Z][a-zA-Z0-9+.-]*:` — only when the characters
    // before the ':' are a valid scheme (Python falls back to a path).
    let mut rest = rest;
    if let Some(colon) = rest.find(':') {
        let head = &rest[..colon];
        let mut chars = head.chars();
        let valid = match chars.next() {
            Some(c) if c.is_ascii_alphabetic() => chars.all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.'),
            _ => false,
        };
        if valid {
            split.scheme = head.to_string();
            rest = &rest[colon + 1..];
        }
    }

    // `if url[:2] == '//': netloc, url = _splitnetloc(url, 2)`
    let mut netloc = "";
    let mut path = rest;
    if let Some(after) = rest.strip_prefix("//") {
        let end = after
            .find(|c| c == '/' || c == '?' || c == '#')
            .unwrap_or(after.len());
        netloc = &after[..end];
        path = &after[end..];
    }

    // `path, query = url.split('?', 1)`
    let (path, query) = match path.split_once('?') {
        Some((path, query)) => (path, query),
        None => (path, ""),
    };

    split.netloc = netloc.to_string();
    split.path = path.to_string();
    split.query = query.to_string();
    split
}

/// `urllib.parse.urlunsplit(parts)`.
pub fn urlunsplit(parts: &SplitResult) -> String {
    let mut url = String::new();
    if !parts.scheme.is_empty() || !parts.netloc.is_empty() {
        // `if scheme or netloc: url += scheme + '://'` — Python adds `://`
        // whenever the netloc is present (and the scheme when either is).
        if !parts.scheme.is_empty() {
            url.push_str(&parts.scheme);
            url.push(':');
        }
        url.push_str("//");
        url.push_str(&parts.netloc);
    } else if !parts.scheme.is_empty() {
        url.push_str(&parts.scheme);
        url.push(':');
    }
    url.push_str(&parts.path);
    // a `?` is kept when the query is non-empty or the path ends in `#`.
    if !parts.query.is_empty() || (!parts.path.is_empty() && parts.path.ends_with('#')) {
        url.push('?');
        url.push_str(&parts.query);
    }
    if !parts.fragment.is_empty() {
        url.push('#');
        url.push_str(&parts.fragment);
    }
    url
}

/// `urllib.parse.urljoin(base, url)` for the URLs the test framework joins
/// (an http(s) base and absolute-path or absolute or relative references).
/// The base is always an absolute http URL here (`base_url()`), so the port
/// implements the same five cases the Python algorithm resolves to for them:
/// the reference's own absolute URL, its network-location override, the
/// absolute path replacement, the relative-path merge with `.`/`..` segments
/// removed, and the empty reference (the base itself).
pub fn urljoin(base: &str, url: &str) -> String {
    if url.is_empty() {
        return base.to_string();
    }
    let base_parts = urlsplit(base);
    let url_parts = urlsplit(url);
    // Python parses the reference with `urlparse(url, scheme=bscheme)`: an
    // absent scheme defaults to the base one.
    let scheme = if url_parts.scheme.is_empty() {
        base_parts.scheme.clone()
    } else {
        url_parts.scheme.clone()
    };
    if scheme != base_parts.scheme {
        // a different scheme is returned as-is (Python: `scheme not in
        // uses_relative` or a scheme mismatch returns the url).
        return url.to_string();
    }
    // `if scheme in uses_netloc: if netloc: return urlunparse(...)` — an
    // explicit netloc replaces the base one entirely.
    if !url_parts.netloc.is_empty() {
        let mut parts = url_parts.clone();
        parts.scheme = scheme;
        return urlunsplit(&parts);
    }
    let netloc = base_parts.netloc.clone();
    if url_parts.path.is_empty() {
        // no path: the base path is kept, only the query/fragment are taken.
        let mut parts = SplitResult {
            scheme: scheme.clone(),
            netloc,
            path: base_parts.path.clone(),
            query: url_parts.query.clone(),
            fragment: url_parts.fragment.clone(),
        };
        if url_parts.query.is_empty() {
            parts.query = base_parts.query.clone();
        }
        return urlunsplit(&parts);
    }
    if url_parts.path.starts_with('/') {
        // absolute path: replaces the base path.
        let parts = SplitResult {
            scheme,
            netloc,
            path: url_parts.path.clone(),
            query: url_parts.query.clone(),
            fragment: url_parts.fragment.clone(),
        };
        return urlunsplit(&parts);
    }
    // relative path: merged against the base path's directory, then the
    // `.`/`..` segments are resolved (the algorithm of the Python urljoin).
    let mut base_segments: Vec<&str> = base_parts.path.split('/').collect();
    if base_segments.last() != Some(&"") {
        // drop the last segment (the "file" part of the base path)
        base_segments.pop();
    }
    let mut resolved: Vec<String> = base_segments.into_iter().map(str::to_string).collect();
    for segment in url_parts.path.split('/') {
        match segment {
            ".." => {
                // `..` pops, but never above the root (the leading '')
                if resolved.len() > 1 {
                    resolved.pop();
                }
            }
            "." => {}
            other => resolved.push(other.to_string()),
        }
    }
    let mut path = resolved.join("/");
    if path.is_empty() {
        path = "/".to_string();
    } else if !path.starts_with('/') {
        path.insert(0, '/');
    }
    let parts = SplitResult {
        scheme,
        netloc,
        path,
        query: url_parts.query.clone(),
        fragment: url_parts.fragment.clone(),
    };
    urlunsplit(&parts)
}

/// `urllib.parse.unquote(s, encoding='utf-8', errors='replace')` with
/// `plus_as_space`: `%XX` escapes are decoded, invalid escapes kept as-is
/// (the Python behaviour); `+` becomes a space when asked (parse_qsl does).
fn unquote(s: &str, plus_as_space: bool) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = bytes.get(i + 1..i + 3).unwrap_or(&[]);
                if hex.len() == 2 {
                    let high = (hex[0] as char).to_digit(16);
                    let low = (hex[1] as char).to_digit(16);
                    if let (Some(high), Some(low)) = (high, low) {
                        out.push((high * 16 + low) as u8);
                        i += 3;
                        continue;
                    }
                }
                // invalid escape: Python's unquote keeps the '%'.
                out.push(b'%');
                i += 1;
            }
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `urllib.parse.quote_plus(s)` — the `urlencode` quoting: space becomes
/// `'+'`, letters/digits and `_.-~` are kept, everything else is `%XX`
/// escaped over UTF-8.
fn quote_plus(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        match byte {
            b' ' => out.push('+'),
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(byte as char)
            }
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// `urllib.parse.parse_qsl(qs)` with the defaults (`keep_blank_values=False`):
/// split on `&`, each element on the first `=`; pairs without `=` or with an
/// empty value are dropped.
pub fn parse_qsl(qs: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for element in qs.split('&') {
        if element.is_empty() {
            continue;
        }
        let (key, value) = match element.split_once('=') {
            Some((key, value)) => (key, value),
            // `nv = k, None` — dropped without keep_blank_values.
            None => continue,
        };
        if value.is_empty() {
            continue;
        }
        pairs.push((unquote(key, true), unquote(value, true)));
    }
    pairs
}

/// `urllib.parse.urlencode(pairs)` — the `quote_via=quote_plus` encoding of
/// `(key, value)` pairs.
pub fn urlencode(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{}={}", quote_plus(key), quote_plus(value)))
        .collect::<Vec<_>>()
        .join("&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_urlsplit_shapes() {
        let s = urlsplit("https://api.example.com/v1/items?limit=2&page=0#frag");
        assert_eq!(s.scheme, "https");
        assert_eq!(s.netloc, "api.example.com");
        assert_eq!(s.path, "/v1/items");
        assert_eq!(s.query, "limit=2&page=0");
        assert_eq!(s.fragment, "frag");

        // a relative reference has an empty scheme and netloc
        let s = urlsplit("/web/login?db=x");
        assert!(s.scheme.is_empty());
        assert!(s.netloc.is_empty());
        assert_eq!(s.path, "/web/login");
        assert_eq!(s.query, "db=x");

        // a single-letter scheme is still a scheme; the rest is the path
        // (Python keeps it as-is, no leading slash is added)
        let s = urlsplit("a:b/c");
        assert_eq!(s.scheme, "a");
        assert_eq!(s.path, "b/c");

        // empty url: every part empty (the `urlsplit('')` of
        // parse_http_location)
        assert_eq!(urlsplit(""), SplitResult::default());
    }

    #[test]
    fn test_urlunsplit_round_trip() {
        let s = SplitResult {
            scheme: "http".to_string(),
            netloc: "127.0.0.1:8069".to_string(),
            path: "/xmlrpc/2/".to_string(),
            query: String::new(),
            fragment: String::new(),
        };
        assert_eq!(urlunsplit(&s), "http://127.0.0.1:8069/xmlrpc/2/");
        assert_eq!(urlunsplit(&urlsplit("http://h/p?q=1#f")), "http://h/p?q=1#f");
    }

    #[test]
    fn test_urljoin_forms() {
        let base = "http://127.0.0.1:8069";
        assert_eq!(urljoin(base, "/xmlrpc/2/"), "http://127.0.0.1:8069/xmlrpc/2/");
        assert_eq!(urljoin(base, "web/login"), "http://127.0.0.1:8069/web/login");
        assert_eq!(urljoin(base, "http://other/x?y=1"), "http://other/x?y=1");
        assert_eq!(urljoin(base, ""), base);
        // dot segments are resolved
        assert_eq!(urljoin("http://h/a/b/c", "../d"), "http://h/a/d");
        // query/fragment-only references keep the base path
        assert_eq!(urljoin("http://h/a/b?q=1", "?z=2"), "http://h/a/b?z=2");
    }

    #[test]
    fn test_parse_qsl_and_urlencode() {
        // blank values are dropped (keep_blank_values defaults to False)
        let pairs = parse_qsl("a=1&b=&c&d=x%20y&e=a+b");
        assert_eq!(pairs.len(), 3);
        assert_eq!(pairs[0], ("a".to_string(), "1".to_string()));
        assert_eq!(pairs[1], ("d".to_string(), "x y".to_string()));
        assert_eq!(pairs[2], ("e".to_string(), "a b".to_string()));
        // the normalization of parse_http_location: encode back
        assert_eq!(urlencode(&pairs), "a=1&d=x+y&e=a+b");
        // an invalid escape is kept as-is
        assert_eq!(parse_qsl("k=%zz"), vec![("k".to_string(), "%zz".to_string())]);
    }
}
