//! Port of `odoo/tools/urls.py` (unit: tools-b).
//!
//! `urljoin` joins a trusted base URL with a relative URL safely (RFC 3986
//! style joining with dot-segment and scheme/host checks). The `urllib.parse`
//! primitives it needs (`urlsplit`/`urlunsplit`, percent-decoding) are
//! implemented below; the `url` crate normalises too much to be used for this.

use odoo::prelude::*;
use once_cell::sync::Lazy;
use percent_encoding::percent_decode_str;
use regex::Regex;

/// The `/+` normalisation pattern (`re.sub(r'/+', '/', path)`).
static MULTI_SLASH_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"/+").unwrap());

/// The result of splitting an URL, the `urllib.parse.SplitResult`.
#[derive(Debug, Clone, Default, PartialEq)]
struct SplitUrl {
    scheme: String,
    netloc: String,
    path: String,
    query: String,
    fragment: String,
}

/// A scheme is `[a-z][a-z0-9+.-]*` after lowering (urllib.parse's rule).
fn _is_valid_scheme(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() => {}
        _ => return false,
    }
    s.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '-' || c == '.')
}

/// `urllib.parse.urlsplit` (generic, non-special-scheme rules): strip C0
/// controls and spaces at both ends, remove tab/CR/LF anywhere, split off the
/// scheme, then the `//netloc`, then the fragment (first `#`) and the query
/// (first `?`).
fn _urlsplit(url: &str) -> SplitUrl {
    let url = url.trim_matches(|c: char| c <= ' ').replace(['\t', '\r', '\n'], "");
    let mut scheme = String::new();
    let mut rest = url;
    if let Some(i) = rest.find(':') {
        if i > 0 && _is_valid_scheme(&rest[..i]) {
            scheme = rest[..i].to_lowercase();
            rest = rest[i + 1..].to_string();
        }
    }
    let mut netloc = String::new();
    if let Some(stripped) = rest.strip_prefix("//") {
        let end = stripped
            .find(|c| c == '/' || c == '?' || c == '#')
            .unwrap_or(stripped.len());
        netloc = stripped[..end].to_string();
        rest = stripped[end..].to_string();
    }
    let (rest, fragment) = match rest.split_once('#') {
        Some((before, after)) => (before.to_string(), after.to_string()),
        None => (rest, String::new()),
    };
    let (path, query) = match rest.split_once('?') {
        Some((before, after)) => (before.to_string(), after.to_string()),
        None => (rest, String::new()),
    };
    SplitUrl { scheme, netloc, path, query, fragment }
}

/// `urllib.parse.urlunsplit`.
fn _urlunsplit(split: &SplitUrl) -> String {
    let mut url = String::new();
    if !split.netloc.is_empty() || split.path.starts_with("//") {
        if !split.path.is_empty() && !split.path.starts_with('/') {
            url.push('/');
        }
        url.push_str("//");
        url.push_str(&split.netloc);
    }
    url.push_str(&split.path);
    if !split.scheme.is_empty() {
        url = format!("{}:{}", split.scheme, url);
    }
    if !split.query.is_empty() {
        url.push('?');
        url.push_str(&split.query);
    }
    if !split.fragment.is_empty() {
        url.push('#');
        url.push_str(&split.fragment);
    }
    url
}

/// Most servers decode URLs before doing dot-segment resolutions.
fn _contains_dot_segments(path: &str) -> OdooResult<bool> {
    // `urllib.parse.unquote(path, errors='strict')`: invalid UTF-8 raises.
    let decoded = percent_decode_str(path)
        .decode_utf8()
        .map_err(|e| OdooError::internal(format!("invalid percent-encoded UTF-8 in path: {e}")))?;
    Ok(decoded.split('/').any(|seg| seg == "." || seg == ".."))
}

fn _is_within_path(path: &str, base_path: &str) -> bool {
    if !path.starts_with(base_path) {
        return false;
    }
    let remainder = &path[base_path.len()..];
    remainder.is_empty() || remainder.starts_with('/') || base_path.ends_with('/')
}

/// Join a trusted base URL with a relative URL safely.
///
/// Unlike standard URL joins that follow RFC 3986 (e.g. `url::Url::join`),
/// this function enforces strict behavior that better aligns with developer
/// expectations and guards against path traversals, unplanned redirects, and
/// accidental host/scheme overrides.
///
/// - Behaves similarly to `base + '/' + extra`
/// - Keeps scheme and netloc from `base`, and raises an error if `extra` has them
/// - Ignores any scheme/host in `extra`
/// - Forbids `.` and `..` path traversal
/// - merges path/query/fragment
///
/// # Parameters
///
/// - `base`: Trusted base URL or path.
/// - `extra`: Relative URL (`path`, `?query`, `#frag`). No scheme & host
///   allowed unless it matches `base`.
///
/// # Errors
///
/// `extra` contains dot-segments or is an absolute URL that does not match
/// `base` (Python raises `ValueError`; invalid UTF-8 percent-escapes raise too,
/// like `unquote(errors='strict')`).
///
/// Examples (from the Python docstring; also `#[test]`s below)::
///
/// ```text
/// urljoin("https://api.example.com/v1/?bar=fiz", "/users/42?bar=bob")
///     == "https://api.example.com/v1/users/42?bar=bob"
/// urljoin("https://example.com/foo", "http://8.8.8.8/foo")  # ValueError
/// urljoin("https://api.example.com/data/", "/?lang=fr")
///     == "https://api.example.com/data/?lang=fr"
/// ```
pub fn urljoin(base: &str, extra: &str) -> OdooResult<String> {
    let b = _urlsplit(base);
    let mut e = _urlsplit(extra);

    if !e.scheme.is_empty() || !e.netloc.is_empty() {
        // allow absolute extra URL if it matches base
        if e.scheme != b.scheme
            || e.netloc != b.netloc
            || !_is_within_path(&e.path, &b.path)
        {
            return Err(OdooError::internal(
                "Extra URL must use same scheme and host as base, and begin with base path",
            ));
        }
        e.path = e.path[b.path.len()..].to_string();
    }

    let mut path = b.path;
    if !e.path.is_empty() {
        // prevent urljoin("/", "\\example.com/") to resolve as absolute to "//example.com/"
        // in a browser redirect (see the Python source for the Firefox reference)
        let stripped = e.path.trim_start_matches(|c: char| c == '/' || c == '\\' || c <= '\u{20}');
        path = format!("{path}/{}", stripped);
    }

    // normalize: foo//bar -> foo/bar
    let path = MULTI_SLASH_RE.replace_all(&path, "/").into_owned();

    if _contains_dot_segments(&path)? {
        return Err(OdooError::internal("Dot segments are not allowed"));
    }

    Ok(_urlunsplit(&SplitUrl {
        scheme: b.scheme,
        netloc: b.netloc,
        path,
        query: e.query,
        fragment: e.fragment,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_urljoin_docstring_examples() {
        assert_eq!(
            urljoin("https://api.example.com/v1/?bar=fiz", "/users/42?bar=bob").unwrap(),
            "https://api.example.com/v1/users/42?bar=bob"
        );
        assert_eq!(
            urljoin("https://api.example.com/data/", "/?lang=fr").unwrap(),
            "https://api.example.com/data/?lang=fr"
        );
    }

    #[test]
    fn test_urljoin_rejects_other_host() {
        let err = urljoin("https://example.com/foo", "http://8.8.8.8/foo").unwrap_err();
        assert_eq!(
            err.to_string(),
            "Extra URL must use same scheme and host as base, and begin with base path"
        );
    }

    #[test]
    fn test_urljoin_allows_matching_absolute() {
        assert_eq!(
            urljoin("https://example.com/foo", "https://example.com/foo/bar?x=1").unwrap(),
            "https://example.com/foo/bar?x=1"
        );
    }

    #[test]
    fn test_urljoin_rejects_dot_segments() {
        assert_eq!(
            urljoin("https://example.com/foo", "../secret").unwrap_err().to_string(),
            "Dot segments are not allowed"
        );
        assert_eq!(
            urljoin("https://example.com/foo", "bar/../secret").unwrap_err().to_string(),
            "Dot segments are not allowed"
        );
    }

    #[test]
    fn test_urljoin_backslash_leading_extra() {
        // urljoin("/", "\\example.com/") must not resolve as "//example.com/":
        // the leading slashes/backslashes are stripped, then the merged path
        // gets its doubled slashes normalised.
        assert_eq!(urljoin("/", "\\example.com/").unwrap(), "/example.com/");
    }

    #[test]
    fn test_urljoin_relative_extra() {
        // behaves like `base + '/' + extra` (then normalised)
        assert_eq!(
            urljoin("/web#action=", "web/assets/1/a.js").unwrap(),
            "/web/web/assets/1/a.js"
        );
        assert_eq!(urljoin("", "a/b").unwrap(), "/a/b");
    }

    #[test]
    fn test_contains_dot_segments() {
        assert!(_contains_dot_segments("/a/../b").unwrap());
        assert!(_contains_dot_segments("/a/./b").unwrap());
        assert!(!_contains_dot_segments("/a/b").unwrap());
        assert!(!_contains_dot_segments("/a.b/c").unwrap());
    }

    #[test]
    fn test_is_within_path() {
        assert!(_is_within_path("/foo/bar", "/foo"));
        assert!(!_is_within_path("/foobar", "/foo"));
        assert!(_is_within_path("/foo", "/foo"));
        // "/foo" does not start with "/foo/"
        assert!(!_is_within_path("/foo", "/foo/"));
        assert!(_is_within_path("/foo/x", "/foo/"));
        assert!(!_is_within_path("/f", "/foo"));
    }
}
