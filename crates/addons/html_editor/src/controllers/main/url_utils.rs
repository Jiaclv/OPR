//! The `urllib.parse` subset `controllers/main.py` needs (module-level
//! helpers of this controller unit): `urljoin` and `urlparse(...).path`.
//!
//! Ported from CPython's `Lib/urllib/parse.py` like the ORM units port
//! `difflib`: this is standard library behaviour, not invented logic. The
//! deliberate subset (documented in the status file): the `;` path
//! parameters are kept inside the path (Odoo routes never carry them), and
//! everything outside `uses_relative` is returned unchanged, exactly like
//! Python.

/// `uses_relative` (parse.py: only these schemes are resolved).
const USES_RELATIVE: &[&str] = &["", "ftp", "http", "https", "sftp", "shttp", "ws", "wss"];

/// `uses_netloc` (parse.py: schemes carrying a `//host` part).
const USES_NETLOC: &[&str] = &[
    "", "ftp", "http", "https", "sftp", "shttp", "ws", "wss", "gopher", "nntp", "postgres",
    "prospero", "telnet",
];

/// The split of a URL, as `urllib.parse.urlsplit` gives it (`params` is not
/// separated — see the module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitUrl {
    pub scheme: String,
    pub netloc: String,
    pub path: String,
    pub query: String,
    pub fragment: String,
}

fn is_scheme_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.'
}

/// `urlsplit(url, scheme=default)` (parse.py:1135): split at the first `#`,
/// then `?`, then extract the scheme and the `//netloc`. The scheme is
/// lowercased, like Python's.
pub fn urlsplit(url: &str, default_scheme: &str) -> SplitUrl {
    let mut rest = url;
    let mut fragment = "";
    if let Some(i) = rest.find('#') {
        fragment = &rest[i + 1..];
        rest = &rest[..i];
    }
    let mut query = "";
    if let Some(i) = rest.find('?') {
        query = &rest[i + 1..];
        rest = &rest[..i];
    }
    // the scheme: `ALPHA (ALPHA / DIGIT / "+" / "-" / ".")* ":"`
    let mut scheme = "";
    if let Some(i) = rest.find(':') {
        let head = &rest[..i];
        if i > 1
            && head.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && head.chars().skip(1).all(is_scheme_char)
        {
            scheme = head;
            rest = &rest[i + 1..];
        }
    }
    let scheme = if scheme.is_empty() { default_scheme.to_lowercase() } else { scheme.to_lowercase() };
    let mut netloc = "";
    if let Some(stripped) = rest.strip_prefix("//") {
        let end = stripped.find(['/', '?', '#']).unwrap_or(stripped.len());
        netloc = &stripped[..end];
        rest = &stripped[end..];
    }
    SplitUrl {
        scheme,
        netloc: netloc.to_string(),
        path: rest.to_string(),
        query: query.to_string(),
        fragment: fragment.to_string(),
    }
}

/// `urlparse(url).path`.
pub fn urlparse_path(url: &str) -> String {
    urlsplit(url, "").path
}

/// `urlunparse((scheme, netloc, path, params, query, fragment))` for the
/// shapes this module builds (an empty `params`; a non-empty `netloc` for
/// the netloc schemes, both empty for the relative merge).
fn urlunparse(scheme: &str, netloc: &str, path: &str, query: &str, fragment: &str) -> String {
    let mut out = String::new();
    if !netloc.is_empty() {
        // `urlunsplit`: a netloc forces the leading '/' of the path
        if !scheme.is_empty() {
            out += scheme;
            out += ":";
        }
        out += "//";
        out += netloc;
        if !path.starts_with('/') {
            out += "/";
        }
        out += path;
    } else if !scheme.is_empty() {
        out += scheme;
        out += ":";
        out += path;
    } else {
        out += path;
    }
    if !query.is_empty() {
        out += "?";
        out += query;
    }
    if !fragment.is_empty() {
        out += "#";
        out += fragment;
    }
    out
}

/// `urllib.parse.urljoin(base, url)`: make `url` absolute against `base`
/// (main.py:320, `urljoin(href_base, src)` in `get_image_info`).
pub fn urljoin(base: &str, url: &str) -> String {
    if base.is_empty() {
        return url.to_string();
    }
    if url.is_empty() {
        return base.to_string();
    }
    let b = urlsplit(base, "");
    let u = urlsplit(url, &b.scheme);
    if u.scheme != b.scheme || !USES_RELATIVE.contains(&u.scheme.as_str()) {
        return url.to_string();
    }
    let mut netloc = u.netloc.clone();
    if USES_NETLOC.contains(&u.scheme.as_str()) {
        if !u.netloc.is_empty() {
            return urlunparse(&u.scheme, &u.netloc, &u.path, &u.query, &u.fragment);
        }
        netloc = b.netloc.clone();
    }
    if u.path.is_empty() {
        // Python: `if not path and not params` — the base path, the base
        // query only when the url carries none.
        let query = if u.query.is_empty() { b.query.clone() } else { u.query.clone() };
        return urlunparse(&u.scheme, &netloc, &b.path, &query, &u.fragment);
    }
    // `base_parts`: the base segments without the last one (a trailing '/'
    // keeps the empty last segment).
    let mut base_parts: Vec<&str> = b.path.split('/').collect();
    if !b.path.ends_with('/') {
        base_parts.pop();
    }
    let mut segments: Vec<String>;
    if u.path.starts_with('/') {
        // absolute path: the interior empties are kept, like Python
        segments = u.path.split('/').map(str::to_string).collect();
    } else {
        let parts: Vec<&str> = u.path.split('/').collect();
        let (head, last) = parts.split_at(parts.len() - 1);
        segments = Vec::with_capacity(base_parts.len() + head.len() + 1);
        segments.extend(base_parts.iter().map(|s| s.to_string()));
        segments.extend(head.iter().map(|s| s.to_string()));
        segments.push(last[0].to_string());
        // Python: `segments[1:-1] = filter(None, segments[1:-1])`
        if segments.len() >= 2 {
            let middle: Vec<String> = segments[1..segments.len() - 1]
                .iter()
                .filter(|s| !s.is_empty())
                .cloned()
                .collect();
            segments.splice(1..segments.len() - 1, middle);
        }
    }
    if u.path.ends_with('.') || u.path.ends_with("..") {
        segments.push(String::new());
    }
    // the dot-segment resolution of `segments[1:]`
    let mut resolved: Vec<String> = Vec::new();
    for segment in segments.iter().skip(1) {
        match segment.as_str() {
            ".." => {
                resolved.pop();
            }
            "." => {}
            other => resolved.push(other.to_string()),
        }
    }
    if matches!(segments.last().map(String::as_str), Some(".") | Some("..")) {
        resolved.push(String::new());
    }
    let path = if resolved.is_empty() { "/".to_string() } else { resolved.join("/") };
    urlunparse(&u.scheme, &netloc, &path, &u.query, &u.fragment)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The urljoin behaviours `get_image_info` relies on (values produced by
    /// running the Python `urllib.parse`).
    #[test]
    fn test_urljoin() {
        assert_eq!(
            urljoin("http://localhost:8069/web#id=3", "/web/image/42"),
            "http://localhost:8069/web/image/42"
        );
        // a different scheme: returned unchanged
        assert_eq!(
            urljoin("http://localhost:8069/web#id=3", "https://www.example.com/a.png"),
            "https://www.example.com/a.png"
        );
        // protocol relative: the base scheme is prepended
        assert_eq!(
            urljoin("http://localhost:8069/web#id=3", "//cdn.example.com/a.png"),
            "http://cdn.example.com/a.png"
        );
        // relative paths resolve against the base directory
        assert_eq!(urljoin("http://localhost:8069/web", "image/42"), "http://localhost:8069/image/42");
        assert_eq!(
            urljoin("http://localhost:8069/web/", "image/42"),
            "http://localhost:8069/web/image/42"
        );
        assert_eq!(urljoin("https://a.test/p/q", "r/s.png"), "https://a.test/p/r/s.png");
        // an empty base or url
        assert_eq!(urljoin("", "/web/image/42"), "/web/image/42");
        assert_eq!(urljoin("", "http://x.test/a.png"), "http://x.test/a.png");
        assert_eq!(urljoin("http://localhost:8069/web#id=3", ""), "http://localhost:8069/web#id=3");
        // dot segments
        assert_eq!(urljoin("https://a.test/p/q", "../s.png"), "https://a.test/s.png");
        assert_eq!(urljoin("https://a.test/p/q", "./s.png"), "https://a.test/p/s.png");
    }

    /// `urlparse(url).path`.
    #[test]
    fn test_urlparse_path() {
        assert_eq!(urlparse_path("http://localhost:8069/web/image/42"), "/web/image/42");
        assert_eq!(urlparse_path("http://localhost:8069/web#id=3"), "/web");
        assert_eq!(urlparse_path("/web/image/42?unique=x"), "/web/image/42");
        assert_eq!(urlparse_path("//cdn.example.com/a.png#f"), "/a.png");
        assert_eq!(urlparse_path("image/42"), "image/42");
        assert_eq!(urlparse_path(""), "");
    }
}
