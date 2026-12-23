//! Port of `odoo/addons/mail/tools/link_preview.py` (unit
//! mail-tls-link_preview).
//!
//! The Open Graph properties (https://ogp.me/) of an url, fetched with a
//! streaming GET and read only up to the `</head>` tag.
//!
//! Mappings: `requests` → `reqwest` (async — `get_link_preview_from_url` /
//! `get_link_preview_from_html` are `async fn` taking/returning the
//! `reqwest::Response`, `requests.Session` → `reqwest::Client`); the Python
//! `False` result becomes `Value::from(false)` and the property dicts become
//! `Value` objects; `lxml.html` → `scraper` (CSS selectors instead of the two
//! XPath expressions, both reading `meta[property=...]/@content` and the
//! `<title>` tag); `chardet` → `chardetng`; the lxml `ValueError` on a page
//! starting with an XML declaration is handled by stripping the declaration
//! before parsing (see the status file).

use std::sync::LazyLock;
use std::time::Duration;

use odoo::prelude::*;
use regex::Regex;

/// Some websites are blocking non browser user agent.
const _HEADERS: [(&str, &str); 2] = [
    ("User-Agent", "Mozilla/5.0 (Windows NT 10.0; rv:91.0) Gecko/20100101 Firefox/91.0"),
    ("Odoo-Link-Preview", "True"), // Used to identify coming from the link previewer
];

/// `re.sub(r"^<\?xml[^>]+\?>\s*", "", content, flags=re.IGNORECASE)`: lxml
/// raises a `ValueError` on an HTML string carrying an XML declaration; the
/// port strips it before parsing instead of catching afterwards.
static XML_DECLARATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^<\?xml[^>]+\?>\s*").expect("valid regex"));

/// `tree.find('.//title')`: the first `<title>` element.
static TITLE_SELECTOR: LazyLock<scraper::Selector> =
    LazyLock::new(|| scraper::Selector::parse("title").expect("valid selector"));

/// `get_link_preview_from_url(url, request_session=None)`: get the Open Graph
/// properties of an url. (https://ogp.me/) If the url leads directly to an
/// image mimetype, return the url as preview image else retrieve the
/// properties from the html page.
///
/// Using a stream request to prevent loading the whole page as those
/// properties are declared in the <head> tag.
///
/// The request session is optional as in some cases using a session could be
/// beneficial performance wise (e.g. a lot of url could have the same
/// domain).
///
/// Returns the properties object, or `Value::from(false)` when the url cannot
/// be previewed (Python returns `False`).
pub async fn get_link_preview_from_url(url: &str, request_session: Option<&reqwest::Client>) -> OdooResult<Value> {
    let mut headers = reqwest::header::HeaderMap::new();
    for (name, value) in _HEADERS {
        headers.insert(
            reqwest::header::HeaderName::from_bytes(name.as_bytes())
                .map_err(|e| OdooError::internal(format!("invalid header name: {e}")))?,
            reqwest::header::HeaderValue::from_static(value),
        );
    }
    let request = match request_session {
        Some(session) => session.get(url),
        None => reqwest::Client::new().get(url),
    };
    // `except requests.exceptions.RequestException / LocationParseError:
    // return False` — reqwest reports both as request errors.
    let Ok(response) = request.headers(headers).timeout(Duration::from_secs(3)).send().await else {
        return Ok(Value::from(false));
    };
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    // `response.ok` is `status_code < 400`
    if response.status().as_u16() >= 400 || content_type.is_none() {
        return Ok(Value::from(false));
    }
    let content_type = content_type.expect("checked above");
    // Content-Type header can return a charset, but we just need the
    // mimetype (eg: image/jpeg;charset=ISO-8859-1)
    if content_type.starts_with("image/") {
        return Ok(v!({
            "image_mimetype": content_type.split(';').next().unwrap_or_default(),
            // If the url mimetype is already an image type, set url as preview image
            "og_image": url,
            "source_url": url,
        }));
    } else if content_type.starts_with("text/html") {
        return get_link_preview_from_html(url, response).await;
    }
    Ok(Value::from(false))
}

/// `get_link_preview_from_html(url, response)`: retrieve the Open Graph
/// properties from the html page. (https://ogp.me/) Load the page with chunks
/// of 8kb to prevent loading the whole html when we only need the <head> tag
/// content. Fallback on the <title> tag if the html doesn't have any Open
/// Graph title property.
pub async fn get_link_preview_from_html(url: &str, response: reqwest::Response) -> OdooResult<Value> {
    let charset = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').nth(1))
        .and_then(|parameter| parameter.trim().strip_prefix("charset="))
        .map(str::to_lowercase);
    let mut response = response;
    let mut content: Vec<u8> = Vec::new();
    loop {
        // `response.iter_content(chunk_size=8192)`; a mid-stream error is a
        // `requests.exceptions.ChunkedEncodingError` in Python, which
        // `get_link_preview_from_url` does not catch either.
        let chunk = response
            .chunk()
            .await
            .map_err(|e| OdooError::internal(format!("could not read the response: {e}")))?;
        let Some(chunk) = chunk else { break };
        content.extend_from_slice(&chunk);
        // Stop reading once all the <head> data is found
        // `content.find(b"</head>", -8196 * 2)`: search the tail of the buffer
        if let Some(pos) = find_from(&content, b"</head>", content.len().saturating_sub(8196 * 2)) {
            content.truncate(pos + 7);
            break;
        }
    }

    if content.is_empty() {
        return Ok(Value::from(false));
    }

    // `response.encoding or chardet.detect(content).get("encoding", "utf-8")`
    let encoding = charset
        .as_deref()
        .map(str::as_bytes)
        .and_then(encoding_rs::Encoding::for_label)
        .or_else(|| {
            let mut detector = chardetng::EncodingDetector::new();
            detector.feed(&content, true);
            Some(detector.guess(None, true))
        })
        .unwrap_or(encoding_rs::UTF_8);
    // `content.decode(encoding)` — the port replaces the
    // `except UnicodeDecodeError: content.decode("utf-8", errors="ignore")`
    // fallback with dropping the invalid bytes of the decoded text.
    let (decoded_content, _, had_errors) = encoding.decode(&content);
    let decoded_content = if had_errors {
        decode_utf8_dropping_invalid(&content)
    } else {
        decoded_content.into_owned()
    };

    // `html.fromstring` / the lxml `ValueError` retry: strip the declaration.
    let decoded_content = XML_DECLARATION.replace(&decoded_content, "").into_owned();
    let tree = scraper::Html::parse_document(&decoded_content);

    // `tree.xpath('//meta[@property="og:title"]/@content')`
    let og_title = match first_meta_content(&tree, "og:title") {
        Some(title) => Value::from(title),
        None => match tree.select(&TITLE_SELECTOR).next() {
            // Fallback on the <title> tag if it exists (lxml `.text` is None
            // for an empty title)
            Some(title) => {
                let text = title.text().collect::<String>();
                if text.is_empty() { null } else { Value::from(text) }
            }
            None => return Ok(Value::from(false)),
        },
    };
    let og_description = first_meta_content(&tree, "og:description");
    let og_type = first_meta_content(&tree, "og:type");
    let og_site_name = first_meta_content(&tree, "og:site_name");
    let og_image = first_meta_content(&tree, "og:image");
    let og_mimetype = first_meta_content(&tree, "og:image:type");
    Ok(v!({
        "og_description": og_description,
        "og_image": og_image,
        "og_mimetype": og_mimetype,
        "og_title": og_title,
        "og_type": og_type,
        "og_site_name": og_site_name,
        "source_url": url,
    }))
}

/// `content.find(needle, start)`: the lowest position of `needle` at or after
/// `start`, `None` for Python's -1.
fn find_from(content: &[u8], needle: &[u8], start: usize) -> Option<usize> {
    // Python `content.find(b"", start)` is the start, clamped to the length
    if needle.is_empty() {
        return Some(start.min(content.len()));
    }
    if start >= content.len() {
        return None;
    }
    content[start..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|position| position + start)
}

/// `content.decode("utf-8", errors="ignore")`: the decoded text with the
/// invalid UTF-8 bytes dropped (Rust's lossy decoding replaces them with
/// U+FFFD instead).
fn decode_utf8_dropping_invalid(content: &[u8]) -> String {
    let mut decoded = String::new();
    let mut rest = content;
    loop {
        match std::str::from_utf8(rest) {
            Ok(text) => {
                decoded.push_str(text);
                return decoded;
            }
            Err(error) => {
                decoded.push_str(std::str::from_utf8(&rest[..error.valid_up_to()]).unwrap_or_default());
                let skip = error.error_len().unwrap_or(rest.len() - error.valid_up_to());
                rest = &rest[error.valid_up_to() + skip..];
            }
        }
    }
}

/// `tree.xpath('//meta[@property="..."]/@content')[0]`: the content of the
/// first meta tag carrying the Open Graph property (`None` when absent).
fn first_meta_content(tree: &scraper::Html, property: &str) -> Option<String> {
    let selector =
        scraper::Selector::parse(&format!("meta[property='{property}']")).expect("valid selector");
    tree.select(&selector)
        .find_map(|element| element.attr("content").map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serve one canned HTTP/1.1 response on a random localhost port and
    /// return its base url.
    fn serve(response: String) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let Ok((mut sock, _)) = listener.accept() else { return };
            use std::io::{Read, Write};
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(response.as_bytes());
            let _ = sock.flush();
        });
        format!("http://{addr}/page")
    }

    /// A minimal HTTP 200 response with the given Content-Type and body.
    fn http_response(content_type: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body,
        )
    }

    const OG_PAGE: &str = "<html><head>\
        <meta property=\"og:title\" content=\"The Title\">\
        <meta property=\"og:description\" content=\"The Description\">\
        <meta property=\"og:type\" content=\"article\">\
        <meta property=\"og:site_name\" content=\"Odoo\">\
        <meta property=\"og:image\" content=\"https://www.odoo.com/image.png\">\
        <meta property=\"og:image:type\" content=\"image/png\">\
        </head><body>hello</body></html>";

    /// The Open Graph properties of an html page.
    #[tokio::test]
    async fn og_properties_of_html_page() {
        let url = serve(http_response("text/html; charset=utf-8", OG_PAGE));
        let preview = get_link_preview_from_url(&url, None).await.unwrap();
        assert!(preview.is_truthy(), "{preview}");
        let object = preview.as_object().unwrap();
        assert_eq!(object.get("og_title").and_then(Value::as_str), Some("The Title"));
        assert_eq!(object.get("og_description").and_then(Value::as_str), Some("The Description"));
        assert_eq!(object.get("og_type").and_then(Value::as_str), Some("article"));
        assert_eq!(object.get("og_site_name").and_then(Value::as_str), Some("Odoo"));
        assert_eq!(object.get("og_image").and_then(Value::as_str), Some("https://www.odoo.com/image.png"));
        assert_eq!(object.get("og_mimetype").and_then(Value::as_str), Some("image/png"));
        assert_eq!(object.get("source_url").and_then(Value::as_str), Some(&url[..]));
    }

    /// The reading stops at the `</head>` tag (the mock sends the body in two
    /// writes; the tail after the tag would never be read).
    #[tokio::test]
    async fn stops_reading_at_head_end() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let head_part = "<html><head><meta property=\"og:title\" content=\"Early\">".to_string();
        let tail_part = format!("</head><body>{}</body></html>", "y".repeat(100_000));
        let response_head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            head_part.len() + tail_part.len(),
        );
        std::thread::spawn(move || {
            let Ok((mut sock, _)) = listener.accept() else { return };
            use std::io::{Read, Write};
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(response_head.as_bytes());
            let _ = sock.write_all(head_part.as_bytes());
            let _ = sock.flush();
            let _ = sock.write_all(tail_part.as_bytes());
            let _ = sock.flush();
        });
        let url = format!("http://{addr}/page");
        let preview = get_link_preview_from_url(&url, None).await.unwrap();
        assert_eq!(preview.as_object().unwrap().get("og_title").and_then(Value::as_str), Some("Early"));
    }

    /// No og:title property: the <title> tag is the fallback; without any
    /// title the preview is `False`.
    #[tokio::test]
    async fn title_fallback_and_failure() {
        let url = serve(http_response(
            "text/html",
            "<html><head><title>Only A Title</title></head><body></body></html>",
        ));
        let preview = get_link_preview_from_url(&url, None).await.unwrap();
        let object = preview.as_object().unwrap();
        assert_eq!(object.get("og_title").and_then(Value::as_str), Some("Only A Title"));
        assert!(object.get("og_description").map(Value::is_null).unwrap_or(false));

        let url = serve(http_response("text/html", "<html><head></head><body></body></html>"));
        let preview = get_link_preview_from_url(&url, None).await.unwrap();
        assert!(!preview.is_truthy());

        // an empty <title> is None, like the lxml `.text`
        let url = serve(http_response(
            "text/html",
            "<html><head><title></title></head><body></body></html>",
        ));
        let preview = get_link_preview_from_url(&url, None).await.unwrap();
        assert!(preview.as_object().unwrap().get("og_title").map(Value::is_null).unwrap_or(false));
    }

    /// An image mimetype returns the url itself as the preview image.
    #[tokio::test]
    async fn image_url() {
        let url = serve(http_response("image/jpeg;charset=ISO-8859-1", "not really a jpeg"));
        let preview = get_link_preview_from_url(&url, None).await.unwrap();
        let object = preview.as_object().unwrap();
        assert_eq!(object.get("image_mimetype").and_then(Value::as_str), Some("image/jpeg"));
        assert_eq!(object.get("og_image").and_then(Value::as_str), Some(&url[..]));
        assert_eq!(object.get("source_url").and_then(Value::as_str), Some(&url[..]));
    }

    /// Non-html non-image types, missing content types, error statuses and
    /// unreachable urls are all a `False` preview.
    #[tokio::test]
    async fn false_on_unpreviewable() {
        let url = serve(http_response("application/pdf", "%PDF-1.4"));
        assert!(!get_link_preview_from_url(&url, None).await.unwrap().is_truthy());

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let Ok((mut sock, _)) = listener.accept() else { return };
            use std::io::{Read, Write};
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        });
        let url = format!("http://{addr}/missing");
        assert!(!get_link_preview_from_url(&url, None).await.unwrap().is_truthy());

        // no Content-Type header
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let Ok((mut sock, _)) = listener.accept() else { return };
            use std::io::{Read, Write};
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc");
        });
        let url = format!("http://{addr}/headerless");
        assert!(!get_link_preview_from_url(&url, None).await.unwrap().is_truthy());

        // connection refused (RequestException in Python)
        assert!(!get_link_preview_from_url("http://127.0.0.1:1/refused", None).await.unwrap().is_truthy());
    }

    /// An XML declaration before the html does not break the parse (the lxml
    /// `ValueError` retry path).
    #[tokio::test]
    async fn xml_declaration_stripped() {
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n{}",
            OG_PAGE,
        );
        let url = serve(http_response("text/html", &body));
        let preview = get_link_preview_from_url(&url, None).await.unwrap();
        assert_eq!(preview.as_object().unwrap().get("og_title").and_then(Value::as_str), Some("The Title"));
    }

    /// A declared charset decodes the page (latin-1 é in the title).
    #[tokio::test]
    async fn charset_of_content_type() {
        let mut body = b"<html><head><meta property=\"og:title\" content=\"R".to_vec();
        body.push(0xe9); // é in latin-1
        body.extend_from_slice(b"sum\"></head><body></body></html>");
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=iso-8859-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len(),
        );
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let Ok((mut sock, _)) = listener.accept() else { return };
            use std::io::{Read, Write};
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf);
            let _ = sock.write_all(response.as_bytes());
            let _ = sock.write_all(&body);
        });
        let url = format!("http://{addr}/latin1");
        let preview = get_link_preview_from_url(&url, None).await.unwrap();
        assert_eq!(preview.as_object().unwrap().get("og_title").and_then(Value::as_str), Some("Résum"));
    }

    /// The internal helpers: the head search and the invalid-byte dropping.
    #[test]
    fn helpers() {
        let content = b"<html><head>x</head><body></body></html>";
        assert_eq!(find_from(content, b"</head>", 0), Some(13));
        assert_eq!(find_from(content, b"</head>", 13), Some(13));
        assert_eq!(find_from(content, b"</head>", 14), None);
        assert_eq!(find_from(content, b"none", 0), None);
        // Python `b"abc".find(b"", 0)` is 0, `b"abc".find(b"", 9)` is 3
        assert_eq!(find_from(b"abc", b"", 0), Some(0));
        assert_eq!(find_from(b"abc", b"", 9), Some(3));

        // Python `bytes.decode("utf-8", errors="ignore")`: invalid bytes drop
        assert_eq!(decode_utf8_dropping_invalid(b"ab\xffcd"), "abcd");
        assert_eq!(decode_utf8_dropping_invalid("héllo".as_bytes()), "héllo");
        assert_eq!(decode_utf8_dropping_invalid(&[0xff, 0xfe]), "");
    }
}
